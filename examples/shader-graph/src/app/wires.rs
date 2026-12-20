use super::ShaderGraphWorkspace;
use crate::model::{NodeTemplate, PortType, ShaderGraph, ShaderStore};
use gpui_kit::Context;
use jellyflow::{
    ApplyOutcome, CanvasPoint, ChangeBatch, CommitError, DropCommitOutcome, DropIntent,
    DropRequest, EdgeAnchor, EdgeId, EdgeRoute, GraphChange, NodeId, PortCapacity, PortDirection,
};

impl ShaderGraphWorkspace {
    pub(super) fn insert_reroute_on_edge(
        &mut self,
        edge_id: EdgeId,
        canvas_pos: CanvasPoint,
        cx: &mut Context<Self>,
    ) {
        let ty = {
            let g = self.store.read(cx).graph();
            g.edges
                .get(&edge_id)
                .and_then(|e| match e.source_anchor {
                    EdgeAnchor::Port(pid) => g.ports.get(&pid).map(|p| p.data.ty),
                    _ => None,
                })
                .unwrap_or(PortType::Float)
        };
        let (node, ports) = NodeTemplate::Reroute(ty).build_node_and_ports(canvas_pos);
        let in_pid = ports
            .iter()
            .find(|p| p.direction == PortDirection::In)
            .map(|p| p.id);
        let out_pid = ports
            .iter()
            .find(|p| p.direction == PortDirection::Out)
            .map(|p| p.id);
        if let (Some(in_p), Some(out_p)) = (in_pid, out_pid) {
            let result = self.store.update(cx, |s, src_cx| {
                let res = s.insert_node_onto_edge(
                    edge_id,
                    node,
                    ports,
                    EdgeAnchor::Port(in_p),
                    EdgeAnchor::Port(out_p),
                );
                if res.is_ok() {
                    src_cx.notify();
                }
                res
            });
            if let Ok((new_nid, _, _)) = result {
                self.canvas.update(cx, |c, cx| {
                    let _ = c.select_node(Some(new_nid), cx);
                });
                self.status_banner = format!(
                    "Inserted {} Reroute Knot onto wire (1 atomic Undo step).",
                    ty.label()
                );
                self.reconcile_document(cx);
                cx.notify();
            }
        }
    }

    pub(super) fn sync_wire_style(&mut self, cx: &mut Context<Self>) {
        let style = WireStylePreset::from_graph(self.store.read(cx).graph(), self.wire_preset);
        self.set_wire_style(style, cx);
    }

    fn set_wire_style(&mut self, style: WireStylePreset, cx: &mut Context<Self>) {
        if style != self.wire_preset {
            self.wire_preset = style;
            self.store.update(cx, |store, _| {
                store.set_default_edge_route(Some(style.edge_route()))
            });
        }
    }

