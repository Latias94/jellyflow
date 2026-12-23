use rustc_hash::FxHashSet;

use crate::geometry::CanvasPoint;
use crate::input::{CanvasEffects, PointerSample};
use crate::policy::{ConnectionValidator, GraphPolicy};
use crate::profile::{ConnectTriggerMode, EmptyWireDropPolicy};
use crate::scene::HitTarget;
use crate::store::{ChangeBatch, GraphChange, GraphSource};
use crate::view::{CanvasView, SelectionMode};

use super::connect::finish_connection;
use super::container_fit::expanded_container_changes;
use super::drag::{branch_drop_changes, shifted_bent_edge_changes};
use super::pointer_move::selection_changed;
use super::{
    CanvasController, CanvasEvent, ConnectPhase, DropIntent, GestureHits, InteractionMode,
    NodeDrag, WireDrop, edge_effectively_visible,
};

impl CanvasController {
    /// Read before resolving the final point so a delayed release cannot masquerade as a move.
    pub(crate) fn pan_release_velocity(&self, sample: PointerSample) -> Option<crate::ViewDelta> {
        let InteractionMode::Panning { samples, .. } = &self.mode else {
            return None;
        };
        let now = sample.timestamp_secs;
        let (last, end) = samples.0[11]?;
        if !now.is_finite() || !(0.0..=0.035).contains(&(now - last)) {
            return None;
        }
        let &(time, pos) = samples.0.iter().flatten().find(|(t, _)| {
            let dt = last - t;
            (0.012..=0.08).contains(&dt)
        })?;
        let delta = crate::ViewDelta::between(pos, end);
        let dt = (last - time) as f32;
        Some(crate::ViewDelta::new(delta.x / dt, delta.y / dt))
    }

