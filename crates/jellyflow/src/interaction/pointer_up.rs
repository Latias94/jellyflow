use std::collections::BTreeMap;

use rustc_hash::FxHashSet;

use crate::geometry::{CanvasPoint, ViewPoint, ViewSize};
use crate::ids::{EdgeId, NodeId};
use crate::policy::{ConnectionValidator, GraphPolicy};
use crate::store::{ChangeBatch, GraphChange, GraphSource};
use crate::view::{CanvasView, SelectionMode};

use super::connect::finish_connection;
use super::drag::{
    branch_drop_changes, detached_containers, expand_container_changes, shifted_bent_edge_changes,
};
use super::{
    CanvasController, CanvasEvent, ChangeOrigin, ConnectPhase, DropIntent, InteractionMode,
    InteractionOutput, WireDrop, edge_effectively_visible,
};

impl CanvasController {
    /// Handles pointer release, sampling final `pos` before committing node drags/resizes, bends,
    /// semantic drops, marquee/lasso, or connections.
    pub fn on_pointer_up<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &mut CanvasView,
        pos: ViewPoint,
        policy: &GraphPolicy,
        validator: Option<ConnectionValidator<'_>>,
    ) -> InteractionOutput {
        if matches!(
            self.mode,
            InteractionMode::Connecting {
                phase: ConnectPhase::ClickArmed,
                ..
            }
        ) {
            return self.idle_output();
        }

        // Sample final pointer coordinates before committing when release moved past the last
        // observed pointer position so fast flicks/releases never lose the final delta while
        // zero-movement clicks remain no-ops.
        let needs_final_sample = pos.is_finite()
            && match &self.mode {
                InteractionMode::DraggingNodes { current_view, .. }
                | InteractionMode::ResizingNode { current_view, .. }
                | InteractionMode::BendingEdge { current_view, .. }
                | InteractionMode::Connecting { current_view, .. } => *current_view != pos,
                _ => false,
            };
        if needs_final_sample {
            let _ = self.on_pointer_move(source, view, pos, ViewSize::default(), policy, validator);
        }

        let mode = std::mem::replace(&mut self.mode, InteractionMode::Idle);
        let cursor = self.cursor_hint();

        match mode {
            InteractionMode::Idle
            | InteractionMode::Panning { .. }
            | InteractionMode::ExternalDragging { .. } => InteractionOutput {
                cursor,
                ..InteractionOutput::default()
            },

            InteractionMode::PendingNodeDrag {
                node,
                selection_mode,
                deferred_toggle_deselect,
                ..
            } => {
                let mut events = vec![CanvasEvent::NodeClicked {
                    node,
                    view_pos: pos,
                }];
                let mut needs_redraw = false;
                if deferred_toggle_deselect
                    && source
                        .node(node)
                        .is_some_and(|n| policy.node_selectable(&n))
                {
                    view.selection.select_node(node, SelectionMode::Toggle);
                    events.push(CanvasEvent::SelectionChanged {
                        selection: view.selection.clone(),
                        origin: ChangeOrigin::User,
                    });
                    needs_redraw = true;
                } else if selection_mode == SelectionMode::Replace
                    && (view.selection.nodes.len() > 1 || !view.selection.edges.is_empty())
                    && source
                        .node(node)
                        .is_some_and(|n| policy.node_selectable(&n))
                {
                    view.selection.select_node(node, SelectionMode::Replace);
                    events.push(CanvasEvent::SelectionChanged {
                        selection: view.selection.clone(),
                        origin: ChangeOrigin::User,
                    });
                    needs_redraw = true;
                }
                InteractionOutput {
                    events,
                    cursor,
                    needs_redraw,
                    ..InteractionOutput::default()
                }
            }

            InteractionMode::DraggingNodes {
                mut primary_nodes,
                origins,
                delta,
                drop_preview,
                base_topology_rev,
                ..
            } => {
                let mut changes = Vec::new();
                let mut events = Vec::new();

                let intent = drop_preview.map(|preview| preview.intent);
                let is_merge = matches!(intent, Some(DropIntent::MergeInto { .. }));
                let has_motion = delta.x != 0.0 || delta.y != 0.0;
                let moved_nodes: FxHashSet<_> = origins
                    .iter()
                    .filter(|_| has_motion && !is_merge)
                    .map(|&(id, _)| id)
                    .collect();
                let mut container_overrides = BTreeMap::new();
                if self.config.drop_zone.enable_container_drop
                    && let Some(intent) = intent
                {
                    match intent {
                        DropIntent::InsideContainer { container } => {
                            for &node in &primary_nodes {
                                if node != container
                                    && source
                                        .node(node)
                                        .is_some_and(|n| n.container != Some(container))
                                {
                                    container_overrides.insert(node, Some(container));
                                }
                            }
                        }
                        DropIntent::Canvas { .. } => {
                            container_overrides = detached_containers(
                                source,
                                view,
                                &primary_nodes,
                                &origins,
                                &moved_nodes,
                                delta,
                            );
                        }
                        _ => {}
                    }
                }

                if !is_merge && has_motion {
                    let moves: Vec<(NodeId, CanvasPoint)> = origins
                        .iter()
                        .copied()
                        .filter(|&(id, _)| source.node(id).is_some())
                        .map(|(id, orig)| (id, orig.offset(delta)))
                        .collect();
                    if !moves.is_empty() {
                        changes.push(GraphChange::MoveNodes(moves));
                        changes.extend(shifted_bent_edge_changes(source, &moved_nodes, delta));
                    }
                }

                changes.extend(
                    container_overrides
                        .iter()
                        .map(|(&node, &container)| GraphChange::SetContainer { node, container }),
                );
                if !is_merge && (has_motion || !container_overrides.is_empty()) {
                    let expansion_candidates = origins.iter().filter(|(id, _)| {
                        has_motion || container_overrides.get(id).is_some_and(Option::is_some)
                    });
                    changes.extend(expand_container_changes(
                        source,
                        view,
                        expansion_candidates,
                        &moved_nodes,
                        delta,
                        &container_overrides,
                    ));
                }

                // Apply semantic drop intents for primary dragged roots.
                if let Some(preview) = drop_preview {
                    let committed = match preview.intent {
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
                            ..
                        } => {
                            changes.extend(branch_drop_changes(
                                source,
                                view,
                                &mut primary_nodes,
                                parent,
                                [before_node, after_node],
                                None,
                            ));
                            !primary_nodes.is_empty()
                        }
                        DropIntent::InsideContainer { .. }
                        | DropIntent::MergeInto { .. }
                        | DropIntent::SpliceEdge { .. } => true,
                        DropIntent::Canvas { .. } => !container_overrides.is_empty(),
                    };
                    if committed {
                        events.push(CanvasEvent::DropCommitted {
                            preview,
                            dragged_nodes: primary_nodes,
                            external_payload_id: None,
                        });
                    }
                }

                InteractionOutput {
                    batch: ChangeBatch::new(changes, base_topology_rev),
                    events,
                    cursor,
                    needs_redraw: true,
                    ..InteractionOutput::default()
                }
            }

            InteractionMode::ResizingNode {
                node,
                initial_sizing,
                initial_pos,
                current_sizing,
                current_pos,
                base_topology_rev,
                ..
            } => {
                let mut changes = Vec::new();
                if source.node(node).is_some() {
                    if current_pos != initial_pos {
                        changes.push(GraphChange::MoveNodes(vec![(node, current_pos)]));
                    }
                    if current_sizing != initial_sizing {
                        changes.push(GraphChange::ResizeNode {
                            node,
                            sizing: current_sizing,
                        });
                    }
                }
                InteractionOutput {
                    batch: ChangeBatch::new(changes, base_topology_rev),
                    cursor,
                    needs_redraw: true,
                    ..InteractionOutput::default()
                }
            }

            InteractionMode::BendingEdge {
                edge,
                initial_route,
                current_route,
                base_topology_rev,
                ..
            } => {
                let mut changes = Vec::new();
                if current_route != initial_route
                    && current_route.is_valid()
                    && source.edge(edge).is_some()
                {
                    changes.push(GraphChange::SetEdgeRoute {
                        edge,
                        route: current_route,
                        waypoints: None,
                    });
                }
                InteractionOutput {
                    batch: ChangeBatch::new(changes, base_topology_rev),
                    cursor,
                    needs_redraw: true,
                    ..InteractionOutput::default()
                }
            }

            InteractionMode::PendingMarquee { selection_mode, .. }
            | InteractionMode::PendingLasso { selection_mode, .. } => {
                if let Some(backdrop_id) = view.pick_backdrop_node(source, pos)
                    && source
                        .node(backdrop_id)
                        .is_some_and(|n| policy.node_selectable(&n))
                {
                    let before = view.selection.clone();
                    view.selection.select_node(backdrop_id, selection_mode);
                    if view.selection.nodes.contains(&backdrop_id) {
                        view.bring_to_front(backdrop_id);
                    }
                    let mut events = vec![CanvasEvent::NodeClicked {
                        node: backdrop_id,
                        view_pos: pos,
                    }];
                    if view.selection != before {
                        events.push(CanvasEvent::SelectionChanged {
                            selection: view.selection.clone(),
                            origin: ChangeOrigin::User,
                        });
                    }
                    return InteractionOutput {
                        events,
                        cursor,
                        needs_redraw: true,
                        ..InteractionOutput::default()
                    };
                }
                if selection_mode == SelectionMode::Replace && !view.selection.is_empty() {
                    view.selection.clear();
                    return InteractionOutput {
                        events: vec![CanvasEvent::SelectionChanged {
                            selection: view.selection.clone(),
                            origin: ChangeOrigin::User,
                        }],
                        cursor,
                        needs_redraw: true,
                        ..InteractionOutput::default()
                    };
                }
                InteractionOutput {
                    cursor,
                    ..InteractionOutput::default()
                }
            }

            InteractionMode::Marquee { .. } | InteractionMode::Lassoing { .. } => {
                InteractionOutput {
                    cursor,
                    needs_redraw: true,
                    ..InteractionOutput::default()
                }
            }

            InteractionMode::CuttingEdges {
                polyline,
                mut hit_edges,
                base_topology_rev,
                ..
            } => {
                if pos.is_finite()
                    && let Some(release_canvas) = pos.to_canvas_point(view.viewport)
                    && let Some(&last) = polyline.last()
                    && last != release_canvas
                {
                    for eid in view.edges_crossing_segment(source, last, release_canvas) {
                        hit_edges.insert(eid);
                    }
                }
                let edges: Vec<EdgeId> = hit_edges
                    .into_iter()
                    .filter(|&eid| {
                        !view.is_edge_proxied(eid)
                            && source.edge(eid).is_some_and(|e| {
                                edge_effectively_visible(view, &e) && policy.edge_deletable(&e)
                            })
                    })
                    .collect();
                if edges.is_empty() {
                    return InteractionOutput {
                        cursor,
                        needs_redraw: true,
                        ..InteractionOutput::default()
                    };
                }
                InteractionOutput {
                    batch: ChangeBatch::new(
                        vec![GraphChange::Delete {
                            nodes: Vec::new(),
                            edges: edges.clone(),
                        }],
                        base_topology_rev,
                    ),
                    events: vec![CanvasEvent::EdgesCut { edges }],
                    cursor,
                    needs_redraw: true,
                    ..InteractionOutput::default()
                }
            }

            InteractionMode::Connecting {
                from,
                from_direction,
                kind,
                reverse_preview,
                phase,
                reconnecting,
                snapped_target,
                cycle_cache,
                base_topology_rev,
                ..
            } => {
                if let ConnectPhase::Pressed {
                    dragged: false,
                    arm_on_click,
                    ..
                } = phase
                {
                    if arm_on_click && self.config.connect_on_click {
                        self.mode = InteractionMode::Connecting {
                            from,
                            from_direction,
                            kind,
                            reverse_preview,
                            phase: ConnectPhase::ClickArmed,
                            current_view: pos,
                            current_canvas: pos.to_canvas_point(view.viewport).unwrap_or_default(),
                            reconnecting,
                            snapped_target,
                            cycle_cache,
                            base_topology_rev,
                        };
                    }
                    return InteractionOutput {
                        cursor: self.cursor_hint(),
                        needs_redraw: true,
                        ..InteractionOutput::default()
                    };
                }

                if let Some((target_ep, _)) = snapped_target {
                    return finish_connection(
                        source,
                        policy,
                        validator,
                        from,
                        target_ep,
                        kind,
                        reconnecting,
                        base_topology_rev,
                        cursor,
                    );
                }

                let mut changes = Vec::new();
                if let Some((edge_id, _)) = reconnecting
                    && source
                        .edge(edge_id)
                        .is_some_and(|e| policy.edge_deletable(&e))
                {
                    changes.push(GraphChange::Disconnect(edge_id));
                }
                let dropped_wire = if reconnecting.is_none() && source.node(from.node).is_some() {
                    pos.to_canvas_point(view.viewport)
                        .map(|canvas_pos| WireDrop {
                            from_node: from.node,
                            from_anchor: from.anchor,
                            from_port: from.anchor.port_id(),
                            from_direction,
                            kind,
                            canvas_pos,
                            view_pos: pos,
                        })
                } else {
                    None
                };
                let mut events = Vec::new();
                if let Some(wire) = dropped_wire {
                    events.push(CanvasEvent::WireDropped(wire));
                }
                InteractionOutput {
                    batch: ChangeBatch::new(changes, base_topology_rev),
                    events,
                    dropped_wire,
                    cursor,
                    needs_redraw: true,
                    ..InteractionOutput::default()
                }
            }
        }
    }
}
