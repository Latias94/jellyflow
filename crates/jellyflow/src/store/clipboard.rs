use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::geometry::{CanvasPoint, CanvasSize};
use crate::ids::{EdgeId, NodeId, PortId};
use crate::model::{Edge, EdgeAnchor, EdgeLabelPlacement, EdgeRoute, Node, Port, valid_origin};

use super::history::{RevisionBump, UndoOp};
use super::{CommitError, GraphClipboard, GraphStore, PasteOutcome, StoreError};

/// Reusable subgraph snapshot without clipboard placement state.
/// Imports allocate fresh IDs and leave this snapshot unchanged.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct GraphFragment<N = (), E = (), P = ()> {
    pub nodes: Vec<Node<N>>,
    pub ports: Vec<Port<P>>,
    pub edges: Vec<Edge<E>>,
}

impl<N, E, P> Default for GraphFragment<N, E, P> {
    fn default() -> Self {
        Self::new()
    }
}

impl<N, E, P> GraphFragment<N, E, P> {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            nodes: Vec::new(),
            ports: Vec::new(),
            edges: Vec::new(),
        }
    }

    #[must_use]
    pub fn with_nodes(mut self, nodes: impl IntoIterator<Item = Node<N>>) -> Self {
        self.nodes.extend(nodes);
        self
    }

    #[must_use]
    pub fn with_ports(mut self, ports: impl IntoIterator<Item = Port<P>>) -> Self {
        self.ports.extend(ports);
        self
    }

    #[must_use]
    pub fn with_edges(mut self, edges: impl IntoIterator<Item = Edge<E>>) -> Self {
        self.edges.extend(edges);
        self
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }
}

impl<N, E, P> From<GraphClipboard<N, E, P>> for GraphFragment<N, E, P> {
    fn from(clipboard: GraphClipboard<N, E, P>) -> Self {
        Self {
            nodes: clipboard.nodes,
            ports: clipboard.ports,
            edges: clipboard.edges,
        }
    }
}

impl<N: Clone, E: Clone, P: Clone> From<&GraphClipboard<N, E, P>> for GraphFragment<N, E, P> {
    fn from(clipboard: &GraphClipboard<N, E, P>) -> Self {
        Self {
            nodes: clipboard.nodes.clone(),
            ports: clipboard.ports.clone(),
            edges: clipboard.edges.clone(),
        }
    }
}

impl<N, E, P> From<GraphFragment<N, E, P>> for GraphClipboard<N, E, P> {
    fn from(fragment: GraphFragment<N, E, P>) -> Self {
        Self {
            nodes: fragment.nodes,
            ports: fragment.ports,
            edges: fragment.edges,
            paste_count: 0,
        }
    }
}

/// Fresh record IDs allocated by one successful fragment import.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct PasteReceipt {
    pub nodes: Vec<NodeId>,
    pub ports: Vec<PortId>,
    pub edges: Vec<EdgeId>,
}

impl PasteReceipt {
    #[must_use]
    pub fn new(
        nodes: impl IntoIterator<Item = NodeId>,
        ports: impl IntoIterator<Item = PortId>,
        edges: impl IntoIterator<Item = EdgeId>,
    ) -> Self {
        Self {
            nodes: nodes.into_iter().collect(),
            ports: ports.into_iter().collect(),
            edges: edges.into_iter().collect(),
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }
}

impl<N, E, P> Default for GraphClipboard<N, E, P> {
    fn default() -> Self {
        Self {
            nodes: Vec::new(),
            ports: Vec::new(),
            edges: Vec::new(),
            paste_count: 0,
        }
    }
}

impl<N, E, P> GraphClipboard<N, E, P> {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }
}

impl<N, E, P> GraphStore<N, E, P> {
    #[must_use]
    pub fn has_clipboard(&self) -> bool {
        self.clipboard.as_ref().is_some_and(|c| !c.is_empty())
    }
}

impl<N: Clone, E: Clone, P: Clone> GraphStore<N, E, P> {
    /// Extracts a portable selection without touching the clipboard.
    #[must_use]
    pub fn extract_fragment(&self, nodes: &[NodeId]) -> Option<GraphFragment<N, E, P>> {
        let fragment = self.copy_fragment(nodes.iter().copied());
        (!fragment.is_empty()).then_some(fragment)
    }

    /// Imports a fragment with a single translation and fresh IDs in one undo step.
    pub fn insert_fragment(
        &mut self,
        fragment: &GraphFragment<N, E, P>,
        offset: CanvasPoint,
    ) -> Result<PasteReceipt, StoreError> {
        checked_point(offset)?;
        self.paste_subgraph_translated(&fragment.nodes, &fragment.ports, &fragment.edges, |point| {
            checked_point(point.offset(offset))
        })
    }

