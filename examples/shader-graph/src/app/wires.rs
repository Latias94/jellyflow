use super::ShaderGraphWorkspace;
use crate::model::{NodeTemplate, PortType, ShaderGraph};
use gpui_kit::Context;
use jellyflow::{
    ApplyOutcome, CanvasPoint, ChangeBatch, EdgeAnchor, EdgeId, EdgeRoute, GraphChange,
    PortDirection,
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