    /// Resolves the final sample and returns whether a pending press completed as a click.
    pub fn on_pointer_up<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &mut CanvasView,
        sample: PointerSample,
        policy: &GraphPolicy,
        validator: Option<ConnectionValidator<'_>>,
        hits: GestureHits<'_>,
    ) -> (CanvasEffects, bool) {
        if !self.is_pointer_captured() {
            return (self.idle_output(), false);
        }
        let Some(canvas_pos) = sample.view_pos.to_canvas_point(view.viewport) else {
            return (self.cancel(), false);
        };
        if policy.is_read_only() && self.mode.mutates_document() {
            return (self.reject_read_only(), false);
        }
        if hits.pointer_occluded && self.is_connecting() {
            return (self.cancel(), false);
        }
        let pos = sample.view_pos;
        let needs_final_point = matches!(
            self.mode,
            InteractionMode::DraggingNodes(_)
                | InteractionMode::DraggingEdgeLabel(_)
                | InteractionMode::ResizingGroup(_)
                | InteractionMode::Marquee { .. }
                | InteractionMode::Lassoing { .. }
                | InteractionMode::CuttingEdges { .. }
                | InteractionMode::Connecting {
                    phase: ConnectPhase::Pressed { dragged: true, .. },
                    ..
                }
        );
        let mut effects = if needs_final_point || !self.was_sampled(sample, view) {
            let mut events = Vec::new();
            let mut effects = self.advance_pointer(
                source,
                view,
                sample,
                policy,
                validator,
                hits,
                true,
                &mut events,
            );
            effects.events.extend(events);
            effects
        } else {
            self.idle_output()
        };
        let mode = std::mem::replace(&mut self.mode, InteractionMode::Idle);
        self.pan_residual = [0.; 2];
        self.last_sample = None;
        effects.cursor = Some(self.cursor_hint());
        effects.needs_tick = false;

        let confirmed = match mode {
            InteractionMode::PendingClick {
                node,
                selection_mode,
                deferred_toggle_deselect,
                ..
            } => {
                let Some(facts) = source
                    .node(node)
                    .filter(|_| view.is_node_effectively_visible(node))
                else {
                    return (effects, false);
                };
                effects.events.push(CanvasEvent::NodeClicked {
                    node,
                    view_pos: pos,
                });
                if policy.node_selectable(&facts) {
                    let before = view.selection.clone();
                    if deferred_toggle_deselect {
                        view.selection.select_node(node, SelectionMode::Toggle);
                    } else if selection_mode == SelectionMode::Replace {
                        view.selection.select_node(node, SelectionMode::Replace);
                    }
                    if view.selection != before {
                        effects.events.push(selection_changed(&view.selection));
                        effects.redraw = true;
                    }
                }
                true
            }
            InteractionMode::PendingResize { .. }
            | InteractionMode::PendingBend { .. }
            | InteractionMode::PendingLabelDrag { .. } => true,
            InteractionMode::PendingGroupResize { .. } => false,
            InteractionMode::ResizingGroup(state) => {
                self.output.batch = ChangeBatch::new(state.changes(source, view, policy));
                effects.redraw = true;
                false
            }
            InteractionMode::DraggingEdgeLabel(state) => {
                self.output.batch =
                    ChangeBatch::new(state.finish(source, view, policy).into_iter().collect());
                effects.redraw = true;
                false
            }
            InteractionMode::DraggingNodes(state) => {
                // The final sample can move the drag even without a preceding move event.
                if self.profile.motion.drop_settle.is_some()
                    || self.profile.interaction.layout_coordinate_policy
                        == crate::LayoutCoordinatePolicy::ProjectedView
                {
                    self.output.released_positions = state
                        .origins
                        .iter()
                        .filter_map(|&(id, _)| {
                            let pos = view.view_resting_pos(id)? + state.display_delta(id);
                            (!state.fitted_containers.contains_key(&id)).then_some((id, pos))
                        })
                        .collect();
                }
                finish_drag(
                    &mut self.output.batch,
                    self.profile.interaction.layout_coordinate_policy
                        == crate::LayoutCoordinatePolicy::ProjectedView,
                    source,
                    view,
                    *state,
                    hits.pointer_occluded,
                    self.profile.drop.emit_blank_canvas_drop_request,
                    &mut effects,
                );
                false
            }
            InteractionMode::ResizingNode(state) => {
                let mut changes = Vec::new();
                if !view.is_container_collapsed(state.node)
                    && source
                        .node(state.node)
                        .is_some_and(|node| policy.node_resizable(&node))
                {
                    if state.current_pos != state.initial_view_anchor {
                        changes.push(GraphChange::MoveNodes(vec![(
                            state.node,
                            state.initial_doc_pos + (state.current_pos - state.initial_view_anchor),
                        )]));
                    }
                    if state.current_sizing != state.initial_sizing {
                        changes.push(GraphChange::ResizeNode {
                            node: state.node,
                            sizing: state.current_sizing,
                        });
                    }
                    changes.extend(expanded_container_changes(
                        source,
                        view,
                        &state.fitted_containers,
                    ));
                }
                self.output.batch = ChangeBatch::new(changes);
                effects.redraw = true;
                false
            }
            InteractionMode::BendingEdge(state) => {
                if state.current_route != state.initial_route
                    && state.current_route.is_valid()
                    && source.edge(state.edge).is_some_and(|edge| {
                        policy.edge_bendable(&edge) && edge_effectively_visible(view, &edge)
                    })
                {
                    self.output.batch = ChangeBatch::new(vec![GraphChange::SetEdgeRoute {
                        edge: state.edge,
                        route: state.current_route,
                        waypoints: None,
                    }]);
                }
                effects.redraw = true;
                false
            }
            InteractionMode::PendingMarquee {
                selection_mode,
                container,
                ..
            }
            | InteractionMode::PendingLasso {
                selection_mode,
                container,
                ..
            } => {
                let container = if let Some(plan) = hits.plan {
                    match plan.pick(view, source, pos) {
                        HitTarget::Node(node)
                            if source
                                .node(node)
                                .is_some_and(|n| n.is_container || n.z_index < 0) =>
                        {
                            Some(node)
                        }
                        _ => None,
                    }
                } else {
                    container.filter(|&node| {
                        view.node_rect(source, node).is_some_and(|rect| {
                            view.container_hull(node).map_or_else(
                                || rect.contains_point(canvas_pos),
                                |h| h.contains_point(canvas_pos),
                            )
                        })
                    })
                };
                let before = view.selection.clone();
                if let Some(node) = container.filter(|&id| {
                    view.is_node_effectively_visible(id)
                        && source.node(id).is_some_and(|n| policy.node_selectable(&n))
                }) {
                    view.selection.select_node(node, selection_mode);
                    if view.selection.nodes.contains(&node) {
                        effects.redraw |= view.bring_to_front(node);
                    }
                    effects.events.push(CanvasEvent::NodeClicked {
                        node,
                        view_pos: pos,
                    });
                } else if selection_mode == SelectionMode::Replace {
                    view.selection.clear();
                }
                if view.selection != before {
                    effects.events.push(selection_changed(&view.selection));
                    effects.redraw = true;
                }
                true
            }
            InteractionMode::Marquee { .. } | InteractionMode::Lassoing { .. } => {
                effects.redraw = true;
                false
            }
            InteractionMode::CuttingEdges {
                hit_edges,
                hit_branches,
                ..
            } => {
                let edges: Vec<_> = hit_edges
                    .into_iter()
                    .filter(|&id| {
                        source.edge(id).is_some_and(|edge| {
                            !edge.hidden
                                && !view.suppresses(edge.kind)
                                && view.is_node_effectively_visible(edge.source)
                                && view.is_node_effectively_visible(edge.target)
                                && policy.edge_deletable(&edge)
                        })
                    })
                    .collect();
                if !edges.is_empty() {
                    effects.events.push(CanvasEvent::EdgesCut {
                        edges: edges.clone(),
                    });
                }
                super::selection::delete_selection(
                    &mut self.output.batch,
                    source,
                    view,
                    Vec::new(),
                    edges,
                    &hit_branches,
                    self.profile.gestures.structural_edge_delete_detaches_branch,
                    &mut effects,
                );
                effects.redraw = true;
                false
            }
            InteractionMode::Connecting {
                origin_handle_side,
                from,
                from_direction,
                kind,
                reverse_preview,
                phase,
                current_canvas,
                reconnecting,
                snapped_target,
                cycle_cache,
            } => {
                effects.redraw = true;
                if let ConnectPhase::Pressed {
                    dragged: false,
                    trigger,
                    ..
                } = phase
                {
                    if trigger == ConnectTriggerMode::ClickEmitOrDrag
                        && let Some(side) = origin_handle_side
                        && let Some(anchor_canvas) = view
                            .node_rect(source, from.node)
                            .and_then(|rect| rect.side_anchor(side, 0.5))
                    {
                        effects.events.push(CanvasEvent::ConnectHandleClicked {
                            node: from.node,
                            side,
                            anchor_canvas,
                        });
                    } else if trigger == ConnectTriggerMode::ClickOrDrag {
                        self.mode = InteractionMode::Connecting {
                            origin_handle_side,
                            from,
                            from_direction,
                            kind,
                            reverse_preview,
                            phase: ConnectPhase::ClickArmed,
                            current_canvas,
                            reconnecting,
                            snapped_target,
                            cycle_cache,
                        };
                        effects.cursor = Some(self.cursor_hint());
                    }
                } else if let Some((target, _)) = snapped_target {
                    return (
                        finish_connection(
                            source,
                            view,
                            policy,
                            validator,
                            from,
                            target,
                            kind,
                            reconnecting,
                            self.cursor_hint(),
                            &mut self.output.batch,
                        ),
                        false,
                    );
                } else {
                    match self.profile.connection.empty_wire_drop {
                        EmptyWireDropPolicy::Cancel => {}
                        EmptyWireDropPolicy::EmitWireDrop if source.node(from.node).is_some() => {
                            effects.events.push(CanvasEvent::WireDropped(WireDrop {
                                existing_is_source: !reverse_preview,
                                new_anchor_mode: self.profile.connection.node_connect_anchor_mode,
                                from,
                                from_direction,
                                kind,
                                canvas_pos: current_canvas,
                                view_pos: pos,
                            }));
                        }
                        EmptyWireDropPolicy::Disconnect => {
                            if let Some((edge, _)) = reconnecting
                                && source
                                    .edge(edge)
                                    .is_some_and(|edge| policy.edge_deletable(&edge))
                            {
                                self.output.batch =
                                    ChangeBatch::new(vec![GraphChange::Disconnect(edge)]);
                                if let Some(child) =
                                    source.edge(edge).and_then(|e| view.explicit_branch(&e))
                                {
                                    self.output.batch.changes.extend(branch_drop_changes(
                                        source,
                                        view,
                                        &mut vec![child],
                                        None,
                                        [None, None],
                                        Some(crate::BranchSide::Auto),
                                    ));
                                    effects
                                        .events
                                        .push(CanvasEvent::BranchesDetached { nodes: vec![child] });
                                }
                            }
                        }
                        EmptyWireDropPolicy::EmitWireDrop => {}
                    }
                }
                false
            }
            InteractionMode::Idle
            | InteractionMode::SuppressedClick
            | InteractionMode::Panning { .. }
            | InteractionMode::ExternalDragging { .. } => false,
        };
        (effects, confirmed)
    }
}