    /// Captures a reusable fragment using the same hierarchy filtering as the clipboard.
    #[must_use]
    pub fn copy_fragment(&self, nodes: impl IntoIterator<Item = NodeId>) -> GraphFragment<N, E, P> {
        self.copy_subgraph(nodes).into()
    }

    /// Captures a standalone [`GraphClipboard`] snapshot of `nodes`, their ports, internal branch &
    /// container links, and internal edges.
    #[must_use]
    pub fn copy_subgraph(
        &self,
        nodes: impl IntoIterator<Item = NodeId>,
    ) -> GraphClipboard<N, E, P> {
        let source_nodes: BTreeSet<NodeId> = nodes
            .into_iter()
            .filter(|id| self.graph.nodes.contains_key(id))
            .collect();
        if source_nodes.is_empty() {
            return GraphClipboard::default();
        }
        let mut copied_nodes = Vec::with_capacity(source_nodes.len());
        let mut copied_ports = Vec::new();
        for &nid in &source_nodes {
            if let Some(node) = self.graph.nodes.get(&nid) {
                let mut cloned = node.clone();
                if let Some(summary) = &mut cloned.branch_summary {
                    summary
                        .targets
                        .retain(|target| source_nodes.contains(target));
                    if !source_nodes.contains(&summary.parent) || summary.targets.is_empty() {
                        cloned.branch_summary = None;
                    }
                }
                copied_nodes.push(cloned);
            }
            if let Some(pids) = self.index.node_ports.get(&nid) {
                for &pid in pids {
                    if let Some(port) = self.graph.ports.get(&pid) {
                        copied_ports.push(port.clone());
                    }
                }
            }
        }
        // Trimming the only concrete wing can make a previously skipped sibling
        // a gap. Preserve the copied cards but detach invalid summary ranges
        // before cut can commit the deletion. Paste preserves ID tie breaks.
        if copied_nodes.iter().any(|n| n.branch_summary.is_some()) {
            let mut fragment: crate::Graph<N, (), ()> = crate::Graph::new();
            fragment
                .nodes
                .extend(copied_nodes.drain(..).map(|n| (n.id, n)));
            let invalid: Vec<_> = fragment
                .nodes
                .values()
                .filter(|n| {
                    n.branch_summary
                        .as_ref()
                        .is_some_and(|s| !s.valid_range(n.id, &fragment))
                })
                .map(|n| n.id)
                .collect();
            for owner in invalid {
                fragment.nodes.get_mut(&owner).unwrap().branch_summary = None;
            }
            copied_nodes.extend(fragment.nodes.into_values());
        }
        let mut candidate_edges = BTreeSet::new();
        for &nid in &source_nodes {
            if let Some(eids) = self.index.node_edges.get(&nid) {
                candidate_edges.extend(eids.iter().copied());
            }
        }
        let copied_edges: Vec<Edge<E>> = candidate_edges
            .into_iter()
            .filter_map(|eid| self.graph.edges.get(&eid))
            .filter(|e| source_nodes.contains(&e.source) && source_nodes.contains(&e.target))
            .cloned()
            .collect();
        GraphClipboard {
            nodes: copied_nodes,
            ports: copied_ports,
            edges: copied_edges,
            paste_count: 0,
        }
    }

    /// Imports a host-provided [`GraphClipboard`] as one undo step, preserving internal
    /// branch/container links and offsetting by `step_offset * (paste_count + 1)`.
    pub fn paste_subgraph(
        &mut self,
        clipboard: &mut GraphClipboard<N, E, P>,
        step_offset: CanvasPoint,
    ) -> Result<(Vec<NodeId>, Vec<EdgeId>), StoreError> {
        if !step_offset.is_finite() {
            return Err(StoreError::InvalidGeometry);
        }
        let step = (clipboard.paste_count.saturating_add(1)) as f32;
        let offset = step_offset.scale(step);
        let receipt = self.paste_subgraph_translated(
            &clipboard.nodes,
            &clipboard.ports,
            &clipboard.edges,
            |point| checked_point(point.offset(offset)),
        )?;
        if !receipt.is_empty() {
            clipboard.paste_count = clipboard.paste_count.saturating_add(1);
        }
        Ok((receipt.nodes, receipt.edges))
    }

