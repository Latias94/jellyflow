use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, VecDeque, hash_map::Entry};

use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize};

use crate::geometry::{
    CanvasPoint, CanvasRect, CanvasSize, ViewPoint, ViewRect, ViewSize, include_canvas_rect,
};
use crate::ids::{EdgeId, GraphId, NodeId, PortId};
use crate::model::{
    BranchSide, EdgeAnchor, EdgeKind, EdgeRoute, FloatingStrategy, HandlePosition, NodeSizing,
    normalized_origin,
};
use crate::policy::GraphPolicy;
use crate::routing::{
    DEFAULT_EDGE_INTERACTION_WIDTH, DEFAULT_PARALLEL_EDGE_SPACING, EdgeEndpointPosition,
    EdgeFlattenOptions, EdgePath, EdgePosition, FlattenedEdgePath, HandleBounds, flatten_edge_path,
    flattened_edge_distance, handle_anchor_position, resolve_anchor_position, resolve_edge_path_ex,
};
use crate::scene::CanvasHitTarget;
use crate::spatial::HierarchicalSpatialIndex;
use crate::store::{EdgeFacts, GraphDelta, GraphSource, NodeFacts, PortFacts};
use crate::viewport::{ViewportBookmark, ViewportTransform, fit_viewport};

const DEFAULT_FALLBACK_NODE_SIZE: CanvasSize = CanvasSize::new(220.0, 120.0);
const SYNC_GEOMETRY_EPSILON: f32 = 1e-3;
const MEASURE_GEOMETRY_EPSILON: f32 = 0.25;
const PORT_OVERHANG_MARGIN_CANVAS: f32 = 24.0;

/// Selection update mode driven by native modifier keys.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum SelectionMode {
    #[default]
    Replace,
    Add,
    Toggle,
}

/// Visual emphasis tier computed per visible node, edge, label, and minimap entry from
/// [`EmphasisMode`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub enum NodeEmphasis {
    /// Default unweighted presentation (when [`EmphasisMode::None`] is active).
    #[default]
    Normal,
    /// Part of the active focus set (selection neighborhood, upstream/downstream lineage, search
    /// hits, or custom filter).
    Highlighted,
    /// Outside the active focus set; adapters typically dim opacity so highlighted subgraphs pop.
    Dimmed,
}

/// Result of a headless subgraph traversal (`upstream_subgraph`, `downstream_subgraph`, or
/// `connected_neighborhood`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SubgraphReach {
    pub nodes: BTreeSet<NodeId>,
    pub edges: BTreeSet<EdgeId>,
}

impl SubgraphReach {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty() && self.edges.is_empty()
    }

    #[must_use]
    pub fn node_emphasis(&self, node: NodeId) -> NodeEmphasis {
        if self.nodes.contains(&node) {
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

/// View-scoped focus/emphasis policy projecting [`NodeEmphasis`] onto nodes, edges, labels, and
/// minimap rects without mutating the underlying graph or Undo history.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum EmphasisMode {
    /// No emphasis filtering (`O(1)` zero-allocation fast path; every element is `Normal`).
    #[default]
    None,
    /// Highlights the active selection and all connected nodes/edges within `hops` undirected steps.
    SelectionNeighborhood { hops: usize },
    /// Highlights directed upstream/downstream dataflow or hierarchy chains from the selection.
    SelectionLineage { upstream: bool, downstream: bool },
    /// Highlights an explicit set of nodes and edges (ideal for search, `#tag` filters, or
    /// workflow execution traces). When `edges` is empty, visible edges whose endpoints are both
    /// in `nodes` are highlighted automatically.
    Custom {
        nodes: BTreeSet<NodeId>,
        edges: BTreeSet<EdgeId>,
    },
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
        Self::Custom {
            nodes: nodes.into_iter().collect(),
            edges: BTreeSet::new(),
        }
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
}

/// View-local selected nodes and edges.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Selection {
    pub nodes: BTreeSet<NodeId>,
    pub edges: BTreeSet<EdgeId>,
}

