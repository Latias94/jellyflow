use rustc_hash::FxHashSet;

use crate::geometry::CanvasPoint;
use crate::ids::{EdgeId, NodeId};
use crate::input::CanvasEffects;
use crate::policy::GraphPolicy;
use crate::store::{ChangeBatch, GraphChange, GraphSource};
use crate::view::{CanvasView, SelectionMode};

use super::container_fit::{expanded_container_changes, expanded_containers, translated_rects};
use super::drag::{expand_drag_carry, shifted_bent_edge_changes};
use super::snap::clamp_drag_delta_to_extents;
use super::{
    CanvasController, CanvasEvent, CanvasKeyAction, ChangeOrigin, InteractionMode,
    edge_effectively_visible,
};

impl CanvasController {
    fn focus_node(&self, view: &mut CanvasView, target: Option<crate::NodeId>) -> CanvasEffects {
        let Some(next) = target else {
            return self.idle_output();
        };
        view.selection.select_node(next, SelectionMode::Replace);
        view.bring_to_front(next);
        CanvasEffects {
            events: vec![CanvasEvent::SelectionChanged {
                selection: view.selection.clone(),
                origin: ChangeOrigin::User,
            }],
            cursor: Some(self.cursor_hint()),
            redraw: true,
            ..CanvasEffects::default()
        }
    }