    pub(super) fn cycle_wire_style(&mut self, cx: &mut Context<Self>) {
        let graph = self.store.read(cx).graph();
        let next = WireStylePreset::from_graph(graph, self.wire_preset).next();
        let route = next.edge_route();
        // Manual routing and custom curvature are per-wire overrides, outside the preset cycle.
        let changes: Vec<_> = graph
            .edges
            .values()
            .filter(|edge| WireStylePreset::managed(edge) && edge.route != route)
            .map(|edge| GraphChange::SetEdgeRoute {
                edge: edge.id,
                route,
                waypoints: None,
            })
            .collect();
        if changes.is_empty() {
            self.set_wire_style(next, cx);
            self.status_banner = format!("New shader wires will use {}.", next.label());
            cx.notify();
            return;
        }
        let batch = ChangeBatch::new(changes);
        let outcome = self.store.update(cx, |store, cx| {
            let outcome = store.apply_change_batch(&batch);
            if matches!(outcome, ApplyOutcome::Applied(_)) {
                cx.notify();
            }
            outcome
        });
        self.status_banner = match outcome {
            ApplyOutcome::Rejected(error) => format!("Cannot switch wire style: {error}"),
            ApplyOutcome::Applied(_) => format!("Switched shader wires to {}.", next.label()),
            _ => return,
        };
        self.reconcile_document(cx);
        cx.notify();
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum WireStylePreset {
    #[default]
    Noodle,
    Taut,
    Step,
    Mixed,
}

impl WireStylePreset {
    fn managed(edge: &jellyflow::Edge<()>) -> bool {
        edge.waypoints.is_empty()
            && [Self::Noodle, Self::Taut, Self::Step]
                .iter()
                .any(|preset| edge.route == preset.edge_route())
    }

    fn from_graph(graph: &ShaderGraph, fallback: Self) -> Self {
        let mut routes = graph
            .edges
            .values()
            .filter(|edge| Self::managed(edge))
            .map(|e| e.route);
        let Some(first) = routes.next() else {
            return fallback;
        };
        if routes.any(|route| route != first) {
            return Self::Mixed;
        }
        if first == Self::Taut.edge_route() {
            Self::Taut
        } else if first == Self::Step.edge_route() {
            Self::Step
        } else {
            Self::Noodle
        }
    }

    fn next(self) -> Self {
        match self {
            Self::Noodle => Self::Taut,
            Self::Taut => Self::Step,
            Self::Step | Self::Mixed => Self::Noodle,
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Noodle => "Wire: Noodle",
            Self::Taut => "Wire: Taut",
            Self::Step => "Wire: Step",
            Self::Mixed => "Wire: Mixed",
        }
    }

    fn edge_route(self) -> EdgeRoute {
        match self {
            Self::Noodle | Self::Mixed => EdgeRoute::shader_noodle(),
            Self::Taut => EdgeRoute::shader_taut(),
            Self::Step => EdgeRoute::workflow_smooth_step(),
        }
    }
}

pub(super) fn commit_shader_splice(
    store: &mut ShaderStore,
    request: DropRequest,
) -> DropCommitOutcome {
    let (None, DropIntent::SpliceEdge { edge, .. }) =
        (request.external_payload_id, request.preview.intent)
    else {
        return DropCommitOutcome::Unhandled;
    };
    let &[node] = request.drag_roots.as_slice() else {
        return DropCommitOutcome::Rejected(CommitError::Validation(
            "Wire splicing requires exactly one shader node.".into(),
        ));
    };
    let Some((input, output)) = find_compatible_splice_ports(store.graph(), edge, node) else {
        return DropCommitOutcome::Rejected(CommitError::Validation(
            "The node has no available compatible sockets for this wire.".into(),
        ));
    };
    let mut batch = request.default_batch;
    batch.changes.push(GraphChange::SpliceNodeOntoEdge {
        edge,
        node,
        in_anchor: EdgeAnchor::Port(input),
        out_anchor: EdgeAnchor::Port(output),
        allow_replace_existing: false,
    });
    match store.apply_change_batch(&batch) {
        ApplyOutcome::Applied(receipt) => DropCommitOutcome::Committed {
            receipt,
            semantic_completed: true,
        },
        ApplyOutcome::Rejected(error) => DropCommitOutcome::Rejected(error),
        _ => DropCommitOutcome::Noop,
    }
}

/// Finds a non-destructive, slot-ordered compatible `(in_port, out_port)` pair on `node_id` for
/// splicing into `edge_id`.
///
/// Prefers unconnected compatible inputs in deterministic `(slot, id)` order and refuses to
/// overwrite an already-wired `PortCapacity::Single` input so dragging a busy node over an
/// unrelated wire never silently destroys its existing connections.
pub(super) fn find_compatible_splice_ports(
    graph: &crate::model::ShaderGraph,
    edge_id: EdgeId,
    node_id: NodeId,
) -> Option<(jellyflow::PortId, jellyflow::PortId)> {
    let edge = graph.edges.get(&edge_id)?;
    if edge.source == node_id || edge.target == node_id {
        return None;
    }
    let (EdgeAnchor::Port(sp), EdgeAnchor::Port(tp)) = (edge.source_anchor, edge.target_anchor)
    else {
        return None;
    };
    let src_ty = graph.ports.get(&sp)?.data.ty;
    let dst_ty = graph.ports.get(&tp)?.data.ty;

    let mut in_ports: Vec<_> = graph
        .ports
        .values()
        .filter(|p| p.node == node_id && p.direction == PortDirection::In)
        .collect();
    let mut out_ports: Vec<_> = graph
        .ports
        .values()
        .filter(|p| p.node == node_id && p.direction == PortDirection::Out)
        .collect();
    in_ports.sort_by_key(|p| (p.data.slot, p.id));
    out_ports.sort_by_key(|p| (p.data.slot, p.id));

    let is_port_wired = |pid: jellyflow::PortId| {
        graph.edges.values().any(|e| {
            e.id != edge_id
                && (e.source_anchor == EdgeAnchor::Port(pid)
                    || e.target_anchor == EdgeAnchor::Port(pid))
        })
    };

    // Only accept inputs that are either free OR multi-capacity so splicing is non-destructive.
    let matched_in = in_ports.iter().find(|p| {
        src_ty.can_connect_to(p.data.ty)
            && (p.capacity != PortCapacity::Single || !is_port_wired(p.id))
    })?;
    let matched_out = out_ports.iter().find(|p| {
        p.data.ty.can_connect_to(dst_ty)
            && (p.capacity != PortCapacity::Single || !is_port_wired(p.id))
    })?;
    Some((matched_in.id, matched_out.id))
}