impl Selection {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty() && self.edges.is_empty()
    }

    pub fn clear(&mut self) {
        self.nodes.clear();
        self.edges.clear();
    }

    pub fn select_node(&mut self, id: NodeId, mode: SelectionMode) {
        match mode {
            SelectionMode::Replace => {
                self.nodes.clear();
                self.edges.clear();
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

    pub fn select_edge(&mut self, id: EdgeId, mode: SelectionMode) {
        match mode {
            SelectionMode::Replace => {
                self.nodes.clear();
                self.edges.clear();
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

/// Distinguishes canonical (`Full` resting) layout measurements from transient presentation-only
/// measurements (`Compact`/`Overview` LOD cards or active resize previews).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum MeasurementKind {
    /// Authoritative measurement from a resting `Full`-LOD card; updates `canonical_size`.
    #[default]
    Canonical,
    /// Presentation-only measurement (LOD summary card or live preview); never corrupts canonical
    /// cached dimensions or routes.
    PresentationOnly,
}

/// Serializable view state separate from graph documents (viewport, selection, draw order,
/// view-local fold overrides, hoist focus root, and viewport bookmarks).
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct ViewState {
    pub viewport: ViewportTransform,
    pub selection: Selection,
    pub draw_order: Vec<NodeId>,
    #[serde(default)]
    pub fold_overrides: BTreeMap<NodeId, bool>,
    #[serde(default)]
    pub focus_root: Option<NodeId>,
    #[serde(default)]
    pub bookmarks: Vec<ViewportBookmark>,
}

impl ViewState {
    #[must_use]
    pub fn with_bookmarks(mut self, bookmarks: Vec<ViewportBookmark>) -> Self {
        self.bookmarks = bookmarks;
        self
    }
}

/// One row of a synchronized flat outline projection derived from the visible mindmap branch tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutlineRow {
    pub node: NodeId,
    pub depth: usize,
    pub parent: Option<NodeId>,
    pub sibling_index: usize,
    pub has_children: bool,
    pub collapsed: bool,
    pub collapsed_descendant_count: usize,
    pub selected: bool,
    pub is_focus_root: bool,
}

/// Port bounds reported by a native UI layout pass in node-local canvas coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MeasuredPort {
    pub id: PortId,
    /// Port rectangle relative to the owning node's top-left corner, in canvas units.
    pub rect_in_node: CanvasRect,
    pub side: HandlePosition,
}

/// Cached canvas-space geometry for one port.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PortGeometry {
    pub id: PortId,
    pub node: NodeId,
    pub rect_in_node: CanvasRect,
    pub bounds: CanvasRect,
    pub anchor: EdgeEndpointPosition,
}

#[derive(Debug, Clone, Copy)]
struct CachedPortGeometry {
    geometry: PortGeometry,
    graph_side_at_measurement: (Option<HandlePosition>, HandlePosition),
}

/// Cached resolved route for one visible edge, including pre-flattened segments for zero-alloc
/// hover hit-testing and collapsed-branch proxy metadata.
#[derive(Debug, Clone, PartialEq)]
pub struct CachedEdgeRoute {
    pub edge: EdgeId,
    /// Effective source node (differs from `edge.source` when redirected to a collapsed ancestor).
    pub effective_source: NodeId,
    /// Effective target node (differs from `edge.target` when redirected to a collapsed ancestor).
    pub effective_target: NodeId,
    /// `true` when either endpoint is proxied onto a visible collapsed ancestor node.
    pub proxied: bool,
    pub endpoints: EdgePosition,
    pub path: EdgePath,
    pub flattened: FlattenedEdgePath,
    pub bounds: CanvasRect,
    pub interaction_width: f32,
}

#[derive(Debug, Clone)]
struct InternalNode {
    rect: CanvasRect,
    canonical_size: Option<CanvasSize>,
    sizing: NodeSizing,
    origin: (f32, f32),
    z_index: i32,
    draw_rank: u64,
    branch_parent: Option<NodeId>,
    sibling_order: i64,
    branch_side: BranchSide,
    doc_collapsed: bool,
    container: Option<NodeId>,
    is_container: bool,
    doc_hidden: bool,
    in_focus_scope: bool,
    effectively_visible: bool,
    collapsed_descendant_count: usize,
    visible_ancestor_proxy: Option<NodeId>,
}

impl InternalNode {
    fn hierarchy_differs(&self, node: &NodeFacts<'_>) -> bool {
        self.draw_rank == u64::MAX
            || self.branch_parent != node.branch_parent
            || self.sibling_order != node.sibling_order
            || self.branch_side != node.branch_side
            || self.doc_collapsed != node.collapsed
            || self.container != node.container
            || self.doc_hidden != node.hidden
    }
}

#[derive(Debug, Clone, PartialEq)]
struct EdgeRouteFingerprint {
    source: NodeId,
    target: NodeId,
    effective_source: Option<NodeId>,
    effective_target: Option<NodeId>,
    source_anchor: EdgeAnchor,
    target_anchor: EdgeAnchor,
    route: EdgeRoute,
    waypoints: Vec<CanvasPoint>,
    interaction_width: Option<f32>,
    hidden: bool,
    src_port_side: Option<HandlePosition>,
    dst_port_side: Option<HandlePosition>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct ParallelAnchor {
    node: NodeId,
    port: Option<PortId>,
}

impl ParallelAnchor {
    fn effective(node: NodeId, document_node: NodeId, anchor: EdgeAnchor) -> Self {
        Self {
            node,
            port: if node == document_node {
                anchor.port_id()
            } else {
                None
            },
        }
    }
}

type ParallelPair = (ParallelAnchor, ParallelAnchor);

/// Per-canvas view state and ephemeral geometry, fold/hoist, route, and spatial caches.
///
/// Measured node sizes and port positions live strictly here and are never written back into the
/// authoritative graph document.
#[derive(Debug, Clone)]
pub struct CanvasView {
    pub viewport: ViewportTransform,
    pub selection: Selection,
    pub emphasis_mode: EmphasisMode,
    pub draw_order: Vec<NodeId>,
    pub default_node_size: CanvasSize,
    nodes: FxHashMap<NodeId, InternalNode>,
    branch_children: FxHashMap<Option<NodeId>, Vec<NodeId>>,
    outline_cycle_roots: Vec<NodeId>,
    container_children: FxHashMap<NodeId, Vec<NodeId>>,
    fold_overrides: FxHashMap<NodeId, bool>,
    focus_root: Option<NodeId>,
    bookmarks: Vec<ViewportBookmark>,
    next_draw_rank: u64,
    node_ports: FxHashMap<NodeId, Vec<PortId>>,
    port_geometry: FxHashMap<PortId, CachedPortGeometry>,
    min_measured_port_hit_size: Option<f32>,
    min_node_hit_size: Option<f32>,
    routes: FxHashMap<EdgeId, CachedEdgeRoute>,
    edge_fingerprints: FxHashMap<EdgeId, EdgeRouteFingerprint>,
    edge_pairs: FxHashMap<ParallelPair, Vec<EdgeId>>,
    edge_pair_of: FxHashMap<EdgeId, ParallelPair>,
    node_route_edges: FxHashMap<NodeId, FxHashSet<EdgeId>>,
    max_edge_interaction_width: f32,
    node_index: HierarchicalSpatialIndex<NodeId>,
    edge_index: HierarchicalSpatialIndex<EdgeId>,
    dirty_edges: FxHashSet<EdgeId>,
    scene_rev: u64,
    cached_content_bounds: Option<Option<CanvasRect>>,
    last_sync: Option<(GraphId, Option<(u64, u64)>)>,
}

impl Default for CanvasView {
    fn default() -> Self {
        Self::new()
    }
}

impl CanvasView {
    #[must_use]
    pub fn new() -> Self {
        Self {
            viewport: ViewportTransform::default(),
            selection: Selection::default(),
            emphasis_mode: EmphasisMode::None,
            draw_order: Vec::new(),
            default_node_size: DEFAULT_FALLBACK_NODE_SIZE,
            nodes: FxHashMap::default(),
            branch_children: FxHashMap::default(),
            outline_cycle_roots: Vec::new(),
            container_children: FxHashMap::default(),
            fold_overrides: FxHashMap::default(),
            focus_root: None,
            bookmarks: Vec::new(),
            next_draw_rank: 0,
            node_ports: FxHashMap::default(),
            port_geometry: FxHashMap::default(),
            min_measured_port_hit_size: None,
            min_node_hit_size: None,
            routes: FxHashMap::default(),
            edge_fingerprints: FxHashMap::default(),
            edge_pairs: FxHashMap::default(),
            edge_pair_of: FxHashMap::default(),
            node_route_edges: FxHashMap::default(),
            max_edge_interaction_width: DEFAULT_EDGE_INTERACTION_WIDTH,
            node_index: HierarchicalSpatialIndex::default(),
            edge_index: HierarchicalSpatialIndex::default(),
            dirty_edges: FxHashSet::default(),
            scene_rev: 0,
            cached_content_bounds: None,
            last_sync: None,
        }
    }

    /// Exports sanitized persistent view state.
    #[must_use]
    pub fn save_state(&self) -> ViewState {
        let fold_overrides: BTreeMap<NodeId, bool> =
            self.fold_overrides.iter().map(|(&k, &v)| (k, v)).collect();
        ViewState {
            viewport: self.viewport,
            selection: self.selection.clone(),
            draw_order: self.draw_order.clone(),
            fold_overrides,
            focus_root: self.focus_root,
            bookmarks: self.bookmarks.clone(),
        }
    }

    /// Restores view state and prunes any IDs missing from `source`.
    pub fn restore_state<S: GraphSource + ?Sized>(&mut self, state: ViewState, source: &S) {
        self.sync_graph(source);
        if state.viewport.is_valid() {
            self.viewport = state.viewport;
        }
        self.selection = state.selection;
        self.draw_order = state.draw_order;
        self.fold_overrides = state
            .fold_overrides
            .into_iter()
            .filter(|(id, _)| self.nodes.contains_key(id))
            .collect();
        self.focus_root = state.focus_root.filter(|id| self.nodes.contains_key(id));
        self.bookmarks = state.bookmarks;
        self.sync_draw_order();
        self.recompute_visibility_and_folds(source);
    }

    #[must_use]
    pub fn bookmarks(&self) -> &[ViewportBookmark] {
        &self.bookmarks
    }

    /// Saves the current viewport and focus root under `name`, replacing a bookmark of that name.
    pub fn save_bookmark(&mut self, name: impl Into<String>) {
        let bookmark = ViewportBookmark::new(name, self.viewport).with_focus_root(self.focus_root);
        if let Some(existing) = self.bookmarks.iter_mut().find(|b| b.name == bookmark.name) {
            *existing = bookmark;
        } else {
            self.bookmarks.push(bookmark);
        }
    }

    pub fn remove_bookmark(&mut self, name: &str) -> bool {
        let before = self.bookmarks.len();
        self.bookmarks.retain(|bookmark| bookmark.name != name);
        self.bookmarks.len() != before
    }

    #[must_use]
    pub fn bookmark(&self, name: &str) -> Option<&ViewportBookmark> {
        self.bookmarks.iter().find(|bookmark| bookmark.name == name)
    }

    // -----------------------------------------------------------------------
    // Dual-layer folding & focus hoist (view-scoped, zero Undo pollution)
    // -----------------------------------------------------------------------

    /// Returns whether `node`'s branch children are effectively collapsed in this view.
    #[must_use]
    pub fn is_collapsed(&self, node: NodeId) -> bool {
        if let Some(&override_val) = self.fold_overrides.get(&node) {
            return override_val;
        }
        self.nodes.get(&node).is_some_and(|n| n.doc_collapsed)
    }

    /// Sets or clears a view-local collapse override for `node` without mutating the document.
    /// Pass `None` to inherit the document's `Node::collapsed` default.
    pub fn set_view_collapsed<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        node: NodeId,
        collapsed: Option<bool>,
    ) -> bool {
        if !self.nodes.contains_key(&node) {
            return false;
        }
        let before = self.is_collapsed(node);
        match collapsed {
            Some(val) => {
                self.fold_overrides.insert(node, val);
            }
            None => {
                self.fold_overrides.remove(&node);
            }
        }
        let after = self.is_collapsed(node);
        if before == after {
            return false;
        }
        self.recompute_visibility_and_folds(source);
        true
    }

    /// Toggles `node`'s view-local collapse state without touching document Undo history.
    pub fn toggle_view_collapsed<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        node: NodeId,
    ) -> bool {
        if !self.nodes.contains_key(&node) {
            return false;
        }
        let next = !self.is_collapsed(node);
        self.set_view_collapsed(source, node, Some(next))
    }

    /// Clears all view-local fold overrides so every branch inherits document defaults.
    pub fn clear_view_fold_overrides<S: GraphSource + ?Sized>(&mut self, source: &S) -> bool {
        if self.fold_overrides.is_empty() {
            return false;
        }
        self.fold_overrides.clear();
        self.recompute_visibility_and_folds(source);
        true
    }

    /// Returns the number of branch descendants currently hidden beneath collapsed node `node`
    /// (suitable for rendering a `+N` collapsed-subtree badge).
    #[must_use]
    pub fn collapsed_descendant_count(&self, node: NodeId) -> usize {
        self.nodes
            .get(&node)
            .map_or(0, |n| n.collapsed_descendant_count)
    }

    /// Returns the active view-local hoist/focus subtree root, if any.
    #[must_use]
    pub fn focus_root(&self) -> Option<NodeId> {
        self.focus_root
    }

    /// Sets or clears the view-local focus hoist root (`Some(node)` hides nodes outside `node`'s
    /// branch subtree without mutating the document).
    pub fn set_focus_root<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        root: Option<NodeId>,
    ) -> bool {
        let next = root.filter(|id| self.nodes.contains_key(id));
        if self.focus_root == next {
            return false;
        }
        self.focus_root = next;
        self.recompute_visibility_and_folds(source);
        true
    }

    /// Returns the ancestor breadcrumb chain from the top branch root down to `focus_root`
    /// (empty when not hoisted).
    #[must_use]
    pub fn focus_breadcrumbs(&self) -> Vec<NodeId> {
        let Some(root) = self.focus_root else {
            return Vec::new();
        };
        let mut chain = self.ancestors(root);
        chain.reverse();
        chain.push(root);
        chain
    }

    /// Returns `true` if `node` is currently visible (not document-hidden, inside `focus_root`, and
    /// not inside a collapsed ancestor).
    #[must_use]
    pub fn is_node_effectively_visible(&self, node: NodeId) -> bool {
        self.nodes.get(&node).is_some_and(|n| n.effectively_visible)
    }

    /// Maps `node` to itself if visible, or to its nearest visible collapsed ancestor if folded.
    /// Returns `None` if `node` is document-hidden or outside `focus_root`.
    #[must_use]
    pub fn visible_endpoint_or_proxy(&self, node: NodeId) -> Option<NodeId> {
        let internal = self.nodes.get(&node)?;
        if internal.doc_hidden || !internal.in_focus_scope {
            return None;
        }
        if internal.effectively_visible {
            Some(node)
        } else {
            internal.visible_ancestor_proxy
        }
    }

    /// Returns `true` if `node` currently has at least one branch child in the synchronized tree.
    #[must_use]
    pub fn has_branch_children(&self, node: NodeId) -> bool {
        self.branch_children
            .get(&Some(node))
            .is_some_and(|children| !children.is_empty())
    }

    /// Updates the view-scoped [`EmphasisMode`], returning `true` when it changed.
    pub fn set_emphasis_mode(&mut self, mode: EmphasisMode) -> bool {
        if self.emphasis_mode == mode {
            return false;
        }
        self.emphasis_mode = mode;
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
        match &self.emphasis_mode {
            EmphasisMode::None => None,
            EmphasisMode::SelectionNeighborhood { hops } => {
                if self.selection.is_empty() {
                    return None;
                }
                if !self.selection.nodes.is_empty() {
                    let mut reach = self.connected_neighborhood(
                        source,
                        self.selection.nodes.iter().copied(),
                        *hops,
                        true,
                    );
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
                let mut seeds: Vec<NodeId> = self.selection.nodes.iter().copied().collect();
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
                if nodes.is_empty() && edges.is_empty() {
                    return None;
                }
                let mut reach = SubgraphReach {
                    nodes: nodes
                        .iter()
                        .filter_map(|&id| self.visible_endpoint_or_proxy(id))
                        .collect(),
                    edges: edges.clone(),
                };
                if edges.is_empty() && !reach.nodes.is_empty() {
                    if self.last_sync.is_some() {
                        for &nid in &reach.nodes {
                            if let Some(incident) = self.node_route_edges.get(&nid) {
                                for &eid in incident {
                                    if let Some(edge) = source.edge(eid)
                                        && !edge.hidden
                                        && let (Some(src), Some(dst)) = (
                                            self.visible_endpoint_or_proxy(edge.source),
                                            self.visible_endpoint_or_proxy(edge.target),
                                        )
                                        && reach.nodes.contains(&src)
                                        && reach.nodes.contains(&dst)
                                    {
                                        reach.edges.insert(eid);
                                    }
                                }
                            }
                        }
                    } else {
                        source.for_each_edge(&mut |edge| {
                            if edge.hidden {
                                return;
                            }
                            if let (Some(src), Some(dst)) = (
                                self.visible_endpoint_or_proxy(edge.source),
                                self.visible_endpoint_or_proxy(edge.target),
                            ) && reach.nodes.contains(&src)
                                && reach.nodes.contains(&dst)
                            {
                                reach.edges.insert(edge.id);
                            }
                        });
                    }
                }
                Some(reach)
            }
        }
    }

    // -----------------------------------------------------------------------
    // Synchronization (O(1) steady-state & O(V+E) cold sync + O(dirty) delta)
    // -----------------------------------------------------------------------

    /// Synchronizes view caches, hierarchy projections, draw order, and selection with `source`.
    ///
    /// - `O(1)` no-op when `source.revisions()` returns `Some(revs)` whose `(topology, geometry)`
    ///   key and `source.source_id()` match the last sync — content-only text edits cost zero!
    /// - Document swaps with matching revision numbers (e.g. both at `0`) always trigger a full
    ///   resync because `source_id()` differs.
    /// - Cold sync runs in `O(V + E)` even on unindexed custom `GraphSource` implementations.
    pub fn sync_graph<S: GraphSource + ?Sized>(&mut self, source: &S) {
        let source_id = source.source_id();
        let spatial_key = source.revisions().map(|r| r.spatial_key());
        if spatial_key.is_some() && self.last_sync == Some((source_id, spatial_key)) {
            return;
        }
        self.sync_full(source, source_id, spatial_key);
    }

    fn sync_full<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        source_id: GraphId,
        spatial_key: Option<(u64, u64)>,
    ) {
        let switching_document = self
            .last_sync
            .is_some_and(|(prev_id, _)| prev_id != source_id);
        if switching_document {
            self.reset_document_caches();
        }
        let mut live_nodes = FxHashSet::default();
        let mut moved_or_changed_nodes = FxHashSet::default();
        let mut hierarchy_dirty = switching_document || self.last_sync.is_none();
        self.last_sync = Some((source_id, spatial_key));
        let mut bounds_dirty = switching_document;

        source.for_each_node(&mut |node| {
            live_nodes.insert(node.id);
            if let Some(existing) = self.nodes.get(&node.id) {
                hierarchy_dirty |= existing.hierarchy_differs(&node);
                if self.update_synced_node(&node) {
                    bounds_dirty = true;
                    moved_or_changed_nodes.insert(node.id);
                }
            } else {
                hierarchy_dirty = true;
                bounds_dirty = true;
                moved_or_changed_nodes.insert(node.id);
                let expected_size = node.sizing.resolve(None, self.default_node_size);
                let rect = node_rect_from_facts(&node, expected_size);
                self.nodes.insert(
                    node.id,
                    InternalNode {
                        rect,
                        canonical_size: None,
                        sizing: node.sizing,
                        origin: normalized_origin(node.origin),
                        z_index: node.z_index,
                        draw_rank: u64::MAX,
                        branch_parent: node.branch_parent,
                        sibling_order: node.sibling_order,
                        branch_side: node.branch_side,
                        doc_collapsed: node.collapsed,
                        container: node.container,
                        is_container: node.is_container,
                        doc_hidden: node.hidden,
                        in_focus_scope: true,
                        effectively_visible: !node.hidden,
                        collapsed_descendant_count: 0,
                        visible_ancestor_proxy: None,
                    },
                );
            }
        });

        // Prune removed nodes.
        let dead_nodes: Vec<NodeId> = self
            .nodes
            .keys()
            .copied()
            .filter(|id| !live_nodes.contains(id))
            .collect();
        if !dead_nodes.is_empty() {
            hierarchy_dirty = true;
            bounds_dirty = true;
            for id in dead_nodes {
                self.nodes.remove(&id);
                self.fold_overrides.remove(&id);
                if self.focus_root == Some(id) {
                    self.focus_root = None;
                }
                self.node_index.remove(id);
                self.invalidate_node_ports(id);
            }
        }

        self.sync_draw_order();

        // Rebuild branch/container hierarchy & visibility if anything structural changed.
        if hierarchy_dirty {
            self.rebuild_hierarchy_and_visibility(&mut moved_or_changed_nodes);
            bounds_dirty = true;
        }
        if bounds_dirty {
            self.cached_content_bounds = None;
        }

        let nodes = &self.nodes;
        self.selection
            .nodes
            .retain(|id| nodes.get(id).is_some_and(|n| n.effectively_visible));

        // Prune stale measured ports.
        let mut invalidated_ports = FxHashSet::default();
        self.port_geometry.retain(|&id, cached| {
            if source.port(id).is_some_and(|port| {
                live_nodes.contains(&port.node)
                    && cached.geometry.node == port.node
                    && cached.graph_side_at_measurement == (port.side, port.resolved_side())
            }) {
                return true;
            }
            invalidated_ports.insert(id);
            false
        });
        self.node_ports.retain(|_, ports| {
            ports.retain(|pid| self.port_geometry.contains_key(pid));
            !ports.is_empty()
        });

        // Single-pass O(E) edge diff & dirty marking (never O(V * E)!).
        let mut live_edges = FxHashSet::default();
        let mut max_width = DEFAULT_EDGE_INTERACTION_WIDTH;
        let mut pair_members_changed = FxHashSet::default();

        source.for_each_edge(&mut |edge| {
            live_edges.insert(edge.id);
            max_width = max_width.max(edge_query_width(edge.interaction_width));
            let fp = self.edge_fingerprint(source, &edge);
            let (eff_src, eff_dst, hidden) = (fp.effective_source, fp.effective_target, fp.hidden);

            self.update_edge_projection(&edge, eff_src.zip(eff_dst), &mut pair_members_changed);
            let fp_changed = self.edge_fingerprints.get(&edge.id) != Some(&fp);
            if fp_changed {
                self.edge_fingerprints.insert(edge.id, fp);
            }

            let endpoint_moved = moved_or_changed_nodes.contains(&edge.source)
                || moved_or_changed_nodes.contains(&edge.target)
                || eff_src.is_some_and(|s| moved_or_changed_nodes.contains(&s))
                || eff_dst.is_some_and(|t| moved_or_changed_nodes.contains(&t));
            let port_invalidated = edge
                .source_anchor
                .port_id()
                .is_some_and(|p| invalidated_ports.contains(&p))
                || edge
                    .target_anchor
                    .port_id()
                    .is_some_and(|p| invalidated_ports.contains(&p));

            if fp_changed
                || endpoint_moved
                || port_invalidated
                || (!hidden && !self.routes.contains_key(&edge.id))
            {
                self.dirty_edges.insert(edge.id);
            }
        });
        self.max_edge_interaction_width = max_width;

        // Prune removed edges.
        let dead_edges: Vec<EdgeId> = self
            .edge_fingerprints
            .keys()
            .copied()
            .filter(|id| !live_edges.contains(id))
            .collect();
        for id in dead_edges {
            self.remove_synced_edge(id, &mut pair_members_changed);
        }

        // Parallel siblings need fresh offsets whenever group cardinality changes.
        self.invalidate_parallel_routes(pair_members_changed);

        self.prune_edge_selection();
    }

    fn update_synced_node(&mut self, node: &NodeFacts<'_>) -> bool {
        let Some(existing) = self.nodes.get_mut(&node.id) else {
            return false;
        };
        // When fixed axes become automatic, wait for new measurements on those axes.
        let width_unfixed =
            existing.sizing.explicit_width().is_some() && node.sizing.explicit_width().is_none();
        let height_unfixed =
            existing.sizing.explicit_height().is_some() && node.sizing.explicit_height().is_none();
        if width_unfixed && height_unfixed {
            existing.canonical_size = None;
        } else if let Some(size) = existing.canonical_size.as_mut() {
            if width_unfixed {
                size.width = self.default_node_size.width;
            }
            if height_unfixed {
                size.height = self.default_node_size.height;
            }
        }

        let expected_size = node
            .sizing
            .resolve(existing.canonical_size, self.default_node_size);
        let rect = node_rect_from_facts(node, expected_size);
        let prev_rect = existing.rect;
        existing.rect = rect;
        existing.sizing = node.sizing;
        existing.origin = normalized_origin(node.origin);
        existing.z_index = node.z_index;
        existing.branch_parent = node.branch_parent;
        existing.sibling_order = node.sibling_order;
        existing.branch_side = node.branch_side;
        existing.doc_collapsed = node.collapsed;
        existing.container = node.container;
        existing.is_container = node.is_container;
        existing.doc_hidden = node.hidden;

        if prev_rect == rect {
            return false;
        }
        if existing.effectively_visible {
            self.node_index.upsert(node.id, rect);
        }
        if !sizes_close(prev_rect.size, rect.size, MEASURE_GEOMETRY_EPSILON) {
            self.invalidate_node_ports(node.id);
        } else {
            self.reproject_node_ports(node.id, rect);
        }
        true
    }

    /// Fast `O(dirty)` view sync for controlled or incremental callers that know exactly which
    /// nodes and edges changed. Include edges whose port attachments changed. Falls back to a full
    /// sync on document switches, structural node changes, or untracked measured-port changes.
    /// An empty delta on an already synced, versionless document means there are no changes.
    pub fn sync_delta<S: GraphSource + ?Sized>(&mut self, source: &S, delta: &GraphDelta) {
        let source_id = source.source_id();
        let spatial_key = source.revisions().map(|r| r.spatial_key());
        if delta.is_empty() {
            if self.last_sync != Some((source_id, spatial_key)) {
                self.sync_full(source, source_id, spatial_key);
            }
            return;
        }
        let previous_topology = self.last_sync.and_then(|(_, key)| key.map(|key| key.0));
        let ports_may_have_changed = !self.port_geometry.is_empty()
            && (spatial_key.is_none() || spatial_key.map(|key| key.0) != previous_topology);
        if delta.hierarchy_changed
            || !delta.removed_nodes.is_empty()
            || ports_may_have_changed
            || self
                .last_sync
                .is_none_or(|(prev_id, _)| prev_id != source_id)
        {
            self.sync_full(source, source_id, spatial_key);
            return;
        }
        // Check the entire node delta before mutating caches. A new or changed hierarchy member
        // needs the full projection, including draw ranks and edges affected by folding or hoist.
        let mut dirty_nodes = Vec::with_capacity(delta.dirty_nodes.len());
        for &id in &delta.dirty_nodes {
            let Some(node) = source.node(id).filter(|node| {
                self.nodes
                    .get(&id)
                    .is_some_and(|existing| !existing.hierarchy_differs(node))
            }) else {
                self.sync_full(source, source_id, spatial_key);
                return;
            };
            dirty_nodes.push(node);
        }
        self.last_sync = Some((source_id, spatial_key));

        for node in dirty_nodes {
            if self.update_synced_node(&node) {
                self.cached_content_bounds = None;
                self.dirty_edges.extend(
                    self.node_route_edges
                        .get(&node.id)
                        .into_iter()
                        .flatten()
                        .copied(),
                );
            }
        }

        let mut pair_changed = FxHashSet::default();
        let previous_max_width = self.max_edge_interaction_width;
        let mut width_may_shrink = false;
        for &id in delta.dirty_edges.iter().chain(&delta.removed_edges) {
            let prev_width = self
                .edge_fingerprints
                .get(&id)
                .and_then(|fp| fp.interaction_width);
            let edge = source.edge(id);
            let width = edge_query_width(edge.as_ref().and_then(|edge| edge.interaction_width));
            width_may_shrink |=
                prev_width == Some(previous_max_width) && width < previous_max_width;
            self.max_edge_interaction_width = self.max_edge_interaction_width.max(width);
            if let Some(edge) = edge {
                let fp = self.edge_fingerprint(source, &edge);
                if fp.hidden {
                    self.selection.edges.remove(&id);
                }
                self.update_edge_projection(
                    &edge,
                    fp.effective_source.zip(fp.effective_target),
                    &mut pair_changed,
                );
                self.edge_fingerprints.insert(id, fp);
                self.dirty_edges.insert(id);
            } else {
                self.remove_synced_edge(id, &mut pair_changed);
            }
        }
        if width_may_shrink && self.max_edge_interaction_width == previous_max_width {
            self.max_edge_interaction_width = self
                .edge_fingerprints
                .values()
                .map(|fp| edge_query_width(fp.interaction_width))
                .fold(DEFAULT_EDGE_INTERACTION_WIDTH, f32::max);
        }
        self.invalidate_parallel_routes(pair_changed);
    }

    fn reset_document_caches(&mut self) {
        self.nodes.clear();
        self.branch_children.clear();
        self.outline_cycle_roots.clear();
        self.container_children.clear();
        self.fold_overrides.clear();
        self.focus_root = None;
        self.bookmarks.clear();
        self.draw_order.clear();
        self.selection.clear();
        if matches!(self.emphasis_mode, EmphasisMode::Custom { .. }) {
            self.emphasis_mode = EmphasisMode::None;
        }
        self.node_ports.clear();
        self.port_geometry.clear();
        self.routes.clear();
        self.edge_fingerprints.clear();
        self.edge_pairs.clear();
        self.edge_pair_of.clear();
        self.node_route_edges.clear();
        self.node_index.clear();
        self.edge_index.clear();
        self.dirty_edges.clear();
        self.scene_rev = self.scene_rev.wrapping_add(1);
        self.cached_content_bounds = None;
        self.max_edge_interaction_width = DEFAULT_EDGE_INTERACTION_WIDTH;
    }

    fn recompute_visibility_and_folds<S: GraphSource + ?Sized>(&mut self, source: &S) {
        let mut changed = FxHashSet::default();
        self.rebuild_hierarchy_and_visibility(&mut changed);
        self.cached_content_bounds = None;
        let nodes = &self.nodes;
        self.selection
            .nodes
            .retain(|id| nodes.get(id).is_some_and(|n| n.effectively_visible));

        // Re-evaluate effective edge endpoints (proxying / un-proxying).
        let mut pair_changed = FxHashSet::default();
        source.for_each_edge(&mut |edge| {
            let (eff_src, eff_dst, hidden) = self.resolve_effective_edge_endpoints(&edge);
            self.update_edge_projection(&edge, eff_src.zip(eff_dst), &mut pair_changed);
            if let Some(fp) = self.edge_fingerprints.get_mut(&edge.id) {
                if fp.effective_source != eff_src
                    || fp.effective_target != eff_dst
                    || fp.hidden != hidden
                {
                    fp.effective_source = eff_src;
                    fp.effective_target = eff_dst;
                    fp.hidden = hidden;
                    self.dirty_edges.insert(edge.id);
                }
            } else {
                let fp = self.edge_fingerprint(source, &edge);
                self.edge_fingerprints.insert(edge.id, fp);
                self.dirty_edges.insert(edge.id);
            }
        });
        self.invalidate_parallel_routes(pair_changed);
        self.prune_edge_selection();
    }

    fn rebuild_hierarchy_and_visibility(&mut self, changed_nodes: &mut FxHashSet<NodeId>) {
        self.branch_children.clear();
        self.container_children.clear();

        let mut branch_map: FxHashMap<Option<NodeId>, Vec<(i64, NodeId)>> = FxHashMap::default();
        for (&id, node) in &self.nodes {
            let parent = node
                .branch_parent
                .filter(|p| *p != id && self.nodes.contains_key(p));
            branch_map
                .entry(parent)
                .or_default()
                .push((node.sibling_order, id));
            if let Some(cid) = node
                .container
                .filter(|c| *c != id && self.nodes.contains_key(c))
            {
                self.container_children.entry(cid).or_default().push(id);
            }
        }
        for (parent, mut list) in branch_map {
            list.sort();
            self.branch_children
                .insert(parent, list.into_iter().map(|(_, id)| id).collect());
        }
        for children in self.container_children.values_mut() {
            children.sort();
        }

        // Compute focus scope.
        let mut focus_set: Option<FxHashSet<NodeId>> = None;
        if let Some(root) = self.focus_root.filter(|id| self.nodes.contains_key(id)) {
            let mut scope = FxHashSet::default();
            let mut queue = VecDeque::from([root]);
            while let Some(cur) = queue.pop_front() {
                if !scope.insert(cur) {
                    continue;
                }
                if let Some(children) = self.branch_children.get(&Some(cur)) {
                    for &child in children {
                        queue.push_back(child);
                    }
                }
            }
            focus_set = Some(scope);
        }

        // Reset derived visibility fields before top-down walk.
        let prev_vis: FxHashMap<NodeId, (bool, Option<NodeId>)> = self
            .nodes
            .iter()
            .map(|(&id, n)| (id, (n.effectively_visible, n.visible_ancestor_proxy)))
            .collect();

        for (&id, node) in &mut self.nodes {
            node.in_focus_scope = focus_set.as_ref().is_none_or(|s| s.contains(&id));
            node.effectively_visible = false;
            node.collapsed_descendant_count = 0;
            node.visible_ancestor_proxy = None;
        }

        // Top-down traversal from focus_root (if hoisted) or from top-level branch roots.
        let start_roots: Vec<NodeId> = if let Some(root) = self.focus_root {
            vec![root]
        } else {
            self.branch_children.get(&None).cloned().unwrap_or_default()
        };

        let mut visited = FxHashSet::default();
        let mut stack: Vec<(NodeId, Option<NodeId>)> = Vec::new();
        for &r in start_roots.iter().rev() {
            stack.push((r, None));
        }

        self.walk_branch_visibility(&mut stack, &mut visited);
        self.outline_cycle_roots.clear();
        if self.focus_root.is_none() && visited.len() < self.nodes.len() {
            self.outline_cycle_roots = self.find_branch_cycle_roots(&visited);
            stack.extend(self.outline_cycle_roots.iter().rev().map(|&id| (id, None)));
            self.walk_branch_visibility(&mut stack, &mut visited);
        }

        // Sync spatial index & collect changed visibility nodes.
        for (&id, node) in &self.nodes {
            let now = (node.effectively_visible, node.visible_ancestor_proxy);
            if prev_vis.get(&id).copied() != Some(now) {
                changed_nodes.insert(id);
            }
            if node.effectively_visible {
                self.node_index.upsert(id, node.rect);
            } else {
                self.node_index.remove(id);
            }
        }
    }

    fn walk_branch_visibility(
        &mut self,
        stack: &mut Vec<(NodeId, Option<NodeId>)>,
        visited: &mut FxHashSet<NodeId>,
    ) {
        while let Some((id, collapsed_proxy)) = stack.pop() {
            if !visited.insert(id) {
                continue;
            }
            let collapsed = self.is_collapsed(id);
            let doc_hidden = self.nodes.get(&id).is_none_or(|n| n.doc_hidden);
            let in_scope = self.nodes.get(&id).is_some_and(|n| n.in_focus_scope);

            let next_proxy = if doc_hidden || !in_scope {
                collapsed_proxy
            } else if let Some(proxy) = collapsed_proxy {
                if let Some(node) = self.nodes.get_mut(&id) {
                    node.visible_ancestor_proxy = Some(proxy);
                }
                if let Some(proxy_node) = self.nodes.get_mut(&proxy) {
                    proxy_node.collapsed_descendant_count += 1;
                }
                Some(proxy)
            } else {
                if let Some(node) = self.nodes.get_mut(&id) {
                    node.effectively_visible = true;
                }
                collapsed.then_some(id)
            };

            if let Some(children) = self.branch_children.get(&Some(id)) {
                for &child in children.iter().rev() {
                    stack.push((child, next_proxy));
                }
            }
        }
    }

    fn find_branch_cycle_roots(&self, reached: &FxHashSet<NodeId>) -> Vec<NodeId> {
        let mut roots = Vec::new();
        let mut path = Vec::new();
        let mut positions = FxHashMap::default();
        for &start in self.nodes.keys().filter(|id| !reached.contains(*id)) {
            let mut cursor = Some(start);
            while let Some(id) = cursor.filter(|id| !reached.contains(id)) {
                match positions.entry(id) {
                    Entry::Occupied(entry) => {
                        let &(path_start, index) = entry.get();
                        if path_start == start {
                            roots.extend(path[index..].iter().min().copied());
                        }
                        break;
                    }
                    Entry::Vacant(entry) => {
                        entry.insert((start, path.len()));
                        path.push(id);
                    }
                }
                cursor = self.nodes.get(&id).and_then(|node| node.branch_parent);
            }
            path.clear();
        }
        roots.sort_unstable();
        roots
    }

    fn resolve_effective_edge_endpoints(
        &self,
        edge: &EdgeFacts<'_>,
    ) -> (Option<NodeId>, Option<NodeId>, bool) {
        if edge.hidden {
            return (None, None, true);
        }
        let Some(eff_src) = self.visible_endpoint_or_proxy(edge.source) else {
            return (None, None, true);
        };
        let Some(eff_dst) = self.visible_endpoint_or_proxy(edge.target) else {
            return (None, None, true);
        };
        let proxied = eff_src != edge.source || eff_dst != edge.target;
        // Hide edges whose endpoints both collapsed into the exact same ancestor node.
        if proxied && eff_src == eff_dst {
            return (None, None, true);
        }
        (Some(eff_src), Some(eff_dst), false)
    }

    fn edge_fingerprint<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        edge: &EdgeFacts<'_>,
    ) -> EdgeRouteFingerprint {
        let (effective_source, effective_target, hidden) =
            self.resolve_effective_edge_endpoints(edge);
        let port_side = |anchor: EdgeAnchor| {
            anchor
                .port_id()
                .and_then(|id| source.port(id))
                .map(|port| port.resolved_side())
        };
        EdgeRouteFingerprint {
            source: edge.source,
            target: edge.target,
            effective_source,
            effective_target,
            source_anchor: edge.source_anchor,
            target_anchor: edge.target_anchor,
            route: edge.route,
            waypoints: edge.waypoints.to_vec(),
            interaction_width: edge.interaction_width,
            hidden,
            src_port_side: port_side(edge.source_anchor),
            dst_port_side: port_side(edge.target_anchor),
        }
    }

    fn update_edge_projection(
        &mut self,
        edge: &EdgeFacts<'_>,
        endpoints: Option<(NodeId, NodeId)>,
        changed: &mut FxHashSet<ParallelPair>,
    ) {
        let pair = endpoints.map(|(src, dst)| {
            let source = ParallelAnchor::effective(src, edge.source, edge.source_anchor);
            let target = ParallelAnchor::effective(dst, edge.target, edge.target_anchor);
            (source.min(target), source.max(target))
        });
        let next_nodes = projection_nodes(
            endpoints,
            [edge.source, edge.target],
            edge.route.center().is_some() || !edge.waypoints.is_empty(),
        );
        self.update_edge_pair(edge.id, pair, changed);
        self.update_route_nodes(edge.id, next_nodes);
    }

    fn update_route_nodes(&mut self, edge: EdgeId, next_nodes: [Option<NodeId>; 4]) {
        let previous = self.edge_fingerprints.get(&edge).map_or([None; 4], |fp| {
            projection_nodes(
                fp.effective_source.zip(fp.effective_target),
                [fp.source, fp.target],
                fp.route.center().is_some() || !fp.waypoints.is_empty(),
            )
        });
        if previous == next_nodes {
            return;
        }
        for node in previous.into_iter().flatten() {
            if !next_nodes.contains(&Some(node))
                && let Some(edges) = self.node_route_edges.get_mut(&node)
            {
                edges.remove(&edge);
                if edges.is_empty() {
                    self.node_route_edges.remove(&node);
                }
            }
        }
        for node in next_nodes.into_iter().flatten() {
            if !previous.contains(&Some(node)) {
                self.node_route_edges.entry(node).or_default().insert(edge);
            }
        }
    }

    fn update_edge_pair(
        &mut self,
        id: EdgeId,
        next: Option<ParallelPair>,
        changed: &mut FxHashSet<ParallelPair>,
    ) {
        let previous = self.edge_pair_of.get(&id).copied();
        if previous == next {
            return;
        }
        if let Some(pair) = previous {
            self.remove_edge_from_pair(id, pair);
            changed.insert(pair);
        }
        if let Some(pair) = next {
            self.insert_edge_into_pair(id, pair);
            changed.insert(pair);
        }
    }

    fn remove_synced_edge(&mut self, id: EdgeId, changed: &mut FxHashSet<ParallelPair>) {
        self.update_edge_pair(id, None, changed);
        self.update_route_nodes(id, [None; 4]);
        self.routes.remove(&id);
        self.edge_fingerprints.remove(&id);
        self.edge_index.remove(id);
        self.dirty_edges.remove(&id);
        self.scene_rev = self.scene_rev.wrapping_add(1);
        self.selection.edges.remove(&id);
    }

    fn invalidate_parallel_routes(&mut self, changed: FxHashSet<ParallelPair>) {
        for pair in changed {
            self.dirty_edges
                .extend(self.edge_pairs.get(&pair).into_iter().flatten().copied());
        }
    }

    fn prune_edge_selection(&mut self) {
        self.selection
            .edges
            .retain(|id| self.edge_fingerprints.get(id).is_some_and(|fp| !fp.hidden));
    }

    fn insert_edge_into_pair(&mut self, edge: EdgeId, pair: ParallelPair) {
        self.edge_pair_of.insert(edge, pair);
        let group = self.edge_pairs.entry(pair).or_default();
        if let Err(idx) = group.binary_search(&edge) {
            group.insert(idx, edge);
        }
    }

    fn remove_edge_from_pair(&mut self, edge: EdgeId, pair: ParallelPair) {
        self.edge_pair_of.remove(&edge);
        let remove_entry = self.edge_pairs.get_mut(&pair).is_some_and(|group| {
            if let Ok(idx) = group.binary_search(&edge) {
                group.remove(idx);
            }
            group.is_empty()
        });
        if remove_entry {
            self.edge_pairs.remove(&pair);
        }
    }

    fn parallel_offset_for_edge(&self, edge: EdgeId, source: ParallelAnchor) -> f32 {
        let Some(pair) = self.edge_pair_of.get(&edge) else {
            return 0.0;
        };
        let Some(group) = self.edge_pairs.get(pair) else {
            return 0.0;
        };
        if group.len() <= 1 {
            return 0.0;
        }
        let Ok(index) = group.binary_search(&edge) else {
            return 0.0;
        };
        let centered = index as f32 - (group.len() - 1) as f32 * 0.5;
        let sign = if source == pair.0 { 1.0 } else { -1.0 };
        centered * DEFAULT_PARALLEL_EDGE_SPACING * sign
    }

    // -----------------------------------------------------------------------
    // Geometry Measurement Flush (Canonical vs PresentationOnly)
    // -----------------------------------------------------------------------

    /// Records measured node bounds and optional node-local port rects from a UI framework layout
    /// pass.
    ///
    /// - Pass [`MeasurementKind::Canonical`] for resting `Full`-LOD cards. Canonical measurements
    ///   update `canonical_size` and resolve per-axis `NodeSizing` (`Auto | Fixed | Range`).
    /// - Pass [`MeasurementKind::PresentationOnly`] for `Compact`/`Overview` LOD cards or active
    ///   resize previews so transient presentation sizes never corrupt canonical node bounds.
    ///
    /// Returns `true` if any cached geometry changed beyond epsilon.
    pub fn set_node_geometry<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        node: NodeId,
        bounds: CanvasRect,
        ports: Option<&[MeasuredPort]>,
        kind: MeasurementKind,
    ) -> bool {
        if kind == MeasurementKind::PresentationOnly || !bounds.is_positive_finite() {
            return false;
        }
        let Some(facts) = source.node(node) else {
            return false;
        };

        let resolved_size = facts
            .sizing
            .resolve(Some(bounds.size), self.default_node_size);
        let canonical_rect = node_rect_from_facts(&facts, resolved_size);

        let mut changed = false;
        let (prev_rect, eff_visible) = if let Some(internal) = self.nodes.get_mut(&node) {
            let prev = internal.rect;
            internal.canonical_size = Some(bounds.size);
            internal.sizing = facts.sizing;
            internal.origin = normalized_origin(facts.origin);
            let rect_changed = !rects_close(prev, canonical_rect, MEASURE_GEOMETRY_EPSILON);
            if rect_changed {
                internal.rect = canonical_rect;
                changed = true;
            }
            (Some(prev), internal.effectively_visible)
        } else {
            let eff_vis = !facts.hidden;
            self.nodes.insert(
                node,
                InternalNode {
                    rect: canonical_rect,
                    canonical_size: Some(bounds.size),
                    sizing: facts.sizing,
                    origin: normalized_origin(facts.origin),
                    z_index: facts.z_index,
                    draw_rank: u64::MAX,
                    branch_parent: facts.branch_parent,
                    sibling_order: facts.sibling_order,
                    branch_side: facts.branch_side,
                    doc_collapsed: facts.collapsed,
                    container: facts.container,
                    is_container: facts.is_container,
                    doc_hidden: facts.hidden,
                    in_focus_scope: true,
                    effectively_visible: eff_vis,
                    collapsed_descendant_count: 0,
                    visible_ancestor_proxy: None,
                },
            );
            changed = true;
            (None, eff_vis)
        };

        if changed {
            self.cached_content_bounds = None;
            if eff_visible {
                self.node_index.upsert(node, canonical_rect);
            } else {
                self.node_index.remove(node);
            }
        } else if eff_visible && !self.node_index.contains(node) {
            self.node_index.upsert(node, canonical_rect);
        }

        if let Some(measured_ports) = ports {
            let mut next_port_ids = Vec::with_capacity(measured_ports.len());
            let mut next_set = FxHashSet::default();
            for measured in measured_ports {
                let Some(port) = source.port(measured.id).filter(|port| port.node == node) else {
                    continue;
                };
                let handle = HandleBounds {
                    rect: measured.rect_in_node,
                    position: measured.side,
                };
                let Some(anchor) =
                    handle_anchor_position(canonical_rect, Some(handle), measured.side)
                else {
                    continue;
                };
                let abs_bounds = CanvasRect::new(
                    CanvasPoint::new(
                        canonical_rect.origin.x + measured.rect_in_node.origin.x,
                        canonical_rect.origin.y + measured.rect_in_node.origin.y,
                    ),
                    measured.rect_in_node.size,
                );
                let next = PortGeometry {
                    id: measured.id,
                    node,
                    rect_in_node: measured.rect_in_node,
                    bounds: abs_bounds,
                    anchor,
                };
                let graph_side_at_measurement = (port.side, port.resolved_side());
                if let Some(prev) = self.port_geometry.get_mut(&measured.id)
                    && prev.geometry.node == node
                    && prev.geometry.anchor.position == next.anchor.position
                    && rects_close(prev.geometry.bounds, next.bounds, MEASURE_GEOMETRY_EPSILON)
                    && rects_close(
                        prev.geometry.rect_in_node,
                        next.rect_in_node,
                        MEASURE_GEOMETRY_EPSILON,
                    )
                {
                    prev.graph_side_at_measurement = graph_side_at_measurement;
                } else {
                    let previous = self.port_geometry.insert(
                        measured.id,
                        CachedPortGeometry {
                            geometry: next,
                            graph_side_at_measurement,
                        },
                    );
                    if let Some(prev) = previous
                        && prev.geometry.node != node
                        && let Some(ports) = self.node_ports.get_mut(&prev.geometry.node)
                    {
                        ports.retain(|&id| id != measured.id);
                    }
                    changed = true;
                }
                next_port_ids.push(measured.id);
                next_set.insert(measured.id);
            }
            if let Some(prev_ids) = self.node_ports.insert(node, next_port_ids) {
                for old_pid in prev_ids {
                    if !next_set.contains(&old_pid) {
                        self.port_geometry.remove(&old_pid);
                        changed = true;
                    }
                }
            }
        } else if changed {
            if prev_rect.is_some_and(|prev| {
                !sizes_close(prev.size, canonical_rect.size, MEASURE_GEOMETRY_EPSILON)
            }) {
                self.invalidate_node_ports(node);
            } else {
                self.reproject_node_ports(node, canonical_rect);
            }
        }

        if changed {
            if self.last_sync.is_none() {
                source.for_each_node_edge(node, &mut |edge| {
                    self.dirty_edges.insert(edge);
                });
            } else {
                self.dirty_edges.extend(
                    self.node_route_edges
                        .get(&node)
                        .into_iter()
                        .flatten()
                        .copied(),
                );
            }
        }
        changed
    }

    /// O(1) lookup for a single node's canonical measured canvas size.
    #[must_use]
    pub fn node_size(&self, node: NodeId) -> Option<CanvasSize> {
        self.nodes.get(&node).and_then(|n| n.canonical_size)
    }

    /// Returns a deterministic map of canonical measured canvas sizes suitable for passing to
    /// `jellyflow-layout`.
    #[must_use]
    pub fn measured_node_sizes(&self) -> BTreeMap<NodeId, CanvasSize> {
        let mut out = BTreeMap::new();
        for (&id, node) in &self.nodes {
            if let Some(size) = node.canonical_size {
                out.insert(id, size);
            }
        }
        out
    }

    /// Returns the best-known canvas rectangle for `node` (resolved authored sizing + canonical
    /// measurement or fallback).
    #[must_use]
    pub fn node_rect<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        node: NodeId,
    ) -> Option<CanvasRect> {
        if let Some(internal) = self.nodes.get(&node) {
            return Some(internal.rect);
        }
        let facts = source.node(node)?;
        let size = facts.sizing.resolve(None, self.default_node_size);
        Some(node_rect_from_facts(&facts, size))
    }

    /// Returns the best-known canvas anchor for `port` (measured handle or node fallback side).
    #[must_use]
    pub fn port_anchor<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        port_id: PortId,
    ) -> Option<EdgeEndpointPosition> {
        if let Some(cached) = self.port_geometry.get(&port_id) {
            return Some(cached.geometry.anchor);
        }
        let port = source.port(port_id)?;
        let node_rect = self.node_rect(source, port.node)?;
        handle_anchor_position(node_rect, None, port.resolved_side())
    }

    /// Returns cached port geometry when measured by the adapter.
    #[must_use]
    pub fn port_geometry(&self, port_id: PortId) -> Option<PortGeometry> {
        self.port_geometry
            .get(&port_id)
            .map(|cached| cached.geometry)
    }

    /// Includes measured port rectangles in hit testing, expanding them to at least `size`
    /// canvas units on each axis. Pass `None` for anchor-distance-only hit testing.
    pub fn set_min_measured_port_hit_size(&mut self, size: Option<f32>) {
        self.min_measured_port_hit_size = size.filter(|size| size.is_finite() && *size >= 0.0);
    }

    /// Expands tiny node hit boxes (such as Shader Graph reroute knots) to at least `size`
    /// canvas units on each axis during node picking. Pass `None` to use exact node bounds.
    pub fn set_min_node_hit_size(&mut self, size: Option<f32>) {
        self.min_node_hit_size = size.filter(|size| size.is_finite() && *size >= 0.0);
    }

    #[must_use]
    pub fn min_node_hit_size(&self) -> Option<f32> {
        self.min_node_hit_size
    }

    pub(crate) fn measured_port_hit_contains(&self, port: PortId, point: CanvasPoint) -> bool {
        self.min_measured_port_hit_size
            .is_some_and(|size| self.port_rect_contains(port, point, size))
    }

    fn port_rect_contains(&self, port: PortId, point: CanvasPoint, min_size: f32) -> bool {
        let Some(port) = self.port_geometry(port) else {
            return false;
        };
        let bounds = port.bounds;
        let width = bounds.size.width.max(min_size);
        let height = bounds.size.height.max(min_size);
        CanvasRect::new(
            CanvasPoint::new(
                bounds.origin.x - (width - bounds.size.width) * 0.5,
                bounds.origin.y - (height - bounds.size.height) * 0.5,
            ),
            CanvasSize::new(width, height),
        )
        .contains_point(point)
    }

    /// Brings `node` to the top of `draw_order`. Returns `true` if the order changed.
    pub fn bring_to_front(&mut self, node: NodeId) -> bool {
        if let Some(pos) = self.draw_order.iter().position(|&id| id == node)
            && pos + 1 < self.draw_order.len()
        {
            let id = self.draw_order.remove(pos);
            self.draw_order.push(id);
            let rank = self.next_draw_rank;
            self.next_draw_rank = self.next_draw_rank.saturating_add(1);
            if let Some(internal) = self.nodes.get_mut(&id) {
                internal.draw_rank = rank;
            }
            return true;
        }
        false
    }

    fn rebuild_draw_ranks(&mut self) {
        for (idx, &id) in self.draw_order.iter().enumerate() {
            if let Some(internal) = self.nodes.get_mut(&id) {
                internal.draw_rank = idx as u64;
            }
        }
        self.next_draw_rank = self.draw_order.len() as u64;
    }

    fn sync_draw_order(&mut self) {
        let mut seen = FxHashSet::default();
        self.draw_order
            .retain(|id| self.nodes.contains_key(id) && seen.insert(*id));
        let mut added: Vec<_> = self
            .nodes
            .keys()
            .filter(|id| !seen.contains(*id))
            .copied()
            .collect();
        added.sort_unstable();
        self.draw_order.extend(added);
        self.rebuild_draw_ranks();
    }

    // -----------------------------------------------------------------------
    // Visibility, Spatial Queries & Hit Testing
    // -----------------------------------------------------------------------

    /// Returns effectively visible node IDs intersecting `viewport` (expanded by `overscan_px`),
    /// sorted in `draw_order` (back to front) in `O(k log k)` over spatially visible candidates.
    #[must_use]
    pub fn visible_nodes<S: GraphSource + ?Sized>(
        &self,
        _source: &S,
        viewport: ViewRect,
        overscan_px: f32,
    ) -> Vec<NodeId> {
        let Some(canvas_rect) = viewport.to_canvas_rect(self.viewport) else {
            return Vec::new();
        };
        let query_rect = canvas_rect
            .expand((overscan_px.max(0.0)) / self.viewport.zoom)
            .unwrap_or(canvas_rect);
        let candidates = self.node_index.query_rect(query_rect);
        let mut out: Vec<NodeId> = candidates
            .into_iter()
            .filter(|&node_id| {
                self.nodes
                    .get(&node_id)
                    .is_some_and(|n| n.effectively_visible && n.rect.intersects(query_rect))
            })
            .collect();
        self.sort_nodes_for_paint(&mut out);
        out
    }

    pub(crate) fn sort_nodes_for_paint(&self, nodes: &mut [NodeId]) {
        nodes.sort_by_key(|id| {
            let internal = self.nodes.get(id);
            (
                internal.map_or(0, |n| n.z_index),
                internal.map_or(u64::MAX, |n| n.draw_rank),
                *id,
            )
        });
    }

    /// Returns all effectively visible nodes owned by `container` (via `Node::container`) plus
    /// spatial higher-`z_index` nodes whose center lies inside `container`'s rectangle.
    #[must_use]
    pub fn nodes_contained_in<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        container: NodeId,
    ) -> Vec<NodeId> {
        let Some(container_facts) = source.node(container) else {
            return Vec::new();
        };
        let Some(container_rect) = self.node_rect(source, container) else {
            return Vec::new();
        };
        let mut seen = FxHashSet::default();
        let mut out = Vec::new();

        // Explicit container children first.
        if let Some(explicit) = self.container_children.get(&container) {
            for &child in explicit {
                if child != container
                    && self.is_node_effectively_visible(child)
                    && seen.insert(child)
                {
                    out.push(child);
                }
            }
        }

        // Spatial members (higher z_index whose center lies inside container rect).
        let candidates = self.node_index.query_rect(container_rect);
        for id in candidates {
            if id == container || !seen.insert(id) {
                continue;
            }
            let Some(internal) = self.nodes.get(&id) else {
                continue;
            };
            if !internal.effectively_visible || internal.z_index <= container_facts.z_index {
                continue;
            }
            if internal
                .rect
                .center()
                .is_some_and(|center| container_rect.contains_point(center))
            {
                out.push(id);
            }
        }
        self.sort_nodes_for_paint(&mut out);
        out
    }

    /// Returns all visible edge IDs intersecting `viewport`, plus any edges incident to
    /// `extra_active_nodes` (so moving/resizing/animating wires never pop out mid-frame).
    pub fn visible_edge_ids<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        viewport: ViewRect,
        extra_active_nodes: Option<&FxHashSet<NodeId>>,
    ) -> Vec<EdgeId> {
        self.refresh_dirty_routes(source);
        let Some(canvas_rect) = viewport.to_canvas_rect(self.viewport) else {
            return Vec::new();
        };
        let query_rect = canvas_rect
            .expand(32.0 / self.viewport.zoom)
            .unwrap_or(canvas_rect);
        let mut ids: Vec<EdgeId> = self
            .edge_index
            .query_rect(query_rect)
            .into_iter()
            .filter(|eid| {
                self.routes
                    .get(eid)
                    .is_some_and(|r| r.bounds.intersects(query_rect))
            })
            .collect();
        if let Some(active_nodes) = extra_active_nodes
            && !active_nodes.is_empty()
        {
            let mut seen: FxHashSet<EdgeId> = ids.iter().copied().collect();
            // Include active effective endpoints even when the resting route is culled or
            // cannot be built. Phase B resolves the live path from the new geometry.
            for &nid in active_nodes {
                ids.extend(
                    self.node_route_edges
                        .get(&nid)
                        .into_iter()
                        .flatten()
                        .copied()
                        .filter(|&id| seen.insert(id)),
                );
            }
        }
        ids.sort();
        ids
    }

    /// Borrows a cached route for `edge`.
    #[must_use]
    pub fn edge_route(&self, edge: EdgeId) -> Option<&CachedEdgeRoute> {
        self.routes.get(&edge)
    }

    /// Flushes any pending dirty edge routes immediately.
    pub fn refresh_routes<S: GraphSource + ?Sized>(&mut self, source: &S) {
        self.refresh_dirty_routes(source);
    }

    /// Recomputes any dirty edge routes and returns references to all visible edges in `viewport`.
    pub fn visible_edges<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        viewport: ViewRect,
    ) -> Vec<&CachedEdgeRoute> {
        let ids = self.visible_edge_ids(source, viewport, None);
        ids.into_iter()
            .filter_map(|id| self.routes.get(&id))
            .collect()
    }

    /// Returns the topmost effectively visible node containing `view_point`.
    #[must_use]
    pub fn pick_node<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        view_point: ViewPoint,
    ) -> Option<NodeId> {
        self.pick_node_filtered(source, view_point, |_| true)
    }

    /// Returns the topmost effectively visible foreground node (`z_index >= 0`) containing `view_point`.
    #[must_use]
    pub fn pick_foreground_node<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        view_point: ViewPoint,
    ) -> Option<NodeId> {
        self.pick_node_filtered(source, view_point, |n| n.z_index >= 0)
    }

    /// Returns the topmost effectively visible backdrop node (`z_index < 0`) containing `view_point`.
    #[must_use]
    pub fn pick_backdrop_node<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        view_point: ViewPoint,
    ) -> Option<NodeId> {
        self.pick_node_filtered(source, view_point, |n| n.z_index < 0)
    }

    /// Returns `true` when `edge` is currently routed via a collapsed-ancestor proxy endpoint.
    #[must_use]
    pub fn is_edge_proxied(&self, edge: EdgeId) -> bool {
        self.routes.get(&edge).is_some_and(|r| r.proxied)
    }

    pub(crate) const fn scene_rev(&self) -> u64 {
        self.scene_rev
    }

    fn pick_node_filtered<S: GraphSource + ?Sized>(
        &self,
        _source: &S,
        view_point: ViewPoint,
        mut pred: impl FnMut(&InternalNode) -> bool,
    ) -> Option<NodeId> {
        let canvas_pt = view_point.to_canvas_point(self.viewport)?;
        let zoom = self.viewport.zoom.max(1e-4);
        let min_size = self
            .min_node_hit_size
            .map_or(0.0, |screen_px| screen_px / zoom);
        let pad = min_size * 0.5;
        let query = CanvasRect::new(
            CanvasPoint::new(canvas_pt.x - pad, canvas_pt.y - pad),
            CanvasSize::new(pad * 2.0, pad * 2.0),
        );
        let candidates = self.node_index.query_rect(query);
        candidates
            .into_iter()
            .filter(|&node_id| {
                self.nodes.get(&node_id).is_some_and(|n| {
                    n.effectively_visible
                        && pred(n)
                        && node_hit_contains(n.rect, canvas_pt, min_size)
                })
            })
            .max_by_key(|id| {
                let n = &self.nodes[id];
                (n.z_index, n.draw_rank, *id)
            })
    }

    /// Picks in paint-layer order, using both port anchor distance and measured hit rectangles.
    #[must_use]
    pub fn pick_layer<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        point: ViewPoint,
        port_radius_px: f32,
        edge_radius_px: f32,
    ) -> CanvasHitTarget {
        self.pick_layer_with_port_filter(source, point, port_radius_px, edge_radius_px, |_| true)
    }

    /// Picks in paint-layer order, considering only ports accepted by `filter`.
    #[must_use]
    pub fn pick_layer_with_port_filter<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        point: ViewPoint,
        port_radius_px: f32,
        edge_radius_px: f32,
        filter: impl FnMut(&PortFacts<'_>) -> bool,
    ) -> CanvasHitTarget {
        if let Some(&(port, _)) = self
            .ports_near(source, point, port_radius_px, filter)
            .first()
        {
            CanvasHitTarget::Port(port)
        } else if let Some(node) = self.pick_foreground_node(source, point) {
            CanvasHitTarget::ForegroundNode(node)
        } else if let Some(edge) = self.pick_edge_at(source, point, edge_radius_px) {
            CanvasHitTarget::Edge(edge)
        } else if let Some(node) = self.pick_backdrop_node(source, point) {
            CanvasHitTarget::BackdropNode(node)
        } else {
            CanvasHitTarget::Background
        }
    }

    /// Collects visible ports within `radius_px` screen pixels of `view_point` or whose enabled
    /// measured hit area contains it, paired with their anchor distance and sorted nearest-first.
    #[must_use]
    pub fn ports_near<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        view_point: ViewPoint,
        radius_px: f32,
        mut filter: impl FnMut(&PortFacts<'_>) -> bool,
    ) -> Vec<(PortId, f32)> {
        if !view_point.is_finite() || !radius_px.is_finite() || radius_px < 0.0 {
            return Vec::new();
        }
        let Some(canvas_pt) = view_point.to_canvas_point(self.viewport) else {
            return Vec::new();
        };
        let hit_radius = self.min_measured_port_hit_size.unwrap_or_default() * 0.5;
        let radius_canvas =
            (radius_px / self.viewport.zoom).max(hit_radius) + PORT_OVERHANG_MARGIN_CANVAS;
        let query = CanvasRect::new(
            CanvasPoint::new(canvas_pt.x - radius_canvas, canvas_pt.y - radius_canvas),
            CanvasSize::new(radius_canvas * 2.0, radius_canvas * 2.0),
        );
        let candidate_nodes = self.node_index.query_rect(query);

        let mut hits = Vec::new();
        for node_id in candidate_nodes {
            if !self.is_node_effectively_visible(node_id) {
                continue;
            }
            source.for_each_node_port(node_id, &mut |port| {
                if !filter(&port) {
                    return;
                }
                let Some(anchor) = self.port_anchor(source, port.id) else {
                    return;
                };
                let Some(screen) = self.viewport.screen_point_for_canvas(anchor.point) else {
                    return;
                };
                let dist = screen.distance_to(view_point);
                if dist <= radius_px || self.measured_port_hit_contains(port.id, canvas_pt) {
                    hits.push((port.id, dist));
                }
            });
        }
        hits.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
        hits
    }

    /// Returns the closest port admitted by [`Self::ports_near`].
    #[must_use]
    pub fn pick_port<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        view_point: ViewPoint,
        radius_px: f32,
        filter: impl FnMut(&PortFacts<'_>) -> bool,
    ) -> Option<PortId> {
        self.ports_near(source, view_point, radius_px, filter)
            .first()
            .map(|&(id, _)| id)
    }

    /// Returns the closest visible edge within `radius_px` screen pixels of `view_point`.
    pub fn pick_edge<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view_point: ViewPoint,
        radius_px: f32,
    ) -> Option<EdgeId> {
        if !view_point.is_finite() || !radius_px.is_finite() || radius_px <= 0.0 {
            return None;
        }
        self.refresh_dirty_routes(source);
        self.pick_edge_at(source, view_point, radius_px)
    }

    fn pick_edge_at<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        view_point: ViewPoint,
        radius_px: f32,
    ) -> Option<EdgeId> {
        if !radius_px.is_finite() || radius_px <= 0.0 {
            return None;
        }
        let canvas_pt = view_point.to_canvas_point(self.viewport)?;
        let pad_canvas = radius_px.max(self.max_edge_interaction_width * 0.5) / self.viewport.zoom;
        let query = CanvasRect::new(
            CanvasPoint::new(canvas_pt.x - pad_canvas, canvas_pt.y - pad_canvas),
            CanvasSize::new(pad_canvas * 2.0, pad_canvas * 2.0),
        );
        let mut candidates = self.edge_index.query_rect(query);
        if !self.dirty_edges.is_empty() {
            let mut seen: FxHashSet<EdgeId> = candidates.iter().copied().collect();
            for &eid in &self.dirty_edges {
                if seen.insert(eid) {
                    candidates.push(eid);
                }
            }
        }

        let mut best: Option<(EdgeId, f32)> = None;
        for edge_id in candidates {
            let dynamic;
            let route = if self.dirty_edges.contains(&edge_id) {
                dynamic = source
                    .edge(edge_id)
                    .and_then(|edge| self.resolve_edge_with_route(source, &edge, edge.route));
                dynamic.as_ref().filter(|r| r.bounds.intersects(query))
            } else {
                self.routes.get(&edge_id)
            };
            let Some(route) = route else {
                continue;
            };
            let hit_radius_canvas =
                (route.interaction_width.max(radius_px * 2.0) * 0.5) / self.viewport.zoom;
            if !hit_radius_canvas.is_finite() || hit_radius_canvas <= 0.0 {
                continue;
            }
            // Zero-allocation hit test directly against pre-flattened segments!
            if let Ok(Some(dist)) = flattened_edge_distance(&route.flattened, canvas_pt)
                && dist <= hit_radius_canvas
                && best.is_none_or(|(best_id, best_dist)| {
                    dist < best_dist || (dist == best_dist && edge_id < best_id)
                })
            {
                best = Some((edge_id, dist));
            }
        }
        best.map(|(id, _)| id)
    }

    /// Returns the closest visible edge within `radius_px` screen pixels of `canvas_pt`, ignoring
    /// any edge whose source or target belongs to `excluded_nodes` (used for Drop-on-Edge Splice).
    #[must_use]
    pub(crate) fn pick_edge_excluding<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        canvas_pt: CanvasPoint,
        radius_px: f32,
        excluded_nodes: &FxHashSet<NodeId>,
    ) -> Option<EdgeId> {
        if !canvas_pt.is_finite() || !radius_px.is_finite() || radius_px <= 0.0 {
            return None;
        }
        let zoom = self.viewport.zoom;
        if !zoom.is_finite() || zoom <= 0.0 {
            return None;
        }
        let pad_canvas = radius_px.max(self.max_edge_interaction_width * 0.5) / zoom;
        let query = CanvasRect::new(
            CanvasPoint::new(canvas_pt.x - pad_canvas, canvas_pt.y - pad_canvas),
            CanvasSize::new(pad_canvas * 2.0, pad_canvas * 2.0),
        );
        let mut candidates = self.edge_index.query_rect(query);
        if !self.dirty_edges.is_empty() {
            let mut seen: FxHashSet<EdgeId> = candidates.iter().copied().collect();
            for &eid in &self.dirty_edges {
                if seen.insert(eid) {
                    candidates.push(eid);
                }
            }
        }

        let mut best: Option<(EdgeId, f32)> = None;
        for edge_id in candidates {
            let Some(edge) = source.edge(edge_id) else {
                continue;
            };
            if edge.hidden
                || excluded_nodes.contains(&edge.source)
                || excluded_nodes.contains(&edge.target)
            {
                continue;
            }
            let dynamic;
            let route = if self.dirty_edges.contains(&edge_id) {
                dynamic = self.resolve_edge_with_route(source, &edge, edge.route);
                dynamic.as_ref().filter(|r| r.bounds.intersects(query))
            } else {
                self.routes.get(&edge_id)
            };
            let Some(route) = route else {
                continue;
            };
            if route.proxied {
                continue;
            }
            let hit_radius_canvas = (route.interaction_width.max(radius_px * 2.0) * 0.5) / zoom;
            if !hit_radius_canvas.is_finite() || hit_radius_canvas <= 0.0 {
                continue;
            }
            if let Ok(Some(dist)) = flattened_edge_distance(&route.flattened, canvas_pt)
                && dist <= hit_radius_canvas
                && best.is_none_or(|(best_id, best_dist)| {
                    dist < best_dist || (dist == best_dist && edge_id < best_id)
                })
            {
                best = Some((edge_id, dist));
            }
        }
        best.map(|(id, _)| id)
    }

    /// Returns all visible non-proxied edges whose flattened curve intersects the canvas segment
    /// `a -> b` (used by the Knife / Edge-Cut gesture).
    pub fn edges_crossing_segment<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        a: CanvasPoint,
        b: CanvasPoint,
    ) -> Vec<EdgeId> {
        if !a.is_finite() || !b.is_finite() {
            return Vec::new();
        }
        self.refresh_dirty_routes(source);
        let min_x = a.x.min(b.x);
        let min_y = a.y.min(b.y);
        let max_x = a.x.max(b.x);
        let max_y = a.y.max(b.y);
        let query = CanvasRect::new(
            CanvasPoint::new(min_x - 2.0, min_y - 2.0),
            CanvasSize::new((max_x - min_x) + 4.0, (max_y - min_y) + 4.0),
        );
        let candidates = self.edge_index.query_rect(query);
        let mut crossed = Vec::new();
        for edge_id in candidates {
            let Some(route) = self.routes.get(&edge_id) else {
                continue;
            };
            if route.proxied || !route.bounds.intersects(query) {
                continue;
            }
            if route
                .flattened
                .segments
                .iter()
                .any(|seg| segments_intersect(a, b, seg.from, seg.to))
            {
                crossed.push(edge_id);
            }
        }
        crossed.sort();
        crossed.dedup();
        crossed
    }

    /// Returns all effectively visible nodes whose bounding box intersects `rect`.
    #[must_use]
    pub fn nodes_in_rect<S: GraphSource + ?Sized>(
        &self,
        _source: &S,
        rect: CanvasRect,
    ) -> Vec<NodeId> {
        let candidates = self.node_index.query_rect(rect);
        let mut out: Vec<NodeId> = candidates
            .into_iter()
            .filter(|&id| {
                self.nodes
                    .get(&id)
                    .is_some_and(|n| n.effectively_visible && n.rect.intersects(rect))
            })
            .collect();
        out.sort();
        out
    }

    /// Returns all effectively visible edges whose route bounds intersect `rect` (or whose curve
    /// touches it), reusing cached flattened polylines.
    pub fn edges_in_rect<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        rect: CanvasRect,
    ) -> Vec<EdgeId> {
        self.refresh_dirty_routes(source);
        let candidates = self.edge_index.query_rect(rect);
        let mut out: Vec<EdgeId> = candidates
            .into_iter()
            .filter(|&id| {
                self.routes.get(&id).is_some_and(|route| {
                    route.bounds.intersects(rect)
                        && (rect.contains_point(route.endpoints.source.point)
                            || rect.contains_point(route.endpoints.target.point)
                            || flattened_touches_rect(&route.flattened, rect))
                })
            })
            .collect();
        out.sort();
        out
    }

    // -----------------------------------------------------------------------
    // Outline Projection, Traversal Queries & Topological Navigation
    // -----------------------------------------------------------------------

    /// Builds a flat deterministic outline projection from the visible mindmap branch tree under
    /// `focus_root` (or all top-level roots when unhoisted). Rootless external branch cycles use
    /// their smallest cycle member as a synthetic root.
    #[must_use]
    pub fn build_outline_projection(&self) -> Vec<OutlineRow> {
        let mut rows = Vec::new();
        let roots = self
            .focus_root
            .as_ref()
            .map_or_else(|| self.branch_children(None), std::slice::from_ref);
        let mut stack: Vec<_> = roots
            .iter()
            .chain(&self.outline_cycle_roots)
            .copied()
            .enumerate()
            .map(|(index, node)| (node, 0, None, index))
            .collect();
        stack.reverse();
        let mut visited = FxHashSet::default();
        while let Some((node, depth, parent, sibling_index)) = stack.pop() {
            if !visited.insert(node) {
                continue;
            }
            let Some(internal) = self.nodes.get(&node).filter(|node| node.in_focus_scope) else {
                continue;
            };
            let children = self.branch_children(Some(node));
            let (child_depth, child_parent) = if internal.effectively_visible {
                let collapsed = self.is_collapsed(node);
                rows.push(OutlineRow {
                    node,
                    depth,
                    parent,
                    sibling_index,
                    has_children: children.iter().any(|child| !visited.contains(child)),
                    collapsed,
                    collapsed_descendant_count: internal.collapsed_descendant_count,
                    selected: self.selection.nodes.contains(&node),
                    is_focus_root: self.focus_root == Some(node),
                });
                if collapsed {
                    continue;
                }
                (depth + 1, Some(node))
            } else {
                (depth, parent)
            };
            stack.extend(
                children
                    .iter()
                    .copied()
                    .enumerate()
                    .rev()
                    .map(|(index, child)| (child, child_depth, child_parent, index)),
            );
        }
        rows
    }

    /// Returns ordered branch children of `parent` (`None` for branch roots).
    #[must_use]
    pub fn branch_children(&self, parent: Option<NodeId>) -> &[NodeId] {
        self.branch_children
            .get(&parent)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    pub(crate) fn branch_child_index(
        &self,
        parent: Option<NodeId>,
        child: NodeId,
    ) -> Option<usize> {
        let key = |id: &NodeId| self.nodes.get(id).map(|node| (node.sibling_order, *id));
        let child_key = key(&child)?;
        self.branch_children(parent)
            .binary_search_by_key(&Some(child_key), key)
            .ok()
    }

    /// Returns direct container children explicitly assigned to `container`.
    #[must_use]
    pub fn container_children(&self, container: NodeId) -> &[NodeId] {
        self.container_children
            .get(&container)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// Returns the branch ancestor chain starting from `node`'s immediate `branch_parent` up to
    /// the top branch root.
    #[must_use]
    pub fn ancestors(&self, node: NodeId) -> Vec<NodeId> {
        let mut out = Vec::new();
        let mut seen = FxHashSet::default();
        seen.insert(node);
        let mut cursor = self.nodes.get(&node).and_then(|n| n.branch_parent);
        while let Some(parent) = cursor {
            if !seen.insert(parent) || !self.nodes.contains_key(&parent) {
                break;
            }
            out.push(parent);
            cursor = self.nodes.get(&parent).and_then(|n| n.branch_parent);
        }
        out
    }

    /// Returns all branch descendants of `root` in deterministic depth-first order (excluding `root`).
    #[must_use]
    pub fn descendants(&self, root: NodeId) -> Vec<NodeId> {
        let mut out = Vec::new();
        let mut seen = FxHashSet::default();
        seen.insert(root);
        let mut stack: Vec<NodeId> = self
            .branch_children(Some(root))
            .iter()
            .rev()
            .copied()
            .collect();
        while let Some(cur) = stack.pop() {
            if !seen.insert(cur) {
                continue;
            }
            out.push(cur);
            for &child in self.branch_children(Some(cur)).iter().rev() {
                stack.push(child);
            }
        }
        out
    }

    /// Computes union canvas bounds of `root` and all its effectively visible branch descendants.
    #[must_use]
    pub fn subtree_bounds<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        root: NodeId,
    ) -> Option<CanvasRect> {
        let mut ids = vec![root];
        ids.extend(self.descendants(root));
        self.visible_node_bounds(source, ids.into_iter())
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

        while let Some(cur) = queue.pop_front() {
            let mut neighbors = BTreeSet::new();
            source.for_each_node_edge(cur, &mut |eid| {
                if let Some(edge) = source.edge(eid)
                    && !edge.hidden
                    && edge.source == cur
                {
                    neighbors.insert(edge.target);
                }
            });
            for &child in self.branch_children(Some(cur)) {
                neighbors.insert(child);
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

    /// Returns effectively visible nodes whose bounding box intersects `node`'s bounding box.
    #[must_use]
    pub fn intersecting_nodes<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        node: NodeId,
    ) -> Vec<NodeId> {
        let Some(rect) = self.node_rect(source, node) else {
            return Vec::new();
        };
        let mut hits = self.nodes_in_rect(source, rect);
        hits.retain(|&id| id != node);
        hits
    }

    /// Topological navigation: returns `node`'s visible `branch_parent` (within `focus_root`).
    #[must_use]
    pub fn navigate_parent(&self, node: NodeId) -> Option<NodeId> {
        if self.focus_root == Some(node) {
            return None;
        }
        let parent = self.nodes.get(&node)?.branch_parent?;
        self.is_node_effectively_visible(parent).then_some(parent)
    }

    /// Topological navigation: returns `node`'s first effectively visible branch child.
    #[must_use]
    pub fn navigate_first_child(&self, node: NodeId) -> Option<NodeId> {
        if self.is_collapsed(node) {
            return None;
        }
        self.branch_children(Some(node))
            .iter()
            .copied()
            .find(|&id| self.is_node_effectively_visible(id))
    }

    /// Topological navigation: returns `node`'s previous visible sibling under the same `branch_parent`.
    #[must_use]
    pub fn navigate_prev_sibling(&self, node: NodeId) -> Option<NodeId> {
        let parent = self.nodes.get(&node)?.branch_parent;
        let siblings = self.branch_children(parent);
        let pos = siblings.iter().position(|&id| id == node)?;
        siblings[..pos]
            .iter()
            .rev()
            .copied()
            .find(|&id| self.is_node_effectively_visible(id))
    }

    /// Topological navigation: returns `node`'s next visible sibling under the same `branch_parent`.
    #[must_use]
    pub fn navigate_next_sibling(&self, node: NodeId) -> Option<NodeId> {
        let parent = self.nodes.get(&node)?.branch_parent;
        let siblings = self.branch_children(parent);
        let pos = siblings.iter().position(|&id| id == node)?;
        siblings[pos + 1..]
            .iter()
            .copied()
            .find(|&id| self.is_node_effectively_visible(id))
    }

    // -----------------------------------------------------------------------
    // Focus Navigation & Camera Helpers
    // -----------------------------------------------------------------------

    /// Cycles selectable visible nodes in reading order.
    #[must_use]
    pub fn focus_next_node<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        policy: &GraphPolicy,
        reverse: bool,
    ) -> Option<NodeId> {
        let mut nodes = self.navigation_nodes(source, policy);
        if reverse {
            nodes.reverse();
        }
        let next = nodes
            .iter()
            .position(|(id, _, _)| self.selection.nodes.contains(id))
            .and_then(|index| nodes.get(index + 1))
            .or_else(|| nodes.first())?;
        Some(next.0)
    }

    /// Finds the closest selectable visible node center within 45 degrees of `(dx, dy)`.
    #[must_use]
    pub fn focus_directional_node<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        policy: &GraphPolicy,
        dx: f32,
        dy: f32,
    ) -> Option<NodeId> {
        if !dx.is_finite() || !dy.is_finite() || (dx == 0.0 && dy == 0.0) {
            return None;
        }
        let nodes = self.navigation_nodes(source, policy);
        let selected = nodes
            .iter()
            .find(|(id, _, _)| self.selection.nodes.contains(id))
            .and_then(|(_, rect, _)| rect.center())
            .or_else(|| {
                self.selection.nodes.iter().find_map(|&id| {
                    let node = source.node(id)?;
                    if policy.node_selectable(&node) && self.is_node_effectively_visible(id) {
                        self.node_rect(source, id)?.center()
                    } else {
                        None
                    }
                })
            });
        let Some(origin) = selected else {
            return nodes.first().map(|item| item.0);
        };
        let (dx, dy) = (f64::from(dx), f64::from(dy));
        nodes
            .into_iter()
            .filter_map(|(node, rect, _)| {
                let point = rect.center()?;
                let x = f64::from(point.x) - f64::from(origin.x);
                let y = f64::from(point.y) - f64::from(origin.y);
                let forward = x * dx + y * dy;
                let perpendicular = (x * dy - y * dx).abs();
                (forward > 0.0 && perpendicular <= forward).then_some((node, x * x + y * y))
            })
            .min_by(|(a, da), (b, db)| da.total_cmp(db).then_with(|| a.cmp(b)))
            .map(|(id, _)| id)
    }

    fn navigation_nodes<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        policy: &GraphPolicy,
    ) -> Vec<(NodeId, CanvasRect, bool)> {
        let mut nodes = Vec::new();
        for (&id, internal) in &self.nodes {
            if !internal.effectively_visible || !internal.rect.is_positive_finite() {
                continue;
            }
            if source
                .node(id)
                .is_some_and(|facts| policy.node_selectable(&facts))
            {
                nodes.push((id, internal.rect, internal.z_index >= 0));
            }
        }
        if nodes.iter().any(|(_, _, foreground)| *foreground) {
            nodes.retain(|(_, _, foreground)| *foreground);
        }
        nodes.sort_by(|(a, ar, _), (b, br, _)| {
            (ar.origin.y / 32.0)
                .floor()
                .total_cmp(&(br.origin.y / 32.0).floor())
                .then_with(|| ar.origin.x.total_cmp(&br.origin.x))
                .then_with(|| a.cmp(b))
        });
        nodes
    }

    /// Computes union bounds of all effectively visible nodes (cached in `O(1)` when `only_selected`
    /// is `false` and no geometry has changed).
    #[must_use]
    pub fn content_bounds<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        only_selected: bool,
    ) -> Option<CanvasRect> {
        if only_selected {
            return self.visible_node_bounds(source, self.selection.nodes.iter().copied());
        }
        if let Some(cached) = self.cached_content_bounds {
            return cached;
        }
        let mut union = None;
        for internal in self.nodes.values() {
            if internal.effectively_visible {
                include_canvas_rect(&mut union, internal.rect);
            }
        }
        union
    }

    /// Refreshes and caches the full content bounds (`O(1)` subsequent calls).
    pub fn ensure_content_bounds_cached(&mut self) -> Option<CanvasRect> {
        if let Some(cached) = self.cached_content_bounds {
            return cached;
        }
        let mut union = None;
        for internal in self.nodes.values() {
            if internal.effectively_visible {
                include_canvas_rect(&mut union, internal.rect);
            }
        }
        self.cached_content_bounds = Some(union);
        union
    }

    /// Fits the viewport to show all visible nodes (or selected nodes).
    pub fn fit_view<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        viewport: ViewSize,
        padding_px: f32,
        min_zoom: f32,
        max_zoom: f32,
        only_selected: bool,
    ) -> bool {
        let Some(bounds) = self.content_bounds(source, only_selected) else {
            return false;
        };
        let Some(next) = fit_viewport(bounds, viewport, padding_px, min_zoom, max_zoom) else {
            return false;
        };
        self.viewport = next;
        true
    }

    /// Fits the viewport to show the union bounds of the specified visible `nodes`.
    pub fn fit_nodes<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        nodes: &[NodeId],
        viewport: ViewSize,
        padding_px: f32,
        min_zoom: f32,
        max_zoom: f32,
    ) -> bool {
        let Some(bounds) = self.bounds_for_nodes(source, nodes) else {
            return false;
        };
        let Some(next) = fit_viewport(bounds, viewport, padding_px, min_zoom, max_zoom) else {
            return false;
        };
        self.viewport = next;
        true
    }

    /// Computes visible node bounds for camera planning without changing the viewport.
    #[must_use]
    pub fn bounds_for_nodes<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        nodes: &[NodeId],
    ) -> Option<CanvasRect> {
        self.visible_node_bounds(source, nodes.iter().copied())
    }

    fn visible_node_bounds<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        nodes: impl Iterator<Item = NodeId>,
    ) -> Option<CanvasRect> {
        let mut union = None;
        for id in nodes {
            if self.is_node_effectively_visible(id)
                && let Some(rect) = self.node_rect(source, id)
            {
                include_canvas_rect(&mut union, rect);
            }
        }
        union
    }

    // -----------------------------------------------------------------------
    // Edge Route Resolution (Node-Anchored, Port, Floating, Proxy, Live)
    // -----------------------------------------------------------------------

    /// Resolves a live route for `edge` using an ephemeral `route_override` (e.g. while dragging
    /// a bend handle).
    #[must_use]
    pub fn resolve_edge_with_route<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        edge: &EdgeFacts<'_>,
        route_override: EdgeRoute,
    ) -> Option<CachedEdgeRoute> {
        self.resolve_edge_live(
            source,
            edge,
            Some(route_override),
            |id| self.node_rect(source, id),
            |_| None,
        )
    }

    /// Resolves a route for `edge` with arbitrary per-node live rectangle overrides (supporting
    /// simultaneous node drags, live resize previews, and `LayoutAnimator` visual interpolation).
    #[must_use]
    pub(crate) fn resolve_edge_live<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        edge: &EdgeFacts<'_>,
        route_override: Option<EdgeRoute>,
        rect_for_node: impl Fn(NodeId) -> Option<CanvasRect>,
        delta_for_node: impl Fn(NodeId) -> Option<CanvasPoint>,
    ) -> Option<CachedEdgeRoute> {
        let (eff_src, eff_dst, hidden) = self.resolve_effective_edge_endpoints(edge);
        if hidden {
            return None;
        }
        let eff_src = eff_src?;
        let eff_dst = eff_dst?;
        let proxied_src = eff_src != edge.source;
        let proxied_dst = eff_dst != edge.target;
        let proxied = proxied_src || proxied_dst;

        let src_rect = rect_for_node(eff_src)?;
        let dst_rect = rect_for_node(eff_dst)?;

        let src_anchor_spec = if proxied_src {
            EdgeAnchor::Floating(FloatingStrategy::NearestSide)
        } else {
            edge.source_anchor
        };
        let dst_anchor_spec = if proxied_dst {
            EdgeAnchor::Floating(FloatingStrategy::NearestSide)
        } else {
            edge.target_anchor
        };

        let src_port_anchor = src_anchor_spec.port_id().and_then(|pid| {
            self.resolved_port_anchor_for_rect(
                source,
                pid,
                eff_src,
                src_rect,
                delta_for_node(eff_src),
            )
        });
        let dst_port_anchor = dst_anchor_spec.port_id().and_then(|pid| {
            self.resolved_port_anchor_for_rect(
                source,
                pid,
                eff_dst,
                dst_rect,
                delta_for_node(eff_dst),
            )
        });

        let src_fallback = src_anchor_spec
            .port_id()
            .and_then(|pid| source.port(pid))
            .map_or(HandlePosition::Right, |p| p.resolved_side());
        let dst_fallback = dst_anchor_spec
            .port_id()
            .and_then(|pid| source.port(pid))
            .map_or(HandlePosition::Left, |p| p.resolved_side());

        let src_ep = resolve_anchor_position(
            src_rect,
            src_anchor_spec,
            dst_rect,
            src_port_anchor,
            src_fallback,
        )?;
        let dst_ep = resolve_anchor_position(
            dst_rect,
            dst_anchor_spec,
            src_rect,
            dst_port_anchor,
            dst_fallback,
        )?;

        let endpoints = EdgePosition {
            source: src_ep,
            target: dst_ep,
        };

        let mut route = route_override.unwrap_or(edge.route);
        let translation = shared_edge_translation(edge, delta_for_node);
        if route_override.is_none()
            && let Some(delta) = translation
            && let Some(center) = route
                .center()
                .map(|point| point + delta)
                .filter(|p| p.is_finite())
        {
            route = route.with_center(Some(center));
        }

        let parallel_offset = self.parallel_offset_for_edge(
            edge.id,
            ParallelAnchor::effective(eff_src, edge.source, edge.source_anchor),
        );
        let waypoints = translated_waypoints(&edge.waypoints, translation);

        let path = resolve_edge_path_ex(route, endpoints, &waypoints, parallel_offset)?;
        let flattened = flatten_edge_path(&path, EdgeFlattenOptions::default()).unwrap_or_default();
        let bounds = flattened
            .conservative_bounds
            .or_else(|| path.conservative_bounds())?;

        Some(CachedEdgeRoute {
            edge: edge.id,
            effective_source: eff_src,
            effective_target: eff_dst,
            proxied,
            endpoints,
            path,
            flattened,
            bounds,
            interaction_width: edge
                .interaction_width
                .unwrap_or(DEFAULT_EDGE_INTERACTION_WIDTH),
        })
    }

    fn resolved_port_anchor_for_rect<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        port_id: PortId,
        node_id: NodeId,
        live_rect: CanvasRect,
        pure_translation: Option<CanvasPoint>,
    ) -> Option<EdgeEndpointPosition> {
        if let Some(cached) = self.port_geometry.get(&port_id)
            && cached.geometry.node == node_id
        {
            if let Some(delta) = pure_translation {
                let mut anchor = cached.geometry.anchor;
                anchor.point = anchor.point.offset(delta);
                return anchor.point.is_finite().then_some(anchor);
            }
            if let Some(orig) = self.nodes.get(&node_id).map(|n| n.rect)
                && sizes_close(orig.size, live_rect.size, SYNC_GEOMETRY_EPSILON)
            {
                let delta = CanvasPoint::new(
                    live_rect.origin.x - orig.origin.x,
                    live_rect.origin.y - orig.origin.y,
                );
                let mut anchor = cached.geometry.anchor;
                anchor.point = anchor.point.offset(delta);
                return anchor.point.is_finite().then_some(anchor);
            }
            // During live node resize, project port proportionally along its side on `live_rect`.
            let side = cached.geometry.anchor.position;
            return handle_anchor_position(live_rect, None, side);
        }
        let side = source
            .port(port_id)
            .map_or(HandlePosition::Right, |p| p.resolved_side());
        handle_anchor_position(live_rect, None, side)
    }

    /// Computes a live edge route when a nonzero `delta` translates an effective endpoint
    /// or translates both document endpoints of an edge with persisted bends.
    #[must_use]
    pub fn resolve_edge_if_moved<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        edge: &EdgeFacts<'_>,
        moving_nodes: &BTreeSet<NodeId>,
        delta: CanvasPoint,
    ) -> Option<CachedEdgeRoute> {
        if moving_nodes.is_empty() || (delta.x == 0.0 && delta.y == 0.0) || edge.hidden {
            return None;
        }
        let (eff_src, eff_dst, hidden) = self.resolve_effective_edge_endpoints(edge);
        if hidden {
            return None;
        }
        let eff_src = eff_src?;
        let eff_dst = eff_dst?;
        let translation = |node| moving_nodes.contains(&node).then_some(delta);
        if !moving_nodes.contains(&eff_src)
            && !moving_nodes.contains(&eff_dst)
            && shared_edge_translation(edge, translation).is_none()
        {
            return None;
        }
        self.resolve_edge_live(
            source,
            edge,
            None,
            |nid| {
                let rect = self.node_rect(source, nid)?;
                if moving_nodes.contains(&nid) {
                    rect.translated(delta)
                } else {
                    Some(rect)
                }
            },
            translation,
        )
    }

    pub(crate) fn refresh_dirty_routes<S: GraphSource + ?Sized>(&mut self, source: &S) {
        if self.dirty_edges.is_empty() {
            return;
        }
        self.scene_rev = self.scene_rev.wrapping_add(1);
        let dirty: Vec<EdgeId> = std::mem::take(&mut self.dirty_edges).into_iter().collect();
        for edge_id in dirty {
            let Some(edge) = source.edge(edge_id) else {
                self.routes.remove(&edge_id);
                self.edge_index.remove(edge_id);
                continue;
            };
            if let Some(route) = self.resolve_edge_live(
                source,
                &edge,
                None,
                |id| self.node_rect(source, id),
                |_| None,
            ) {
                let padded = route
                    .bounds
                    .expand(route.interaction_width * 0.5)
                    .unwrap_or(route.bounds);
                self.edge_index.upsert(edge_id, padded);
                self.routes.insert(edge_id, route);
            } else {
                self.routes.remove(&edge_id);
                self.edge_index.remove(edge_id);
            }
        }
    }

    fn invalidate_node_ports(&mut self, node: NodeId) {
        if let Some(port_ids) = self.node_ports.remove(&node) {
            for id in port_ids {
                self.port_geometry.remove(&id);
            }
        }
    }

    fn reproject_node_ports(&mut self, node: NodeId, new_bounds: CanvasRect) {
        let Some(port_ids) = self.node_ports.get(&node) else {
            return;
        };
        for pid in port_ids {
            if let Some(cached) = self.port_geometry.get_mut(pid) {
                let geom = &mut cached.geometry;
                let handle = HandleBounds {
                    rect: geom.rect_in_node,
                    position: geom.anchor.position,
                };
                if let Some(anchor) =
                    handle_anchor_position(new_bounds, Some(handle), geom.anchor.position)
                {
                    geom.bounds = CanvasRect::new(
                        CanvasPoint::new(
                            new_bounds.origin.x + geom.rect_in_node.origin.x,
                            new_bounds.origin.y + geom.rect_in_node.origin.y,
                        ),
                        geom.rect_in_node.size,
                    );
                    geom.anchor = anchor;
                }
            }
        }
    }
}

