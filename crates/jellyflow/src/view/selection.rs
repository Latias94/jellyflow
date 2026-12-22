use std::collections::{BTreeSet, VecDeque};

use rustc_hash::FxHashMap;

use crate::ids::{EdgeId, NodeId};
use crate::model::EdgeKind;
use crate::store::GraphSource;

use super::{CanvasView, EmphasisMode, NodeEmphasis, Selection, SelectionMode, SubgraphReach};

impl Selection {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty() && self.edges.is_empty() && self.structural_branches.is_empty()
    }

    pub fn clear(&mut self) {
        self.nodes.clear();
        self.edges.clear();
        self.structural_branches.clear();
    }

    pub fn select_node(&mut self, id: NodeId, mode: SelectionMode) {
        match mode {
            SelectionMode::Replace => {
                self.clear();
                self.nodes.insert(id);
            }
            SelectionMode::Add => {
                self.nodes.insert(id);
            }
            SelectionMode::Toggle => {
                if !self.nodes.remove(&id) {
                    self.nodes.insert(id);
                }
            }
        }
    }

    pub fn select_structural_branch(&mut self, child: NodeId, mode: SelectionMode) {
        if mode == SelectionMode::Replace {
            self.clear();
        }
        if mode != SelectionMode::Toggle || !self.structural_branches.remove(&child) {
            self.structural_branches.insert(child);
        }
    }

    pub fn select_edge(&mut self, id: EdgeId, mode: SelectionMode) {
        match mode {
            SelectionMode::Replace => {
                self.clear();
                self.edges.insert(id);
            }
            SelectionMode::Add => {
                self.edges.insert(id);
            }
            SelectionMode::Toggle => {
                if !self.edges.remove(&id) {
                    self.edges.insert(id);
                }
            }
        }
    }
}

impl SubgraphReach {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty() && self.edges.is_empty()
    }

    #[must_use]
    pub fn node_emphasis(&self, node: NodeId) -> NodeEmphasis {
        if self.primary == Some(node) {
            NodeEmphasis::Primary
        } else if self.nodes.contains(&node) {
            NodeEmphasis::Highlighted
        } else {
            NodeEmphasis::Dimmed
        }
    }

    #[must_use]
    pub fn edge_emphasis(&self, edge: EdgeId) -> NodeEmphasis {
        if self.edges.contains(&edge) {
            NodeEmphasis::Highlighted
        } else {
            NodeEmphasis::Dimmed
        }
    }
}

impl EmphasisMode {
    #[must_use]
    pub const fn selection_neighborhood(hops: usize) -> Self {
        Self::SelectionNeighborhood { hops }
    }

    #[must_use]
    pub const fn selection_lineage(upstream: bool, downstream: bool) -> Self {
        Self::SelectionLineage {
            upstream,
            downstream,
        }
    }

    #[must_use]
    pub fn custom_nodes(nodes: impl IntoIterator<Item = NodeId>) -> Self {
        Self::custom(nodes, [])
    }

    #[must_use]
    pub fn custom(
        nodes: impl IntoIterator<Item = NodeId>,
        edges: impl IntoIterator<Item = EdgeId>,
    ) -> Self {
        Self::Custom {
            nodes: nodes.into_iter().collect(),
            edges: edges.into_iter().collect(),
        }
    }

    #[must_use]
    pub fn custom_with_primary(
        nodes: impl IntoIterator<Item = NodeId>,
        edges: impl IntoIterator<Item = EdgeId>,
        primary: Option<NodeId>,
    ) -> Self {
        match primary {
            Some(primary) => Self::CustomWithPrimary {
                nodes: nodes.into_iter().collect(),
                edges: edges.into_iter().collect(),
                primary,
            },
            None => Self::custom(nodes, edges),
        }
    }
}

#[derive(Debug, Default)]
pub(super) struct EmphasisCache(std::sync::RwLock<Option<EmphasisEntry>>);

impl Clone for EmphasisCache {
    fn clone(&self) -> Self {
        Self::default()
    }
}

#[derive(Debug)]
struct EmphasisEntry {
    document: crate::DocumentKey,
    topology: u64,
    selection: Selection,
    mode: EmphasisMode,
    reach: Option<std::sync::Arc<SubgraphReach>>,
}