#[allow(clippy::too_many_arguments)]
fn finish_drag<S: GraphSource + ?Sized>(
    batch: &mut ChangeBatch,
    projected: bool,
    source: &S,
    view: &CanvasView,
    mut state: NodeDrag,
    pointer_occluded: bool,
    emit_blank: bool,
    effects: &mut CanvasEffects,
) {
    if pointer_occluded {
        state.clear_drop();
    }
    let NodeDrag {
        mut primary_nodes,
        origins,
        moving_nodes,
        delta,
        raw_delta,
        drop_preview,
        container_overrides,
        fitted_containers,
        ..
    } = state;
    primary_nodes.retain(|id| moving_nodes.contains(id));
    let mut dragging_nodes: Vec<_> = origins
        .iter()
        .map(|&(node, _)| node)
        .filter(|node| source.node(*node).is_some() && !fitted_containers.contains_key(node))
        .collect();
    dragging_nodes.sort_unstable();
    let mut changes = Vec::new();
    if !projected
        && delta != CanvasPoint::default()
        && !drop_preview.is_some_and(|preview| preview.intent.is_host_only())
    {
        let moves: Vec<_> = origins
            .into_iter()
            .filter_map(|(node, _)| {
                // Drag anchors include local compaction. Only the translation is persistent.
                let target = source.node(node)?.pos + delta;
                (target.is_finite() && !fitted_containers.contains_key(&node))
                    .then_some((node, target))
            })
            .collect();
        if !moves.is_empty() {
            let translated: FxHashSet<_> = moves.iter().map(|&(id, _)| id).collect();
            changes.push(GraphChange::MoveNodes(moves));
            changes.extend(shifted_bent_edge_changes(source, &translated, delta));
        }
    }
    // Retain the deterministic commit order independently of the gesture scratch map.
    let mut assignments: Vec<_> = container_overrides.iter().collect();
    assignments.sort_unstable_by_key(|&(&node, _)| node);
    changes.extend(
        assignments
            .into_iter()
            .map(|(&node, &container)| GraphChange::SetContainer { node, container }),
    );
    if !projected {
        changes.extend(expanded_container_changes(source, view, &fitted_containers));
    }
    if let Some(preview) = drop_preview {
        let requested = match preview.intent {
            DropIntent::AsChild { parent, side } => {
                changes.extend(branch_drop_changes(
                    source,
                    view,
                    &mut primary_nodes,
                    Some(parent),
                    [None, None],
                    Some(side),
                ));
                !primary_nodes.is_empty()
            }
            DropIntent::InsertSibling {
                parent,
                before_node,
                after_node,
                side,
                ..
            } => {
                changes.extend(branch_drop_changes(
                    source,
                    view,
                    &mut primary_nodes,
                    parent,
                    [before_node, after_node],
                    side,
                ));
                !primary_nodes.is_empty()
            }
            DropIntent::CustomRegion { .. }
            | DropIntent::InsideContainer { .. }
            | DropIntent::MergeInto { .. }
            | DropIntent::AttachToEdge { .. }
            | DropIntent::SpliceEdge { .. } => true,
            DropIntent::DetachBranch { .. } => {
                primary_nodes
                    .retain(|&id| source.node(id).is_some_and(|n| n.branch_parent.is_some()));
                effects.events.push(CanvasEvent::BranchesDetached {
                    nodes: primary_nodes.clone(),
                });
                changes.extend(branch_drop_changes(
                    source,
                    view,
                    &mut primary_nodes,
                    None,
                    [None, None],
                    Some(crate::BranchSide::Auto),
                ));
                true
            }
            DropIntent::Canvas { .. } => emit_blank || !container_overrides.is_empty(),
        };
        if requested {
            effects.events.push(CanvasEvent::DropRequested {
                drag_delta: delta,
                raw_delta,
                preview,
                drag_roots: primary_nodes,
                dragging_nodes,
                external_payload_id: None,
            });
        }
    }
    *batch = ChangeBatch::new(changes);
    effects.redraw = true;
}
