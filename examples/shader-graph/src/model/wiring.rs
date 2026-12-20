use super::types::{ShaderGraph, ShaderNodeKind, ShaderPort};
use jellyflow::{EdgeAnchor, EdgeKind, NodeId, Port, PortDirection, PortId};
use rustc_hash::{FxHashMap, FxHashSet};
use std::collections::VecDeque;

#[derive(Clone, Copy)]
pub(super) struct ShaderInput<'graph> {
    pub(super) source: &'graph Port<ShaderPort>,
    pub(super) target: &'graph Port<ShaderPort>,
}

#[derive(Default)]
pub(super) struct ShaderWiring<'graph> {
    inputs: FxHashMap<NodeId, FxHashMap<&'graph str, ShaderInput<'graph>>>,
    outputs: FxHashMap<NodeId, Vec<&'graph Port<ShaderPort>>>,
    pub(super) bypass: FxHashMap<PortId, ShaderInput<'graph>>,
}

impl<'graph> ShaderWiring<'graph> {
    pub(super) fn new(graph: &'graph ShaderGraph) -> Self {
        let mut wiring = Self::default();
        for edge in graph
            .edges
            .values()
            .filter(|edge| edge.kind == EdgeKind::Flow)
        {
            if let (EdgeAnchor::Port(source_id), EdgeAnchor::Port(target_id)) =
                (edge.source_anchor, edge.target_anchor)
                && let (Some(source), Some(target)) =
                    (graph.ports.get(&source_id), graph.ports.get(&target_id))
                && source.node == edge.source
                && target.node == edge.target
                && source.direction == PortDirection::Out
                && target.direction == PortDirection::In
                && source.data.ty.can_connect_to(target.data.ty)
            {
                wiring
                    .inputs
                    .entry(target.node)
                    .or_default()
                    .entry(target.key.as_str())
                    .or_insert(ShaderInput { source, target });
            }
        }
        for port in graph
            .ports
            .values()
            .filter(|port| port.direction == PortDirection::Out)
        {
            wiring.outputs.entry(port.node).or_default().push(port);
        }
        for (&node_id, outputs) in &mut wiring.outputs {
            outputs.sort_by_key(|port| (port.data.slot, port.id));
            if graph.nodes.get(&node_id).is_some_and(|node| node.muted)
                && let Some(inputs) = wiring.inputs.get(&node_id)
            {
                for output in outputs {
                    if let Some(input) = inputs
                        .values()
                        .copied()
                        .filter(|input| input.target.data.ty.can_connect_to(output.data.ty))
                        .min_by_key(|input| (input.target.data.slot, input.target.id))
                    {
                        wiring.bypass.insert(output.id, input);
                    }
                }
            }
        }
        wiring
    }

    pub(super) fn input(&self, node: NodeId, key: &str) -> Option<ShaderInput<'graph>> {
        self.inputs.get(&node)?.get(key).copied()
    }

    pub(super) fn outputs(&self, node: NodeId) -> &[&'graph Port<ShaderPort>] {
        self.outputs.get(&node).map_or(&[], Vec::as_slice)
    }
}

/// Topologically sorts non-comment shader nodes along `EdgeKind::Flow` edges and reports whether
/// any cycle exists in the dataflow subgraph.
#[must_use]
pub fn topological_shader_order(graph: &ShaderGraph) -> (Vec<NodeId>, bool) {
    let mut nodes: Vec<NodeId> = graph
        .nodes
        .values()
        .filter(|n| !n.data.is_comment_group())
        .map(|n| n.id)
        .collect();
    // Independent nodes must keep their order when the canvas is rearranged.
    let order_key = |id: &NodeId| (graph.nodes[id].data.kind, *id);
    nodes.sort_unstable_by_key(order_key);

    let node_set: FxHashSet<NodeId> = nodes.iter().copied().collect();
    let mut in_deg: FxHashMap<NodeId, usize> = nodes.iter().map(|&id| (id, 0)).collect();
    let mut adj: FxHashMap<NodeId, Vec<NodeId>> = FxHashMap::default();
    let mut has_self_loop = false;

    for edge in graph.edges.values() {
        if edge.kind != EdgeKind::Flow {
            continue;
        }
        if !node_set.contains(&edge.source) || !node_set.contains(&edge.target) {
            continue;
        }
        if edge.source == edge.target {
            has_self_loop = true;
            continue;
        }
        adj.entry(edge.source).or_default().push(edge.target);
        *in_deg.entry(edge.target).or_insert(0) += 1;
    }
    for nbrs in adj.values_mut() {
        nbrs.sort_unstable_by_key(order_key);
    }

    let mut queue: VecDeque<NodeId> = nodes
        .iter()
        .copied()
        .filter(|id| in_deg.get(id).copied().unwrap_or(0) == 0)
        .collect();
    let mut order = Vec::with_capacity(nodes.len());
    while let Some(u) = queue.pop_front() {
        order.push(u);
        if let Some(nbrs) = adj.get(&u) {
            for &v in nbrs {
                if let Some(d) = in_deg.get_mut(&v) {
                    *d = d.saturating_sub(1);
                    if *d == 0 {
                        queue.push_back(v);
                    }
                }
            }
        }
    }
    let has_cycle = has_self_loop || order.len() < nodes.len();
    if has_cycle {
        order.extend(nodes.into_iter().filter(|id| in_deg[id] != 0));
    }
    (order, has_cycle)
}

/// Shared deterministic selection of the active `PbrMaster` node used by both CPU preview and WGSL.
pub(super) fn active_pbr_master(graph: &ShaderGraph, order: &[NodeId]) -> Option<NodeId> {
    order.iter().copied().find(|id| {
        let node = &graph.nodes[id];
        node.data.kind == ShaderNodeKind::PbrMaster && !node.muted
    })
}