    /// Imports a fragment as one undo step with its authored node bounds centered on the target.
    /// Unmeasured axes resolve to one canvas unit, respecting authored range constraints.
    /// The fragment is never mutated. All absolute route and label anchors move with its nodes.
    pub fn paste_subgraph_at(
        &mut self,
        fragment: &GraphFragment<N, E, P>,
        target_center: CanvasPoint,
    ) -> Result<PasteReceipt, StoreError> {
        self.paste_subgraph_parts_at(
            &fragment.nodes,
            &fragment.ports,
            &fragment.edges,
            target_center,
        )
    }

    fn paste_subgraph_parts_at(
        &mut self,
        nodes: &[Node<N>],
        ports: &[Port<P>],
        edges: &[Edge<E>],
        target_center: CanvasPoint,
    ) -> Result<PasteReceipt, StoreError> {
        if self.policy.is_read_only() {
            return Err(StoreError::ReadOnly);
        }
        if !target_center.is_finite() {
            return Err(StoreError::InvalidGeometry);
        }
        let Some(center) = FragmentCenter::of(nodes)? else {
            return self.paste_subgraph_translated(nodes, ports, edges, checked_point);
        };
        self.paste_subgraph_translated(nodes, ports, edges, |point| {
            center.translate(point, target_center)
        })
    }