fn projection_nodes(
    endpoints: Option<(NodeId, NodeId)>,
    [source, target]: [NodeId; 2],
    has_bends: bool,
) -> [Option<NodeId>; 4] {
    match endpoints {
        Some((src, dst)) => [
            Some(src),
            Some(dst),
            has_bends.then_some(source),
            has_bends.then_some(target),
        ],
        None => [None; 4],
    }
}

pub(crate) fn shared_edge_translation(
    edge: &EdgeFacts<'_>,
    translation: impl Fn(NodeId) -> Option<CanvasPoint>,
) -> Option<CanvasPoint> {
    if edge.waypoints.is_empty() && edge.route.center().is_none() {
        return None;
    }
    let delta = translation(edge.source)?;
    (delta.is_finite()
        && delta != CanvasPoint::default()
        && translation(edge.target) == Some(delta))
    .then_some(delta)
}

fn translated_waypoints(
    waypoints: &[CanvasPoint],
    translation: Option<CanvasPoint>,
) -> Cow<'_, [CanvasPoint]> {
    match translation {
        Some(delta) if !waypoints.is_empty() => {
            Cow::Owned(waypoints.iter().map(|&point| point + delta).collect())
        }
        _ => Cow::Borrowed(waypoints),
    }
}

fn edge_query_width(width: Option<f32>) -> f32 {
    width
        .filter(|width| width.is_finite())
        .unwrap_or_default()
        .max(DEFAULT_EDGE_INTERACTION_WIDTH)
}