    /// Handles semantic keyboard actions including topological mindmap navigation, fold, and focus.
    pub fn on_key<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &mut CanvasView,
        action: CanvasKeyAction,
        policy: &GraphPolicy,
    ) -> CanvasEffects {
        if matches!(action, CanvasKeyAction::Nudge { .. })
            && view.is_projected_view()
            && view
                .selection()
                .nodes
                .iter()
                .all(|&id| view.locks_node_coordinates(id))
        {
            return self.idle_output();
        }
        if policy.is_read_only()
            && matches!(
                action,
                CanvasKeyAction::DeleteSelection
                    | CanvasKeyAction::EditSelection
                    | CanvasKeyAction::Nudge { .. }
            )
        {
            return self.reject_read_only();
        }
        match action {
            CanvasKeyAction::Escape => {
                if !self.is_idle() {
                    return self.cancel();
                }
                if !view.selection.is_empty() {
                    view.selection.clear();
                    return CanvasEffects {
                        events: vec![CanvasEvent::SelectionChanged {
                            selection: view.selection.clone(),
                            origin: ChangeOrigin::User,
                        }],
                        cursor: Some(self.cursor_hint()),
                        redraw: true,
                        ..CanvasEffects::default()
                    };
                }
                self.idle_output()
            }
            CanvasKeyAction::DeleteSelection => {
                let canceled = !self.is_idle();
                self.mode = InteractionMode::Idle;
                self.last_sample = None;
                if view.selection.is_empty() {
                    return CanvasEffects {
                        cursor: Some(self.cursor_hint()),
                        redraw: canceled,
                        ..CanvasEffects::default()
                    };
                }
                let nodes: Vec<NodeId> = view
                    .selection
                    .nodes
                    .iter()
                    .copied()
                    .filter(|&id| {
                        view.is_node_effectively_visible(id)
                            && source.node(id).is_some_and(|n| policy.node_deletable(&n))
                    })
                    .collect();
                let edges: Vec<EdgeId> = view
                    .selection
                    .edges
                    .iter()
                    .copied()
                    .filter(|&id| {
                        source.edge(id).is_some_and(|e| {
                            edge_effectively_visible(view, &e) && policy.edge_deletable(&e)
                        })
                    })
                    .collect();
                let mut effects = CanvasEffects {
                    cursor: Some(self.cursor_hint()),
                    redraw: canceled,
                    ..Default::default()
                };
                super::selection::delete_selection(
                    &mut self.output.batch,
                    source,
                    view,
                    nodes,
                    edges,
                    &view.selection.structural_branches,
                    self.profile.gestures.structural_edge_delete_detaches_branch,
                    &mut effects,
                );
                effects.redraw |= !self.output.batch.is_empty();
                effects
            }
            CanvasKeyAction::EditSelection => {
                let mut selected = view.selection.nodes.iter().copied().filter(|&id| {
                    view.is_node_effectively_visible(id) && source.node(id).is_some()
                });
                let mut output = self.idle_output();
                if let Some(node) = selected.next()
                    && selected.next().is_none()
                {
                    output.events.push(CanvasEvent::EditRequested(node));
                }
                output
            }
            CanvasKeyAction::NavigateBack | CanvasKeyAction::NavigateForward => self.idle_output(),
            CanvasKeyAction::SelectAll => {
                let before = view.selection.clone();
                source.for_each_node(&mut |node| {
                    if policy.structural_branch_selectable()
                        && view.structural_route(node.id).is_some()
                    {
                        view.selection.structural_branches.insert(node.id);
                    }
                    if view.is_node_effectively_visible(node.id) && policy.node_selectable(&node) {
                        view.selection.nodes.insert(node.id);
                    }
                });
                source.for_each_edge(&mut |edge| {
                    if edge_effectively_visible(view, &edge) && policy.edge_selectable(&edge) {
                        view.selection.edges.insert(edge.id);
                    }
                });
                let changed = view.selection != before;
                let events = if changed {
                    vec![CanvasEvent::SelectionChanged {
                        selection: view.selection.clone(),
                        origin: ChangeOrigin::User,
                    }]
                } else {
                    Vec::new()
                };
                CanvasEffects {
                    events,
                    cursor: Some(self.cursor_hint()),
                    redraw: changed,
                    ..CanvasEffects::default()
                }
            }
            CanvasKeyAction::Nudge { dx, dy, fast } => {
                if !self.is_idle() || view.selection.nodes.is_empty() || (dx == 0 && dy == 0) {
                    return self.idle_output();
                }
                let base_step = if self.profile.gestures.nudge_step_canvas.is_finite()
                    && self.profile.gestures.nudge_step_canvas > 0.0
                {
                    self.profile.gestures.nudge_step_canvas
                } else {
                    10.0
                };
                let step = base_step * if fast { 5.0 } else { 1.0 };
                let raw_delta = CanvasPoint::new(f32::from(dx) * step, f32::from(dy) * step);
                let mut moving_ids: Vec<NodeId> = view
                    .selection
                    .nodes
                    .iter()
                    .copied()
                    .filter(|&id| {
                        view.is_node_effectively_visible(id)
                            && !view.locks_node_coordinates(id)
                            && source
                                .node(id)
                                .is_some_and(|n| view.can_drag_node(policy, &n))
                    })
                    .collect();
                expand_drag_carry(source, view, policy, self.profile.gestures, &mut moving_ids);
                moving_ids.retain(|&id| !view.locks_node_coordinates(id));
                let origins: Vec<(NodeId, CanvasPoint)> = moving_ids
                    .iter()
                    .copied()
                    .filter_map(|id| source.node(id).map(|node| (id, node.pos)))
                    .collect();
                if origins.is_empty() {
                    return self.idle_output();
                }
                let moving: FxHashSet<_> = moving_ids.into_iter().collect();
                let containers = crate::FxHashMap::default();
                let Some(delta) = clamp_drag_delta_to_extents(
                    source,
                    view,
                    &origins,
                    &moving,
                    &containers,
                    raw_delta,
                )
                .filter(|&delta| delta != CanvasPoint::default()) else {
                    return self.idle_output();
                };
                let proposed = translated_rects(source, view, &origins, delta);
                let fitted = expanded_containers(
                    source,
                    view,
                    proposed,
                    &containers,
                    self.profile.gestures.container_drag_header_height,
                );
                let moves: Vec<_> = origins
                    .iter()
                    .filter_map(|&(id, pos)| {
                        let pos = pos + delta;
                        (pos.is_finite() && !fitted.contains_key(&id)).then_some((id, pos))
                    })
                    .collect();
                let mut changes = Vec::new();
                if !moves.is_empty() {
                    let translated: FxHashSet<_> = moves.iter().map(|&(id, _)| id).collect();
                    changes.push(GraphChange::MoveNodes(moves));
                    changes.extend(shifted_bent_edge_changes(source, &translated, delta));
                }
                changes.extend(expanded_container_changes(source, view, &fitted));
                if view
                    .first_locked_coordinate_write(source, &changes)
                    .is_some()
                {
                    return self.idle_output();
                }
                self.output.batch = ChangeBatch::new(changes);
                CanvasEffects {
                    cursor: Some(self.cursor_hint()),
                    redraw: true,
                    ..CanvasEffects::default()
                }
            }
            CanvasKeyAction::NavigateParent
            | CanvasKeyAction::NavigateFirstChild
            | CanvasKeyAction::NavigatePrevSibling
            | CanvasKeyAction::NavigateNextSibling => {
                let Some(&current) = view.selection.nodes.iter().next() else {
                    return self.idle_output();
                };
                let has_branch_structure = source
                    .node(current)
                    .is_some_and(|n| n.branch_parent.is_some())
                    || view.has_branch_children(current);
                let (tree_target, dir) = match action {
                    CanvasKeyAction::NavigateParent => (view.navigate_parent(current), (-1.0, 0.0)),
                    CanvasKeyAction::NavigateFirstChild => {
                        (view.navigate_first_child(current), (1.0, 0.0))
                    }
                    CanvasKeyAction::NavigatePrevSibling => (
                        has_branch_structure
                            .then(|| view.navigate_prev_sibling(current))
                            .flatten(),
                        (0.0, -1.0),
                    ),
                    CanvasKeyAction::NavigateNextSibling => (
                        has_branch_structure
                            .then(|| view.navigate_next_sibling(current))
                            .flatten(),
                        (0.0, 1.0),
                    ),
                    _ => (None, (0.0, 0.0)),
                };
                // Fall back to spatial directional navigation on non-branch DAGs / Shader Graphs.
                let target = tree_target
                    .filter(|&n| source.node(n).is_some_and(|f| policy.node_selectable(&f)))
                    .or_else(|| {
                        if has_branch_structure {
                            None
                        } else {
                            view.focus_directional_node(source, policy, dir.0, dir.1)
                        }
                    });
                self.focus_node(view, target)
            }
            CanvasKeyAction::FocusNext { reverse } => {
                let target = view.focus_next_node(source, policy, reverse);
                self.focus_node(view, target)
            }
            CanvasKeyAction::NavigateSpatial { dx, dy } => {
                let target = view.focus_directional_node(source, policy, dx.into(), dy.into());
                self.focus_node(view, target)
            }
            CanvasKeyAction::NavigateUpstream | CanvasKeyAction::NavigateDownstream => {
                let target = view.navigate_lineage(
                    source,
                    policy,
                    action == CanvasKeyAction::NavigateUpstream,
                );
                self.focus_node(view, target)
            }
            CanvasKeyAction::CycleLineagePeer { reverse } => {
                let target = view.cycle_lineage(source, policy, reverse);
                self.focus_node(view, target)
            }
            CanvasKeyAction::ToggleCollapse => {
                let Some(&current) = view.selection.nodes.iter().next() else {
                    return self.idle_output();
                };
                if view.toggle_view_collapsed(source, current) {
                    let collapsed = view.is_collapsed(current);
                    return CanvasEffects {
                        events: vec![CanvasEvent::NodeFoldToggled {
                            node: current,
                            collapsed,
                            view_local: true,
                        }],
                        cursor: Some(self.cursor_hint()),
                        redraw: true,
                        ..CanvasEffects::default()
                    };
                }
                self.idle_output()
            }
            CanvasKeyAction::FocusSubtree => {
                let Some(&current) = view.selection.nodes.iter().next() else {
                    return self.idle_output();
                };
                if view.branch_children(Some(current)).is_empty() {
                    return self.idle_output();
                }
                if view.set_focus_root(source, Some(current)) {
                    return CanvasEffects {
                        events: vec![CanvasEvent::FocusRootChanged {
                            root: Some(current),
                            origin: ChangeOrigin::User,
                        }],
                        cursor: Some(self.cursor_hint()),
                        redraw: true,
                        ..CanvasEffects::default()
                    };
                }
                self.idle_output()
            }
            CanvasKeyAction::ExitFocus => {
                if view.set_focus_root(source, None) {
                    return CanvasEffects {
                        events: vec![CanvasEvent::FocusRootChanged {
                            root: None,
                            origin: ChangeOrigin::User,
                        }],
                        cursor: Some(self.cursor_hint()),
                        redraw: true,
                        ..CanvasEffects::default()
                    };
                }
                self.idle_output()
            }
        }
    }
}