impl CanvasView {
    /// Updates the view-scoped [`EmphasisMode`], returning `true` when it changed.
    pub fn set_emphasis_mode(&mut self, mode: EmphasisMode) -> bool {
        if self.emphasis_mode == mode {
            return false;
        }
        self.emphasis_mode = mode;
        self.touch_scene();
        true
    }

    /// Traverses directed upstream (`target -> source`) `Flow` and `Structural` edges starting
    /// from `seeds`, optionally bounded by `max_depth`.
    #[must_use]
    pub fn upstream_subgraph<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        seeds: impl IntoIterator<Item = NodeId>,
        max_depth: Option<usize>,
    ) -> SubgraphReach {
        self.directed_subgraph(source, seeds, max_depth, true)
    }

    /// Traverses directed downstream (`source -> target`) `Flow` and `Structural` edges starting
    /// from `seeds`, optionally bounded by `max_depth`.
    #[must_use]
    pub fn downstream_subgraph<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        seeds: impl IntoIterator<Item = NodeId>,
        max_depth: Option<usize>,
    ) -> SubgraphReach {
        self.directed_subgraph(source, seeds, max_depth, false)
    }

    /// Traverses undirected incident edges up to `hops` steps from `seeds`.
    ///
    /// Runs in `O(reachable_subgraph)` using [`CanvasView`]'s synchronized incident-edge index
    /// (zero full-graph adjacency allocation on large graphs).
    #[must_use]
    pub fn connected_neighborhood<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        seeds: impl IntoIterator<Item = NodeId>,
        hops: usize,
        include_references: bool,
    ) -> SubgraphReach {
        let mut reach = SubgraphReach::default();
        let mut queue: VecDeque<(NodeId, usize)> = VecDeque::new();
        for seed in seeds {
            if let Some(vis) = self.visible_endpoint_or_proxy(seed)
                && reach.nodes.insert(vis)
            {
                queue.push_back((vis, 0));
            }
        }
        if hops == 0 || queue.is_empty() {
            return reach;
        }
        if self.last_sync.is_some() {
            while let Some((cur, depth)) = queue.pop_front() {
                if depth >= hops {
                    continue;
                }
                if self.derived_route().is_some() {
                    if let Some(parent) = self.navigate_parent(cur)
                        && reach.nodes.insert(parent)
                    {
                        queue.push_back((parent, depth + 1));
                    }
                    for &child in self.hierarchy_children(cur) {
                        if self.is_node_effectively_visible(child) && reach.nodes.insert(child) {
                            queue.push_back((child, depth + 1));
                        }
                    }
                }
                let Some(incident) = self.node_route_edges.get(&cur) else {
                    continue;
                };
                for &eid in incident {
                    let Some(edge) = source.edge(eid) else {
                        continue;
                    };
                    if edge.hidden || (!include_references && edge.kind == EdgeKind::Reference) {
                        continue;
                    }
                    let (Some(src), Some(dst)) = (
                        self.visible_endpoint_or_proxy(edge.source),
                        self.visible_endpoint_or_proxy(edge.target),
                    ) else {
                        continue;
                    };
                    let next = if src == cur {
                        dst
                    } else if dst == cur {
                        src
                    } else {
                        continue;
                    };
                    reach.edges.insert(eid);
                    if reach.nodes.insert(next) {
                        queue.push_back((next, depth + 1));
                    }
                }
            }
            return reach;
        }

        let mut adj: FxHashMap<NodeId, Vec<(NodeId, EdgeId)>> = FxHashMap::default();
        source.for_each_edge(&mut |edge| {
            if edge.hidden || (!include_references && edge.kind == EdgeKind::Reference) {
                return;
            }
            let (Some(src), Some(dst)) = (
                self.visible_endpoint_or_proxy(edge.source),
                self.visible_endpoint_or_proxy(edge.target),
            ) else {
                return;
            };
            adj.entry(src).or_default().push((dst, edge.id));
            adj.entry(dst).or_default().push((src, edge.id));
        });
        while let Some((cur, depth)) = queue.pop_front() {
            if depth >= hops {
                continue;
            }
            if let Some(neighbors) = adj.get(&cur) {
                for &(next, eid) in neighbors {
                    reach.edges.insert(eid);
                    if reach.nodes.insert(next) {
                        queue.push_back((next, depth + 1));
                    }
                }
            }
        }
        reach
    }

    fn directed_subgraph<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        seeds: impl IntoIterator<Item = NodeId>,
        max_depth: Option<usize>,
        reverse: bool,
    ) -> SubgraphReach {
        let mut reach = SubgraphReach::default();
        let mut queue: VecDeque<(NodeId, usize)> = VecDeque::new();
        for seed in seeds {
            if let Some(vis) = self.visible_endpoint_or_proxy(seed)
                && reach.nodes.insert(vis)
            {
                queue.push_back((vis, 0));
            }
        }
        if queue.is_empty() || max_depth == Some(0) {
            return reach;
        }
        if self.last_sync.is_some() {
            while let Some((cur, depth)) = queue.pop_front() {
                if max_depth.is_some_and(|limit| depth >= limit) {
                    continue;
                }
                if self.derived_route().is_some() {
                    if reverse
                        && let Some(parent) = self.navigate_parent(cur)
                        && reach.nodes.insert(parent)
                    {
                        queue.push_back((parent, depth + 1));
                    }
                    if !reverse {
                        for &child in self.hierarchy_children(cur) {
                            if self.is_node_effectively_visible(child) && reach.nodes.insert(child)
                            {
                                queue.push_back((child, depth + 1));
                            }
                        }
                    }
                }
                let Some(incident) = self.node_route_edges.get(&cur) else {
                    continue;
                };
                for &eid in incident {
                    let Some(edge) = source.edge(eid) else {
                        continue;
                    };
                    if edge.hidden || edge.kind == EdgeKind::Reference {
                        continue;
                    }
                    let (Some(src), Some(dst)) = (
                        self.visible_endpoint_or_proxy(edge.source),
                        self.visible_endpoint_or_proxy(edge.target),
                    ) else {
                        continue;
                    };
                    let next = if reverse {
                        if dst == cur { src } else { continue }
                    } else if src == cur {
                        dst
                    } else {
                        continue;
                    };
                    reach.edges.insert(eid);
                    if reach.nodes.insert(next) {
                        queue.push_back((next, depth + 1));
                    }
                }
            }
            return reach;
        }

        let mut adj: FxHashMap<NodeId, Vec<(NodeId, EdgeId)>> = FxHashMap::default();
        source.for_each_edge(&mut |edge| {
            if edge.hidden || edge.kind == EdgeKind::Reference {
                return;
            }
            let (Some(src), Some(dst)) = (
                self.visible_endpoint_or_proxy(edge.source),
                self.visible_endpoint_or_proxy(edge.target),
            ) else {
                return;
            };
            if reverse {
                adj.entry(dst).or_default().push((src, edge.id));
            } else {
                adj.entry(src).or_default().push((dst, edge.id));
            }
        });
        while let Some((cur, depth)) = queue.pop_front() {
            if max_depth.is_some_and(|limit| depth >= limit) {
                continue;
            }
            if let Some(neighbors) = adj.get(&cur) {
                for &(next, eid) in neighbors {
                    reach.edges.insert(eid);
                    if reach.nodes.insert(next) {
                        queue.push_back((next, depth + 1));
                    }
                }
            }
        }
        reach
    }

    /// Resolves the active [`SubgraphReach`] for the current [`Self::emphasis_mode`].
    /// Returns `None` when no emphasis dimming is active (`EmphasisMode::None` or empty selection).
    #[must_use]
    pub fn resolve_emphasis<S: GraphSource + ?Sized>(&self, source: &S) -> Option<SubgraphReach> {
        self.cached_emphasis(source).as_deref().cloned()
    }

    pub(crate) fn cached_emphasis<S: GraphSource + ?Sized>(
        &self,
        source: &S,
    ) -> Option<std::sync::Arc<SubgraphReach>> {
        if self.emphasis_mode == EmphasisMode::None {
            return None;
        }
        let document = source.document_key();
        let Some(topology) = source.revisions().map(|r| r.topology) else {
            return self.compute_emphasis(source).map(std::sync::Arc::new);
        };
        let cache = &self.emphasis_cache.0;
        if let Ok(guard) = cache.read()
            && let Some(entry) = guard.as_ref()
            && entry.document == document
            && entry.topology == topology
            && entry.selection == self.selection
            && entry.mode == self.emphasis_mode
        {
            return entry.reach.clone();
        }
        let reach = self.compute_emphasis(source).map(std::sync::Arc::new);
        let mut guard = cache.write().unwrap_or_else(|err| {
            let mut guard = err.into_inner();
            *guard = None;
            cache.clear_poison();
            guard
        });
        *guard = Some(EmphasisEntry {
            document,
            topology,
            selection: self.selection.clone(),
            mode: self.emphasis_mode.clone(),
            reach: reach.clone(),
        });
        reach
    }

    pub(super) fn invalidate_emphasis(&mut self) {
        self.emphasis_cache = Default::default();
    }

    fn compute_emphasis<S: GraphSource + ?Sized>(&self, source: &S) -> Option<SubgraphReach> {
        let selection_seeds = || {
            self.selection.nodes.iter().copied().chain(
                self.selection
                    .structural_branches
                    .iter()
                    .flat_map(|&child| {
                        [Some(child), self.navigate_parent(child)]
                            .into_iter()
                            .flatten()
                    }),
            )
        };
        match &self.emphasis_mode {
            EmphasisMode::None => None,
            EmphasisMode::SelectionNeighborhood { hops } => {
                if self.selection.is_empty() {
                    return None;
                }
                if !self.selection.nodes.is_empty()
                    || !self.selection.structural_branches.is_empty()
                {
                    let mut reach =
                        self.connected_neighborhood(source, selection_seeds(), *hops, true);
                    reach.edges.extend(self.selection.edges.iter().copied());
                    Some(reach)
                } else {
                    let mut seeds = Vec::new();
                    let mut edges = BTreeSet::new();
                    for &eid in &self.selection.edges {
                        if let Some(e) = source.edge(eid) {
                            edges.insert(eid);
                            seeds.push(e.source);
                            seeds.push(e.target);
                        }
                    }
                    if seeds.is_empty() {
                        return None;
                    }
                    let mut reach = self.connected_neighborhood(source, seeds, *hops, true);
                    reach.edges.extend(edges);
                    Some(reach)
                }
            }
            EmphasisMode::SelectionLineage {
                upstream,
                downstream,
            } => {
                if self.selection.is_empty() {
                    return None;
                }
                let mut seeds: Vec<NodeId> = selection_seeds().collect();
                let mut reach = SubgraphReach::default();
                for &eid in &self.selection.edges {
                    if let Some(e) = source.edge(eid) {
                        reach.edges.insert(eid);
                        seeds.push(e.source);
                        seeds.push(e.target);
                    }
                }
                if seeds.is_empty() {
                    return None;
                }
                for &seed in &seeds {
                    if let Some(vis) = self.visible_endpoint_or_proxy(seed) {
                        reach.nodes.insert(vis);
                    }
                }
                if *upstream {
                    let up = self.upstream_subgraph(source, seeds.iter().copied(), None);
                    reach.nodes.extend(up.nodes);
                    reach.edges.extend(up.edges);
                }
                if *downstream {
                    let down = self.downstream_subgraph(source, seeds.iter().copied(), None);
                    reach.nodes.extend(down.nodes);
                    reach.edges.extend(down.edges);
                }
                Some(reach)
            }
            EmphasisMode::Custom { nodes, edges } => {
                self.custom_emphasis(source, nodes, edges, None)
            }
            EmphasisMode::CustomWithPrimary {
                nodes,
                edges,
                primary,
            } => self.custom_emphasis(source, nodes, edges, Some(*primary)),
        }
    }

    fn custom_emphasis<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        nodes: &BTreeSet<NodeId>,
        edges: &BTreeSet<EdgeId>,
        primary: Option<NodeId>,
    ) -> Option<SubgraphReach> {
        if nodes.is_empty() && edges.is_empty() && primary.is_none() {
            return None;
        }
        let primary = primary.and_then(|id| self.visible_endpoint_or_proxy(id));
        let mut reach = SubgraphReach {
            nodes: nodes
                .iter()
                .filter_map(|&id| self.visible_endpoint_or_proxy(id))
                .chain(primary)
                .collect(),
            edges: edges.clone(),
            primary,
        };
        if edges.is_empty() && !reach.nodes.is_empty() {
            let mut highlight = |edge: crate::EdgeFacts<'_>| {
                if !edge.hidden
                    && let (Some(src), Some(dst)) = (
                        self.visible_endpoint_or_proxy(edge.source),
                        self.visible_endpoint_or_proxy(edge.target),
                    )
                    && reach.nodes.contains(&src)
                    && reach.nodes.contains(&dst)
                {
                    reach.edges.insert(edge.id);
                }
            };
            if self.last_sync.is_some() {
                for edge in reach
                    .nodes
                    .iter()
                    .filter_map(|node| self.node_route_edges.get(node))
                    .flatten()
                    .filter_map(|&edge| source.edge(edge))
                {
                    highlight(edge);
                }
            } else {
                source.for_each_edge(&mut highlight);
            }
        }
        Some(reach)
    }

    /// Returns nodes with incoming edges targeting `node`.
    #[must_use]
    pub fn incomers<S: GraphSource + ?Sized>(&self, source: &S, node: NodeId) -> Vec<NodeId> {
        let mut out = BTreeSet::new();
        source.for_each_node_edge(node, &mut |eid| {
            if let Some(edge) = source.edge(eid)
                && edge.target == node
            {
                out.insert(edge.source);
            }
        });
        out.into_iter().collect()
    }

    /// Returns nodes targeted by outgoing edges leaving `node`.
    #[must_use]
    pub fn outgoers<S: GraphSource + ?Sized>(&self, source: &S, node: NodeId) -> Vec<NodeId> {
        let mut out = BTreeSet::new();
        source.for_each_node_edge(node, &mut |eid| {
            if let Some(edge) = source.edge(eid)
                && edge.source == node
            {
                out.insert(edge.target);
            }
        });
        out.into_iter().collect()
    }

    /// Returns all edge IDs incident to `node`.
    #[must_use]
    pub fn connected_edges<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        node: NodeId,
    ) -> Vec<EdgeId> {
        let mut out = BTreeSet::new();
        source.for_each_node_edge(node, &mut |eid| {
            out.insert(eid);
        });
        out.into_iter().collect()
    }

    /// Finds a shortest directed path from `from` to `to` across edges (and branch parent→child
    /// links when no edge connects them).
    #[must_use]
    pub fn shortest_path<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        from: NodeId,
        to: NodeId,
    ) -> Option<Vec<NodeId>> {
        if source.node(from).is_none() || source.node(to).is_none() {
            return None;
        }
        if from == to {
            return Some(vec![from]);
        }
        let mut parent: FxHashMap<NodeId, NodeId> = FxHashMap::default();
        let mut queue = VecDeque::from([from]);
        parent.insert(from, from);

        let indexed = source.index_capabilities().node_edges;
        let mut outgoing = FxHashMap::<_, BTreeSet<_>>::default();
        if !indexed {
            source.for_each_edge(&mut |edge| {
                if !edge.hidden {
                    outgoing.entry(edge.source).or_default().insert(edge.target);
                }
            });
        }
        while let Some(cur) = queue.pop_front() {
            let mut neighbors = outgoing.remove(&cur).unwrap_or_default();
            if indexed {
                source.for_each_node_edge(cur, &mut |eid| {
                    if let Some(edge) = source.edge(eid)
                        && !edge.hidden
                        && edge.source == cur
                    {
                        neighbors.insert(edge.target);
                    }
                });
            }
            neighbors.extend(self.branch_children(Some(cur)));
            if self.derived_route().is_some() {
                neighbors.extend(self.summaries_by_parent.get(&cur).into_iter().flatten());
            }
            for next in neighbors {
                if parent.contains_key(&next) {
                    continue;
                }
                parent.insert(next, cur);
                if next == to {
                    let mut path = vec![to];
                    let mut p = cur;
                    while p != from {
                        path.push(p);
                        p = parent[&p];
                    }
                    path.push(from);
                    path.reverse();
                    return Some(path);
                }
                queue.push_back(next);
            }
        }
        None
    }
}