fn flattened_touches_rect(flattened: &FlattenedEdgePath, rect: CanvasRect) -> bool {
    let Some(rmax) = rect.checked_max() else {
        return false;
    };
    for seg in &flattened.segments {
        if rect.contains_point(seg.from) || rect.contains_point(seg.to) {
            return true;
        }
        if segment_intersects_rect(seg.from, seg.to, rect.origin, rmax) {
            return true;
        }
    }
    false
}

fn segment_intersects_rect(
    a: CanvasPoint,
    b: CanvasPoint,
    min: CanvasPoint,
    max: CanvasPoint,
) -> bool {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let mut t0 = 0.0_f32;
    let mut t1 = 1.0_f32;
    for (p, q) in [
        (-dx, a.x - min.x),
        (dx, max.x - a.x),
        (-dy, a.y - min.y),
        (dy, max.y - a.y),
    ] {
        if p == 0.0 {
            if q < 0.0 {
                return false;
            }
        } else {
            let r = q / p;
            if p < 0.0 {
                if r > t1 {
                    return false;
                }
                t0 = t0.max(r);
            } else {
                if r < t0 {
                    return false;
                }
                t1 = t1.min(r);
            }
        }
    }
    t0 <= t1
}

fn node_rect_from_facts(node: &NodeFacts<'_>, size: CanvasSize) -> CanvasRect {
    let origin = normalized_origin(node.origin);
    CanvasRect::new(
        CanvasPoint::new(
            node.pos.x - size.width * origin.0,
            node.pos.y - size.height * origin.1,
        ),
        size,
    )
}