    fn paste_subgraph_translated(
        &mut self,
        nodes: &[Node<N>],
        ports: &[Port<P>],
        source_edges: &[Edge<E>],
        translate: impl Fn(CanvasPoint) -> Result<CanvasPoint, StoreError>,
    ) -> Result<PasteReceipt, StoreError> {
        if self.policy.is_read_only() {
            return Err(StoreError::ReadOnly);
        }
        let originals: BTreeSet<_> = nodes.iter().map(|node| node.id).collect();
        let owners: BTreeMap<_, _> = ports.iter().map(|port| (port.id, port.node)).collect();
        let mut edges = BTreeSet::new();
        for edge in source_edges {
            if !edges.insert(edge.id) {
                return Err(StoreError::InvalidGeometry);
            }
            for (id, anchor) in [
                (edge.source, edge.source_anchor),
                (edge.target, edge.target_anchor),
            ] {
                if !originals.contains(&id) {
                    return Err(StoreError::MissingNode(id));
                }
                if let EdgeAnchor::Port(port) = anchor
                    && owners.get(&port) != Some(&id)
                {
                    return Err(StoreError::MissingPort(port));
                }
            }
        }
        if let Some(port) = ports.iter().find(|port| !originals.contains(&port.node)) {
            return Err(StoreError::MissingNode(port.node));
        }
        if nodes.is_empty() {
            return Ok(PasteReceipt::default());
        }
        let mut node_map: BTreeMap<NodeId, NodeId> = BTreeMap::new();
        let mut port_map: BTreeMap<PortId, PortId> = BTreeMap::new();
        let mut new_nodes = Vec::with_capacity(nodes.len());
        let mut new_ports = Vec::with_capacity(ports.len());
        let mut new_edges = Vec::with_capacity(source_edges.len());

        // Preserve ID tie breaks regardless of clipboard traversal order.
        let mut ids: Vec<_> = nodes.iter().map(|_| NodeId::new()).collect();
        ids.sort_unstable();
        node_map.extend(originals.into_iter().zip(ids));
        if node_map.len() != nodes.len() {
            return Err(StoreError::InvalidGeometry);
        }
        for src_node in nodes {
            if (src_node.branch_parent.is_some() && src_node.branch_summary.is_some())
                || !src_node.pos.is_finite()
                || !src_node.branch_offset.is_finite()
                || !valid_origin(src_node.origin)
                || !src_node.sizing.is_valid()
                || !src_node.extent.is_valid()
            {
                return Err(StoreError::InvalidGeometry);
            }
            let next_pos = translate(src_node.pos)?;
            let new_nid = node_map[&src_node.id];
            let mut cloned = src_node.clone();
            cloned.id = new_nid;
            cloned.pos = next_pos;
            if let Some(style) = &mut cloned.branch_connector
                && let Some(route) = style.route
            {
                style.route = Some(translate_route(route, &translate)?);
            }
            new_nodes.push(cloned);
        }
        // Remap internal branch_parent and container links; clear external ones.
        for node in &mut new_nodes {
            node.branch_parent = node.branch_parent.and_then(|p| node_map.get(&p).copied());
            node.container = node.container.and_then(|c| node_map.get(&c).copied());
            if let Some(summary) = &mut node.branch_summary {
                summary.parent = *node_map
                    .get(&summary.parent)
                    .ok_or(StoreError::MissingNode(summary.parent))?;
                for target in &mut summary.targets {
                    *target = *node_map
                        .get(target)
                        .ok_or(StoreError::MissingNode(*target))?;
                }
            }
        }
        let mut seen_port_keys: BTreeSet<(NodeId, String)> = BTreeSet::new();
        for src_port in ports {
            let new_owner = node_map[&src_port.node];
            if port_map.contains_key(&src_port.id)
                || src_port.key.trim().is_empty()
                || !seen_port_keys.insert((new_owner, src_port.key.clone()))
            {
                return Err(StoreError::InvalidGeometry);
            }
            let mut cloned = src_port.clone();
            let new_pid = PortId::new();
            cloned.id = new_pid;
            cloned.node = new_owner;
            port_map.insert(src_port.id, new_pid);
            new_ports.push(cloned);
        }

        for src_edge in source_edges {
            let new_source = node_map[&src_edge.source];
            let new_target = node_map[&src_edge.target];
            let remap = |anchor| match anchor {
                EdgeAnchor::Port(pid) => EdgeAnchor::Port(port_map[&pid]),
                other => other,
            };
            let new_src_anchor = remap(src_edge.source_anchor);
            let new_dst_anchor = remap(src_edge.target_anchor);
            if src_edge
                .interaction_width
                .is_some_and(|w| !w.is_finite() || w <= 0.0)
            {
                return Err(StoreError::InvalidGeometry);
            }
            let mut cloned = src_edge.clone();
            cloned.route = translate_route(cloned.route, &translate)?;
            if let EdgeLabelPlacement::CanvasPoint(point) = &mut cloned.label_placement {
                *point = translate(*point)?;
            }
            for label in &mut cloned.extra_labels {
                if let EdgeLabelPlacement::CanvasPoint(point) = &mut label.placement {
                    *point = translate(*point)?;
                }
                if !label.is_valid() {
                    return Err(StoreError::InvalidGeometry);
                }
            }
            if !cloned.label_placement.is_valid() {
                return Err(StoreError::InvalidGeometry);
            }
            for wp in &mut cloned.waypoints {
                *wp = translate(*wp)?;
            }
            cloned.id = EdgeId::new();
            cloned.source = new_source;
            cloned.target = new_target;
            cloned.source_anchor = new_src_anchor;
            cloned.target_anchor = new_dst_anchor;
            new_edges.push(cloned);
        }

        let new_node_ids = new_nodes.iter().map(|n| n.id).collect();
        let new_port_ids = new_ports.iter().map(|port| port.id).collect();
        let new_edge_ids = new_edges.iter().map(|e| e.id).collect();
        let mut fragment = crate::Graph::new();
        fragment
            .nodes
            .extend(new_nodes.into_iter().map(|n| (n.id, n)));
        fragment
            .ports
            .extend(new_ports.into_iter().map(|p| (p.id, p)));
        fragment
            .edges
            .extend(new_edges.into_iter().map(|e| (e.id, e)));
        if let Err(errors) = fragment.validate() {
            return Err(StoreError::Validation(errors.len(), errors));
        }
        let op = UndoOp::AddSubgraph {
            nodes: fragment.nodes.into_values().collect(),
            ports: fragment.ports.into_values().collect(),
            edges: fragment.edges.into_values().collect(),
        };
        self.apply_redo_op(&op);
        self.push_undo_op(op, None);
        self.bump_revision(RevisionBump::Topology);
        Ok(PasteReceipt {
            nodes: new_node_ids,
            ports: new_port_ids,
            edges: new_edge_ids,
        })
    }

    pub fn copy_to_clipboard(&mut self, nodes: impl IntoIterator<Item = NodeId>) -> bool {
        let clip = self.copy_subgraph(nodes);
        if clip.is_empty() {
            return false;
        }
        self.clipboard = Some(clip);
        true
    }

    /// Pastes the internal clipboard using a fixed step. Only successful pastes advance its count.
    pub fn paste_from_clipboard(&mut self, step: CanvasPoint) -> PasteOutcome {
        self.paste_clipboard_with(|store, clip| store.paste_subgraph(clip, step))
    }

    /// Pastes the internal clipboard around an absolute center, preserving it on rejection.
    pub fn paste_from_clipboard_at(&mut self, target_center: CanvasPoint) -> PasteOutcome {
        self.paste_clipboard_with(|store, clip| {
            let receipt = store.paste_subgraph_parts_at(
                &clip.nodes,
                &clip.ports,
                &clip.edges,
                target_center,
            )?;
            if !receipt.is_empty() {
                clip.paste_count = clip.paste_count.saturating_add(1);
            }
            Ok((receipt.nodes, receipt.edges))
        })
    }