#[cfg(test)]
#[path = "../../tests/v015/wave23_emphasis_private.rs"]
mod wave23_emphasis_private;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CanvasPoint, Graph, GraphStore, Node};

    #[test]
    fn poisoned_emphasis_entry_is_rebuilt_before_reuse() {
        let mut graph: Graph = Graph::new();
        let node = graph.add_node(Node::new("card", CanvasPoint::default(), ()));
        let store = GraphStore::new(graph);
        let mut view = CanvasView::new();
        view.sync_graph(&store);
        view.selection_mut()
            .select_node(node, SelectionMode::Replace);
        view.set_emphasis_mode(EmphasisMode::selection_neighborhood(1));
        let original = view.cached_emphasis(&store).unwrap();
        let cache = &view.emphasis_cache.0;
        let interrupted = std::panic::catch_unwind(|| {
            let mut guard = cache.write().unwrap();
            guard.as_mut().unwrap().reach = None;
            panic!("interrupted cache update");
        });
        assert!(interrupted.is_err() && cache.is_poisoned());
        let rebuilt = view.cached_emphasis(&store).unwrap();
        assert_eq!(rebuilt, original);
        assert!(!cache.is_poisoned());
        assert!(std::sync::Arc::ptr_eq(
            &rebuilt,
            &view.cached_emphasis(&store).unwrap()
        ));
    }
}