fn rects_close(a: CanvasRect, b: CanvasRect, eps: f32) -> bool {
    (a.origin.x - b.origin.x).abs() < eps
        && (a.origin.y - b.origin.y).abs() < eps
        && sizes_close(a.size, b.size, eps)
}

fn sizes_close(a: CanvasSize, b: CanvasSize, eps: f32) -> bool {
    (a.width - b.width).abs() < eps && (a.height - b.height).abs() < eps
}

fn node_hit_contains(rect: CanvasRect, pt: CanvasPoint, min_size: f32) -> bool {
    if min_size <= 0.0 || (rect.size.width >= min_size && rect.size.height >= min_size) {
        return rect.contains_point(pt);
    }
    let width = rect.size.width.max(min_size);
    let height = rect.size.height.max(min_size);
    CanvasRect::new(
        CanvasPoint::new(
            rect.origin.x - (width - rect.size.width) * 0.5,
            rect.origin.y - (height - rect.size.height) * 0.5,
        ),
        CanvasSize::new(width, height),
    )
    .contains_point(pt)
}

fn segments_intersect(p1: CanvasPoint, p2: CanvasPoint, q1: CanvasPoint, q2: CanvasPoint) -> bool {
    let orient = |a: CanvasPoint, b: CanvasPoint, c: CanvasPoint| -> f64 {
        let abx = f64::from(b.x) - f64::from(a.x);
        let aby = f64::from(b.y) - f64::from(a.y);
        let acx = f64::from(c.x) - f64::from(a.x);
        let acy = f64::from(c.y) - f64::from(a.y);
        abx * acy - aby * acx
    };
    let on_segment = |a: CanvasPoint, b: CanvasPoint, p: CanvasPoint| -> bool {
        p.x >= a.x.min(b.x) - 1e-4
            && p.x <= a.x.max(b.x) + 1e-4
            && p.y >= a.y.min(b.y) - 1e-4
            && p.y <= a.y.max(b.y) + 1e-4
    };
    let o1 = orient(p1, p2, q1);
    let o2 = orient(p1, p2, q2);
    let o3 = orient(q1, q2, p1);
    let o4 = orient(q1, q2, p2);
    const EPS: f64 = 1e-6;

    if ((o1 > EPS && o2 < -EPS) || (o1 < -EPS && o2 > EPS))
        && ((o3 > EPS && o4 < -EPS) || (o3 < -EPS && o4 > EPS))
    {
        return true;
    }
    (o1.abs() <= EPS && on_segment(p1, p2, q1))
        || (o2.abs() <= EPS && on_segment(p1, p2, q2))
        || (o3.abs() <= EPS && on_segment(q1, q2, p1))
        || (o4.abs() <= EPS && on_segment(q1, q2, p2))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unshifted_waypoints_borrow_the_document_slice() {
        let waypoints = [
            CanvasPoint::new(100.0, 90.0),
            CanvasPoint::new(210.0, 170.0),
        ];
        let shift = CanvasPoint::new(20.0, 15.0);
        let Cow::Borrowed(original) = translated_waypoints(&waypoints, None) else {
            panic!("Unchanged waypoints were allocated");
        };
        assert!(std::ptr::eq(original, waypoints.as_slice()));
        assert!(matches!(
            translated_waypoints(&[], Some(shift)),
            Cow::Borrowed([])
        ));
        let Cow::Owned(shifted) = translated_waypoints(&waypoints, Some(shift)) else {
            panic!("Translated waypoints must be owned");
        };
        assert_eq!(shifted, waypoints.map(|point| point + shift));
    }
}