    fn paste_clipboard_with(
        &mut self,
        paste: impl FnOnce(
            &mut Self,
            &mut GraphClipboard<N, E, P>,
        ) -> Result<(Vec<NodeId>, Vec<EdgeId>), StoreError>,
    ) -> PasteOutcome {
        if self.policy.is_read_only() {
            return PasteOutcome::Rejected(CommitError::ReadOnly);
        }
        let Some(mut clip) = self.clipboard.take() else {
            return PasteOutcome::Empty;
        };
        let result = paste(self, &mut clip);
        self.clipboard = Some(clip);
        match result {
            Ok((nodes, _)) if nodes.is_empty() => PasteOutcome::Empty,
            Ok((nodes, edges)) => PasteOutcome::Inserted { nodes, edges },
            Err(error) => PasteOutcome::Rejected(error.into()),
        }
    }

    pub fn duplicate_nodes(
        &mut self,
        nodes: impl IntoIterator<Item = NodeId>,
        offset: CanvasPoint,
    ) -> Result<(Vec<NodeId>, Vec<EdgeId>), StoreError> {
        if self.policy.is_read_only() {
            return Err(StoreError::ReadOnly);
        }
        let mut clip = self.copy_subgraph(nodes);
        self.paste_subgraph(&mut clip, offset)
    }
}

/// Two-part center preserving card dimensions and small destinations at extreme coordinates.
struct FragmentCenter {
    base: (f64, f64),
    local: (f64, f64),
}

impl FragmentCenter {
    fn of<N>(nodes: &[Node<N>]) -> Result<Option<Self>, StoreError> {
        let Some(first) = nodes.first() else {
            return Ok(None);
        };
        let mut min = first.pos;
        let mut max = first.pos;
        for node in nodes {
            if !node.pos.is_finite() || !node.sizing.is_valid() || !valid_origin(node.origin) {
                return Err(StoreError::InvalidGeometry);
            }
            min.x = min.x.min(node.pos.x);
            min.y = min.y.min(node.pos.y);
            max.x = max.x.max(node.pos.x);
            max.y = max.y.max(node.pos.y);
        }
        let base = (
            (f64::from(min.x) + f64::from(max.x)) * 0.5,
            (f64::from(min.y) + f64::from(max.y)) * 0.5,
        );
        let (mut left, mut top) = (f64::INFINITY, f64::INFINITY);
        let (mut right, mut bottom) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
        for node in nodes {
            let size = node.sizing.resolve(None, CanvasSize::new(1.0, 1.0));
            let width = f64::from(size.width);
            let height = f64::from(size.height);
            let node_left = (f64::from(node.pos.x) - base.0) - width * f64::from(node.origin.0);
            let node_top = (f64::from(node.pos.y) - base.1) - height * f64::from(node.origin.1);
            left = left.min(node_left);
            top = top.min(node_top);
            right = right.max(node_left + width);
            bottom = bottom.max(node_top + height);
        }
        Ok(Some(Self {
            base,
            local: ((left + right) * 0.5, (top + bottom) * 0.5),
        }))
    }

    fn translate(
        &self,
        point: CanvasPoint,
        target: CanvasPoint,
    ) -> Result<CanvasPoint, StoreError> {
        let translated_x = (f64::from(point.x) - self.base.0) - self.local.0 + f64::from(target.x);
        let translated_y = (f64::from(point.y) - self.base.1) - self.local.1 + f64::from(target.y);
        let max = f64::from(f32::MAX);
        if !(-max..=max).contains(&translated_x) || !(-max..=max).contains(&translated_y) {
            return Err(StoreError::InvalidGeometry);
        }
        Ok(CanvasPoint::new(translated_x as f32, translated_y as f32))
    }
}

fn checked_point(point: CanvasPoint) -> Result<CanvasPoint, StoreError> {
    point
        .is_finite()
        .then_some(point)
        .ok_or(StoreError::InvalidGeometry)
}

fn translate_route(
    route: EdgeRoute,
    translate: &impl Fn(CanvasPoint) -> Result<CanvasPoint, StoreError>,
) -> Result<EdgeRoute, StoreError> {
    if !route.is_valid() {
        return Err(StoreError::InvalidGeometry);
    }
    match route.center() {
        Some(center) => Ok(route.with_center(Some(translate(center)?))),
        None => Ok(route),
    }
}