#[derive(Debug, Clone)]
pub(super) struct LineageCursor {
    anchor: NodeId,
    upstream: bool,
    peers: Vec<NodeId>,
    active: usize,
}

impl CanvasView {
    fn lineage_peers<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        policy: &crate::GraphPolicy,
        anchor: NodeId,
        upstream: bool,
    ) -> Vec<NodeId> {
        let mut peers = Vec::new();
        for &id in self.node_document_edges.get(&anchor).into_iter().flatten() {
            let Some(edge) = source.edge(id) else {
                continue;
            };
            if edge.hidden || self.suppresses(edge.kind) {
                continue;
            }
            let (from, to) = if upstream {
                (edge.target, edge.source)
            } else {
                (edge.source, edge.target)
            };
            if from == anchor && to != anchor {
                peers.push(to);
            }
        }
        if self.derived_route().is_some() {
            if upstream {
                peers.extend(source.node(anchor).and_then(|node| node.branch_parent));
            } else {
                peers.extend_from_slice(self.branch_children(Some(anchor)));
            }
        }
        peers.retain(|&id| {
            self.is_node_effectively_visible(id)
                && source.node(id).is_some_and(|n| policy.node_selectable(&n))
        });
        peers.sort_unstable_by(|a, b| {
            let p = self.nodes[a].rect.origin;
            let q = self.nodes[b].rect.origin;
            p.y.total_cmp(&q.y).then(p.x.total_cmp(&q.x)).then(a.cmp(b))
        });
        peers.dedup();
        peers
    }

    fn single_selected_node(&self) -> Option<NodeId> {
        let id = *self.selection.nodes.first()?;
        (self.selection.nodes.len() == 1
            && self.selection.edges.is_empty()
            && self.selection.structural_branches.is_empty()
            && self.is_node_effectively_visible(id))
        .then_some(id)
    }

    pub(super) fn prune_lineage(&mut self) {
        if self
            .lineage
            .as_ref()
            .is_some_and(|cursor| self.single_selected_node() != Some(cursor.peers[cursor.active]))
        {
            self.lineage = None;
        }
    }

    pub(crate) fn navigate_lineage<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        policy: &crate::GraphPolicy,
        upstream: bool,
    ) -> Option<NodeId> {
        let anchor = self.single_selected_node()?;
        let peers = self.lineage_peers(source, policy, anchor, upstream);
        let next = *peers.first()?;
        self.lineage = (peers.len() > 1).then_some(LineageCursor {
            anchor,
            upstream,
            peers,
            active: 0,
        });
        Some(next)
    }

    pub(crate) fn cycle_lineage<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        policy: &crate::GraphPolicy,
        reverse: bool,
    ) -> Option<NodeId> {
        self.prune_lineage();
        let mut cursor = self.lineage.take()?;
        if !self.is_node_effectively_visible(cursor.anchor)
            || self.lineage_peers(source, policy, cursor.anchor, cursor.upstream) != cursor.peers
        {
            return None;
        }
        let count = cursor.peers.len();
        cursor.active = (cursor.active + if reverse { count - 1 } else { 1 }) % count;
        let next = cursor.peers[cursor.active];
        self.lineage = Some(cursor);
        Some(next)
    }
}
