use std::collections::BTreeMap;

use rustc_hash::FxHashSet;

use crate::geometry::CanvasPoint;
use crate::ids::{EdgeId, NodeId};
use crate::policy::GraphPolicy;
use crate::store::{ChangeBatch, GraphChange, GraphSource};
use crate::view::{CanvasView, SelectionMode};

use super::drag::{expand_container_changes, expand_drag_carry, shifted_bent_edge_changes};
use super::snap::clamp_drag_delta_to_extents;
use super::{
    CanvasController, CanvasEvent, CanvasKeyAction, ChangeOrigin, InteractionMode,
    InteractionOutput, edge_effectively_visible,
};

impl CanvasController {
    /// Handles semantic keyboard actions including topological mindmap navigation, fold, and focus.
    pub fn on_key<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &mut CanvasView,
        action: CanvasKeyAction,
        policy: &GraphPolicy,
    ) -> InteractionOutput {
        let base_rev = source.revisions().map(|r| r.topology);
        match action {
            CanvasKeyAction::Escape => {
                if !self.is_idle() {
                    return self.cancel();
                }
                if !view.selection.is_empty() {
                    view.selection.clear();
                    return InteractionOutput {
                        events: vec![CanvasEvent::SelectionChanged {
                            selection: view.selection.clone(),
                            origin: ChangeOrigin::User,
                        }],
                        cursor: self.cursor_hint(),
                        needs_redraw: true,
                        ..InteractionOutput::default()
                    };
                }
                self.idle_output()
            }
            CanvasKeyAction::DeleteSelection => {
                let canceled = !self.is_idle();
                self.mode = InteractionMode::Idle;
                if view.selection.is_empty() {
                    return InteractionOutput {
                        cursor: self.cursor_hint(),
                        needs_redraw: canceled,
                        ..InteractionOutput::default()
                    };
                }
                let nodes: Vec<NodeId> = view
                    .selection
                    .nodes
                    .iter()
                    .copied()
                    .filter(|&id| source.node(id).is_some_and(|n| policy.node_deletable(&n)))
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
                if nodes.is_empty() && edges.is_empty() {
                    return InteractionOutput {
                        cursor: self.cursor_hint(),
                        needs_redraw: canceled,
                        ..InteractionOutput::default()
                    };
                }
                InteractionOutput {
                    batch: ChangeBatch::new(vec![GraphChange::Delete { nodes, edges }], base_rev),
                    cursor: self.cursor_hint(),
                    needs_redraw: true,
                    ..InteractionOutput::default()
                }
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
                InteractionOutput {
                    events,
                    cursor: self.cursor_hint(),
                    needs_redraw: changed,
                    ..InteractionOutput::default()
                }
            }
            CanvasKeyAction::Nudge { dx, dy, fast } => {
                if !self.is_idle() || view.selection.nodes.is_empty() || (dx == 0 && dy == 0) {
                    return self.idle_output();
                }
                let base_step = if self.config.nudge_step_canvas.is_finite()
                    && self.config.nudge_step_canvas > 0.0
                {
                    self.config.nudge_step_canvas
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
                            && source.node(id).is_some_and(|n| policy.node_draggable(&n))
                    })
                    .collect();
                expand_drag_carry(source, view, policy, self.config, &mut moving_ids);
                let origins: Vec<(NodeId, CanvasPoint)> = moving_ids
                    .iter()
                    .copied()
                    .filter_map(|id| source.node(id).map(|node| (id, node.pos)))
                    .collect();
                if origins.is_empty() {
                    return self.idle_output();
                }
                let delta = clamp_drag_delta_to_extents(source, view, &origins, raw_delta);
                if delta.x == 0.0 && delta.y == 0.0 {
                    return self.idle_output();
                }
                let moves: Vec<(NodeId, CanvasPoint)> = origins
                    .iter()
                    .map(|&(id, pos)| (id, pos.offset(delta)))
                    .collect();
                let moved_set: FxHashSet<NodeId> = moves.iter().map(|(id, _)| *id).collect();
                let mut changes = vec![GraphChange::MoveNodes(moves)];
                changes.extend(shifted_bent_edge_changes(source, &moved_set, delta));
                changes.extend(expand_container_changes(
                    source,
                    view,
                    &origins,
                    &moved_set,
                    delta,
                    &BTreeMap::new(),
                ));
                InteractionOutput {
                    batch: ChangeBatch::new(changes, base_rev),
                    cursor: self.cursor_hint(),
                    needs_redraw: true,
                    ..InteractionOutput::default()
                }
            }
            CanvasKeyAction::NavigateParent
            | CanvasKeyAction::NavigateFirstChild
            | CanvasKeyAction::NavigatePrevSibling
            | CanvasKeyAction::NavigateNextSibling => {
                let Some(&current) = view.selection.nodes.iter().next() else {
                    return self.idle_output();
                };
                let (tree_target, dir) = match action {
                    CanvasKeyAction::NavigateParent => (view.navigate_parent(current), (-1.0, 0.0)),
                    CanvasKeyAction::NavigateFirstChild => {
                        (view.navigate_first_child(current), (1.0, 0.0))
                    }
                    CanvasKeyAction::NavigatePrevSibling => {
                        (view.navigate_prev_sibling(current), (0.0, -1.0))
                    }
                    CanvasKeyAction::NavigateNextSibling => {
                        (view.navigate_next_sibling(current), (0.0, 1.0))
                    }
                    _ => (None, (0.0, 0.0)),
                };
                // Fall back to spatial directional navigation on non-branch DAGs / Shader Graphs.
                let target = tree_target
                    .filter(|&n| source.node(n).is_some_and(|f| policy.node_selectable(&f)))
                    .or_else(|| {
                        let has_branch_structure = source
                            .node(current)
                            .is_some_and(|n| n.branch_parent.is_some())
                            || !view.branch_children(Some(current)).is_empty();
                        if has_branch_structure {
                            None
                        } else {
                            view.focus_directional_node(source, policy, dir.0, dir.1)
                        }
                    });
                if let Some(next) = target
                    && source
                        .node(next)
                        .is_some_and(|n| policy.node_selectable(&n))
                {
                    view.selection.select_node(next, SelectionMode::Replace);
                    view.bring_to_front(next);
                    return InteractionOutput {
                        events: vec![CanvasEvent::SelectionChanged {
                            selection: view.selection.clone(),
                            origin: ChangeOrigin::User,
                        }],
                        cursor: self.cursor_hint(),
                        needs_redraw: true,
                        ..InteractionOutput::default()
                    };
                }
                self.idle_output()
            }
            CanvasKeyAction::FocusNext { reverse } => {
                if let Some(next) = view.focus_next_node(source, policy, reverse) {
                    view.selection.select_node(next, SelectionMode::Replace);
                    view.bring_to_front(next);
                    return InteractionOutput {
                        events: vec![CanvasEvent::SelectionChanged {
                            selection: view.selection.clone(),
                            origin: ChangeOrigin::User,
                        }],
                        cursor: self.cursor_hint(),
                        needs_redraw: true,
                        ..InteractionOutput::default()
                    };
                }
                self.idle_output()
            }
            CanvasKeyAction::ToggleCollapse => {
                let Some(&current) = view.selection.nodes.iter().next() else {
                    return self.idle_output();
                };
                if view.toggle_view_collapsed(source, current) {
                    let collapsed = view.is_collapsed(current);
                    return InteractionOutput {
                        events: vec![CanvasEvent::NodeFoldToggled {
                            node: current,
                            collapsed,
                            view_local: true,
                        }],
                        cursor: self.cursor_hint(),
                        needs_redraw: true,
                        ..InteractionOutput::default()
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
                    return InteractionOutput {
                        events: vec![CanvasEvent::FocusRootChanged {
                            root: Some(current),
                            origin: ChangeOrigin::User,
                        }],
                        cursor: self.cursor_hint(),
                        needs_redraw: true,
                        ..InteractionOutput::default()
                    };
                }
                self.idle_output()
            }
            CanvasKeyAction::ExitFocus => {
                if view.set_focus_root(source, None) {
                    return InteractionOutput {
                        events: vec![CanvasEvent::FocusRootChanged {
                            root: None,
                            origin: ChangeOrigin::User,
                        }],
                        cursor: self.cursor_hint(),
                        needs_redraw: true,
                        ..InteractionOutput::default()
                    };
                }
                self.idle_output()
            }
        }
    }
}
