use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::geometry::{CanvasPoint, CanvasRect, CanvasSize, ViewPoint, ViewRect, ViewSize};
use crate::ids::{EdgeId, NodeId, PortId};
use crate::model::{EdgeRoute, HandlePosition, normalized_origin};
use crate::policy::GraphPolicy;
use crate::routing::{
    DEFAULT_EDGE_INTERACTION_WIDTH, EdgeEndpointPosition, EdgeHitTestOptions, EdgePath,
    EdgePosition, HandleBounds, edge_path_distance, handle_anchor_position, resolve_edge_path,
};
use crate::scene::CanvasHitTarget;
use crate::spatial::HierarchicalSpatialIndex;
use crate::store::{EdgeFacts, GraphSource, NodeFacts, PortFacts};
use crate::viewport::{ViewportTransform, fit_viewport};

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

/// Serializable view state (viewport + selection + draw order) separate from graph documents.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct ViewState {
    pub viewport: ViewportTransform,
    pub selection: Selection,
    pub draw_order: Vec<NodeId>,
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

/// Cached resolved route for one edge.
#[derive(Debug, Clone, PartialEq)]
pub struct CachedEdgeRoute {
    pub edge: EdgeId,
    pub endpoints: EdgePosition,
    pub path: EdgePath,
    pub bounds: CanvasRect,
    pub interaction_width: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct EdgeRouteFingerprint {
    from: PortId,
    to: PortId,
    route: EdgeRoute,
    interaction_width: Option<f32>,
    hidden: bool,
    src_anchor: Option<(NodeId, HandlePosition)>,
    dst_anchor: Option<(NodeId, HandlePosition)>,
}

/// Per-canvas view state and ephemeral geometry/route/spatial cache.
///
/// Measured node sizes and port positions live strictly here and are never written back into the
/// authoritative graph document.
#[derive(Debug, Clone)]
pub struct CanvasView {
    pub viewport: ViewportTransform,
    pub selection: Selection,
    pub draw_order: Vec<NodeId>,
    pub default_node_size: CanvasSize,
    draw_rank: BTreeMap<NodeId, u64>,
    node_z_index: BTreeMap<NodeId, i32>,
    next_draw_rank: u64,
    node_rects: BTreeMap<NodeId, CanvasRect>,
    measured_sizes: BTreeMap<NodeId, CanvasSize>,
    explicit_size_nodes: BTreeSet<NodeId>,
    hidden_nodes: BTreeSet<NodeId>,
    node_ports: BTreeMap<NodeId, Vec<PortId>>,
    port_geometry: BTreeMap<PortId, CachedPortGeometry>,
    min_measured_port_hit_size: Option<f32>,
    routes: BTreeMap<EdgeId, CachedEdgeRoute>,
    edge_fingerprints: BTreeMap<EdgeId, EdgeRouteFingerprint>,
    max_edge_interaction_width: f32,
    node_index: HierarchicalSpatialIndex<NodeId>,
    edge_index: HierarchicalSpatialIndex<EdgeId>,
    dirty_edges: BTreeSet<EdgeId>,
    last_revision: Option<u64>,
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
            draw_order: Vec::new(),
            default_node_size: DEFAULT_FALLBACK_NODE_SIZE,
            draw_rank: BTreeMap::new(),
            node_z_index: BTreeMap::new(),
            next_draw_rank: 0,
            node_rects: BTreeMap::new(),
            measured_sizes: BTreeMap::new(),
            explicit_size_nodes: BTreeSet::new(),
            hidden_nodes: BTreeSet::new(),
            node_ports: BTreeMap::new(),
            port_geometry: BTreeMap::new(),
            min_measured_port_hit_size: None,
            routes: BTreeMap::new(),
            edge_fingerprints: BTreeMap::new(),
            max_edge_interaction_width: DEFAULT_EDGE_INTERACTION_WIDTH,
            node_index: HierarchicalSpatialIndex::default(),
            edge_index: HierarchicalSpatialIndex::default(),
            dirty_edges: BTreeSet::new(),
            last_revision: None,
        }
    }

    /// Exports sanitized persistent view state.
    #[must_use]
    pub fn save_state(&self) -> ViewState {
        ViewState {
            viewport: self.viewport,
            selection: self.selection.clone(),
            draw_order: self.draw_order.clone(),
        }
    }

    /// Restores view state and prunes any IDs missing from `source`.
    pub fn restore_state<S: GraphSource + ?Sized>(&mut self, state: ViewState, source: &S) {
        if state.viewport.is_valid() {
            self.viewport = state.viewport;
        }
        self.selection = state.selection;
        self.draw_order = state.draw_order;
        self.last_revision = None;
        self.sync_graph(source);
    }

    /// Synchronizes view caches, draw order, and selection with `source`.
    /// O(1) no-op when `source.revision()` returns `Some(rev)` matching the last synced revision.
    pub fn sync_graph<S: GraphSource + ?Sized>(&mut self, source: &S) {
        let rev = source.revision();
        if rev.is_some() && self.last_revision == rev {
            return;
        }
        self.last_revision = rev;

        let mut live_nodes = BTreeSet::new();
        let mut live_edges = BTreeSet::new();

        source.for_each_node(&mut |node| {
            live_nodes.insert(node.id);
            self.node_z_index.insert(node.id, node.z_index);
            if node.size.is_some() {
                self.explicit_size_nodes.insert(node.id);
            } else if self.explicit_size_nodes.remove(&node.id) {
                // Node switched from explicit sizing back to auto-sizing: drop stale measured
                // dimensions so routes & layout fall back cleanly until the next measurement pass.
                self.measured_sizes.remove(&node.id);
            }
            let expected_size = node
                .size
                .or_else(|| self.measured_sizes.get(&node.id).copied())
                .unwrap_or(self.default_node_size);
            let rect = node_rect_from_facts(&node, expected_size);
            let prev_rect = self.node_rects.get(&node.id).copied();
            let moved =
                prev_rect.is_none_or(|prev| !rects_close(prev, rect, SYNC_GEOMETRY_EPSILON));
            let was_hidden = self.hidden_nodes.contains(&node.id);
            let visibility_changed = was_hidden != node.hidden;

            if node.hidden {
                self.hidden_nodes.insert(node.id);
                self.node_index.remove(node.id);
            } else {
                self.hidden_nodes.remove(&node.id);
                if moved || visibility_changed || !self.node_index.contains(node.id) {
                    self.node_index.upsert(node.id, rect);
                }
            }

            if moved {
                self.node_rects.insert(node.id, rect);
                if prev_rect
                    .is_some_and(|prev| !sizes_close(prev.size, rect.size, SYNC_GEOMETRY_EPSILON))
                {
                    // Dimensions changed: old node-local port offsets are stale until re-measured.
                    self.invalidate_node_ports(node.id);
                } else {
                    self.reproject_node_ports(node.id, rect);
                }
            }

            if moved || visibility_changed {
                source.for_each_node_edge(node.id, &mut |edge_id| {
                    self.dirty_edges.insert(edge_id);
                });
            }
        });

        // Prune removed nodes
        let dead_nodes: Vec<NodeId> = self
            .node_rects
            .keys()
            .copied()
            .filter(|id| !live_nodes.contains(id))
            .collect();
        for id in dead_nodes {
            self.node_rects.remove(&id);
            self.measured_sizes.remove(&id);
            self.explicit_size_nodes.remove(&id);
            self.hidden_nodes.remove(&id);
            self.node_z_index.remove(&id);
            self.node_index.remove(id);
            self.invalidate_node_ports(id);
        }
        self.selection
            .nodes
            .retain(|id| live_nodes.contains(id) && !self.hidden_nodes.contains(id));

        // Keep existing draw_order (deduplicated) for surviving nodes, append new ones deterministically
        let mut seen_order = BTreeSet::new();
        self.draw_order
            .retain(|id| live_nodes.contains(id) && seen_order.insert(*id));
        for id in &live_nodes {
            if seen_order.insert(*id) {
                self.draw_order.push(*id);
            }
        }
        self.rebuild_draw_ranks();

        let mut invalidated_ports = BTreeSet::new();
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

        let mut max_width = DEFAULT_EDGE_INTERACTION_WIDTH;
        source.for_each_edge(&mut |edge| {
            live_edges.insert(edge.id);
            if let Some(w) = edge.interaction_width
                && w.is_finite()
                && w > max_width
            {
                max_width = w;
            }
            let src_port = source.port(edge.from);
            let dst_port = source.port(edge.to);
            let endpoint_hidden = src_port
                .as_ref()
                .is_some_and(|p| self.hidden_nodes.contains(&p.node))
                || dst_port
                    .as_ref()
                    .is_some_and(|p| self.hidden_nodes.contains(&p.node));
            let fp = EdgeRouteFingerprint {
                from: edge.from,
                to: edge.to,
                route: edge.route,
                interaction_width: edge.interaction_width,
                hidden: edge.hidden || endpoint_hidden,
                src_anchor: src_port.as_ref().map(|p| (p.node, p.resolved_side())),
                dst_anchor: dst_port.as_ref().map(|p| (p.node, p.resolved_side())),
            };
            let changed = self.edge_fingerprints.get(&edge.id) != Some(&fp);
            if changed {
                self.edge_fingerprints.insert(edge.id, fp);
            }
            if changed
                || (!self.routes.contains_key(&edge.id) && !fp.hidden)
                || invalidated_ports.contains(&edge.from)
                || invalidated_ports.contains(&edge.to)
            {
                self.dirty_edges.insert(edge.id);
            }
        });
        self.max_edge_interaction_width = max_width;

        let dead_edges: Vec<EdgeId> = self
            .edge_fingerprints
            .keys()
            .copied()
            .filter(|id| !live_edges.contains(id))
            .collect();
        for id in dead_edges {
            self.routes.remove(&id);
            self.edge_fingerprints.remove(&id);
            self.edge_index.remove(id);
            self.dirty_edges.remove(&id);
        }
        self.selection.edges.retain(|id| {
            live_edges.contains(id) && self.edge_fingerprints.get(id).is_some_and(|fp| !fp.hidden)
        });
    }

    /// Records measured node bounds and optional node-local port rects from a UI framework layout
    /// pass. Pass `ports: Some(slice)` for normal node rendering (pruning omitted ports), or
    /// `ports: None` for overview/LOD rendering (reprojecting measured ports across translations
    /// and invalidating them when the node size changes).
    /// Returns `true` if any cached geometry changed beyond epsilon.
    pub fn set_node_geometry<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        node: NodeId,
        bounds: CanvasRect,
        ports: Option<&[MeasuredPort]>,
    ) -> bool {
        if !bounds.is_positive_finite() {
            return false;
        }
        let Some(facts) = source.node(node) else {
            return false;
        };
        let is_hidden = facts.hidden;
        if facts.size.is_some() {
            self.explicit_size_nodes.insert(node);
        } else {
            self.explicit_size_nodes.remove(&node);
        }
        // Always record measured size even if it matches the default fallback size.
        self.measured_sizes.insert(node, bounds.size);

        let mut changed = false;
        let prev_rect = self.node_rects.get(&node).copied();
        let rect_changed =
            prev_rect.is_none_or(|prev| !rects_close(prev, bounds, MEASURE_GEOMETRY_EPSILON));
        if rect_changed {
            self.node_rects.insert(node, bounds);
            if is_hidden {
                self.node_index.remove(node);
            } else {
                self.node_index.upsert(node, bounds);
            }
            changed = true;
        } else if !is_hidden && !self.node_index.contains(node) {
            self.node_index.upsert(node, bounds);
        }

        if let Some(measured_ports) = ports {
            let mut next_port_ids = Vec::with_capacity(measured_ports.len());
            let mut next_set = BTreeSet::new();
            for measured in measured_ports {
                let Some(port) = source.port(measured.id).filter(|port| port.node == node) else {
                    continue;
                };
                let handle = HandleBounds {
                    rect: measured.rect_in_node,
                    position: measured.side,
                };
                let Some(anchor) = handle_anchor_position(bounds, Some(handle), measured.side)
                else {
                    continue;
                };
                let abs_bounds = CanvasRect::new(
                    CanvasPoint::new(
                        bounds.origin.x + measured.rect_in_node.origin.x,
                        bounds.origin.y + measured.rect_in_node.origin.y,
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
        } else if rect_changed {
            if prev_rect
                .is_some_and(|prev| !sizes_close(prev.size, bounds.size, MEASURE_GEOMETRY_EPSILON))
            {
                self.invalidate_node_ports(node);
            } else {
                self.reproject_node_ports(node, bounds);
            }
        }

        if changed {
            source.for_each_node_edge(node, &mut |edge_id| {
                self.dirty_edges.insert(edge_id);
            });
        }
        changed
    }

    /// O(1) lookup for a single node's measured canvas size.
    #[must_use]
    pub fn node_size(&self, node: NodeId) -> Option<CanvasSize> {
        self.measured_sizes.get(&node).copied()
    }

    /// Borrows the map of measured canvas sizes.
    #[must_use]
    pub fn measured_sizes(&self) -> &BTreeMap<NodeId, CanvasSize> {
        &self.measured_sizes
    }

    /// Returns a cloned map of measured canvas sizes suitable for passing to `jellyflow-layout`.
    #[must_use]
    pub fn measured_node_sizes(&self) -> BTreeMap<NodeId, CanvasSize> {
        self.measured_sizes.clone()
    }

    /// Returns the best-known canvas rectangle for `node` (measured or fallback).
    #[must_use]
    pub fn node_rect<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        node: NodeId,
    ) -> Option<CanvasRect> {
        if let Some(&rect) = self.node_rects.get(&node) {
            return Some(rect);
        }
        let facts = source.node(node)?;
        let size = facts
            .size
            .or_else(|| self.measured_sizes.get(&node).copied())
            .unwrap_or(self.default_node_size);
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
            self.draw_rank.insert(id, rank);
            return true;
        }
        false
    }

    fn rebuild_draw_ranks(&mut self) {
        self.draw_rank.clear();
        for (idx, &id) in self.draw_order.iter().enumerate() {
            self.draw_rank.insert(id, idx as u64);
        }
        self.next_draw_rank = self.draw_order.len() as u64;
    }

    /// Returns visible non-hidden node IDs intersecting `viewport` (expanded by `overscan_px`),
    /// sorted in `draw_order` (back to front) in `O(k log k)` over spatially visible candidates.
    #[must_use]
    pub fn visible_nodes<S: GraphSource + ?Sized>(
        &self,
        source: &S,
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
                source.node(node_id).is_some_and(|n| !n.hidden)
                    && self
                        .node_rects
                        .get(&node_id)
                        .is_some_and(|r| r.intersects(query_rect))
            })
            .collect();
        self.sort_nodes_for_paint(&mut out);
        out
    }

    pub(crate) fn sort_nodes_for_paint(&self, nodes: &mut [NodeId]) {
        nodes.sort_by_key(|id| {
            (
                self.node_z_index.get(id).copied().unwrap_or(0),
                self.draw_rank.get(id).copied().unwrap_or(u64::MAX),
                *id,
            )
        });
    }

    /// Returns all visible non-hidden nodes with strictly higher `z_index` whose bounding-box
    /// center lies inside `container`'s canvas rectangle (used for spatial group/comment frame
    /// dragging without parent-coordinate complexity).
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
        let candidates = self.node_index.query_rect(container_rect);
        let mut out: Vec<NodeId> = candidates
            .into_iter()
            .filter(|&id| {
                if id == container {
                    return false;
                }
                let Some(facts) = source.node(id) else {
                    return false;
                };
                if facts.hidden || facts.z_index <= container_facts.z_index {
                    return false;
                }
                self.node_rect(source, id)
                    .and_then(CanvasRect::center)
                    .is_some_and(|center| container_rect.contains_point(center))
            })
            .collect();
        out.sort_by_key(|id| {
            (
                self.node_z_index.get(id).copied().unwrap_or(0),
                self.draw_rank.get(id).copied().unwrap_or(u64::MAX),
                *id,
            )
        });
        out
    }

    /// Returns all visible edge IDs intersecting `viewport`, plus any edges incident to
    /// `extra_active_nodes` (e.g. nodes currently being dragged so wires never disappear mid-drag).
    pub fn visible_edge_ids<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        viewport: ViewRect,
        extra_active_nodes: Option<&BTreeSet<NodeId>>,
    ) -> Vec<EdgeId> {
        self.refresh_dirty_routes(source);
        let Some(canvas_rect) = viewport.to_canvas_rect(self.viewport) else {
            return Vec::new();
        };
        let query_rect = canvas_rect
            .expand(32.0 / self.viewport.zoom)
            .unwrap_or(canvas_rect);
        let mut ids = self.edge_index.query_rect(query_rect);
        ids.retain(|eid| {
            self.routes
                .get(eid)
                .is_some_and(|r| r.bounds.intersects(query_rect))
        });
        if let Some(active_nodes) = extra_active_nodes {
            for &nid in active_nodes {
                source.for_each_node_edge(nid, &mut |eid| {
                    if self.routes.contains_key(&eid) {
                        ids.insert(eid);
                    }
                });
            }
        }
        ids.into_iter().collect()
    }

    /// Borrows a cached route for `edge` (call after `visible_edge_ids` or `refresh_routes`).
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

    /// Returns the topmost visible node containing `view_point` in `O(k)` over local spatial hits.
    #[must_use]
    pub fn pick_node<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        view_point: ViewPoint,
    ) -> Option<NodeId> {
        self.pick_node_filtered(source, view_point, |_| true)
    }

    /// Returns the topmost visible foreground node (`z_index >= 0`) containing `view_point`.
    /// Foreground nodes paint above resting edges.
    #[must_use]
    pub fn pick_foreground_node<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        view_point: ViewPoint,
    ) -> Option<NodeId> {
        self.pick_node_filtered(source, view_point, |n| n.z_index >= 0)
    }

    /// Returns the topmost visible backdrop node (`z_index < 0`, such as group/comment frames)
    /// containing `view_point`. Backdrop nodes paint below resting edges.
    #[must_use]
    pub fn pick_backdrop_node<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        view_point: ViewPoint,
    ) -> Option<NodeId> {
        self.pick_node_filtered(source, view_point, |n| n.z_index < 0)
    }

    fn pick_node_filtered<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        view_point: ViewPoint,
        mut pred: impl FnMut(&NodeFacts<'_>) -> bool,
    ) -> Option<NodeId> {
        let canvas_pt = view_point.to_canvas_point(self.viewport)?;
        let query = CanvasRect::new(canvas_pt, CanvasSize::new(0.0, 0.0));
        let candidates = self.node_index.query_rect(query);
        candidates
            .into_iter()
            .filter(|&node_id| {
                source.node(node_id).is_some_and(|n| !n.hidden && pred(&n))
                    && self
                        .node_rects
                        .get(&node_id)
                        .is_some_and(|r| r.contains_point(canvas_pt))
            })
            .max_by_key(|id| {
                (
                    self.node_z_index.get(id).copied().unwrap_or(0),
                    self.draw_rank.get(id).copied().unwrap_or(u64::MAX),
                    *id,
                )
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
        let hit_size = Some(self.min_measured_port_hit_size.unwrap_or_default());
        if let Some(&(port, _)) = self
            .ports_near_with_hit_size(source, point, port_radius_px, hit_size, filter)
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
        filter: impl FnMut(&PortFacts<'_>) -> bool,
    ) -> Vec<(PortId, f32)> {
        self.ports_near_with_hit_size(
            source,
            view_point,
            radius_px,
            self.min_measured_port_hit_size,
            filter,
        )
    }

    fn ports_near_with_hit_size<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        view_point: ViewPoint,
        radius_px: f32,
        min_hit_size: Option<f32>,
        mut filter: impl FnMut(&PortFacts<'_>) -> bool,
    ) -> Vec<(PortId, f32)> {
        if !view_point.is_finite() || !radius_px.is_finite() || radius_px < 0.0 {
            return Vec::new();
        }
        let Some(canvas_pt) = view_point.to_canvas_point(self.viewport) else {
            return Vec::new();
        };
        let hit_radius = min_hit_size.unwrap_or_default() * 0.5;
        let radius_canvas =
            (radius_px / self.viewport.zoom).max(hit_radius) + PORT_OVERHANG_MARGIN_CANVAS;
        let query = CanvasRect::new(
            CanvasPoint::new(canvas_pt.x - radius_canvas, canvas_pt.y - radius_canvas),
            CanvasSize::new(radius_canvas * 2.0, radius_canvas * 2.0),
        );
        let candidate_nodes = self.node_index.query_rect(query);

        let mut hits = Vec::new();
        for node_id in candidate_nodes {
            if source.node(node_id).is_none_or(|n| n.hidden) {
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
                if dist <= radius_px
                    || min_hit_size.is_some_and(|s| self.port_rect_contains(port.id, canvas_pt, s))
                {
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
        candidates.extend(self.dirty_edges.iter().copied());

        let mut best: Option<(EdgeId, f32)> = None;
        for edge_id in candidates {
            // Immutable picking can run immediately after a measurement, before the route cache
            // is refreshed. Include dirty edges even if their old bounds miss the query.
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
            let hit_width = route.interaction_width.max(radius_px * 2.0);
            let Some(options) =
                EdgeHitTestOptions::new(hit_width, 0.75).for_zoom(self.viewport.zoom)
            else {
                continue;
            };
            if let Ok(Some(dist)) = edge_path_distance(&route.path, canvas_pt, options)
                && dist <= options.radius()
                && best.is_none_or(|(best_id, best_dist)| {
                    dist < best_dist || (dist == best_dist && edge_id < best_id)
                })
            {
                best = Some((edge_id, dist));
            }
        }
        best.map(|(id, _)| id)
    }

    /// Returns all visible nodes whose bounding box intersects `rect`.
    #[must_use]
    pub fn nodes_in_rect<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        rect: CanvasRect,
    ) -> Vec<NodeId> {
        let candidates = self.node_index.query_rect(rect);
        candidates
            .into_iter()
            .filter(|&id| {
                source.node(id).is_some_and(|n| !n.hidden)
                    && self.node_rects.get(&id).is_some_and(|r| r.intersects(rect))
            })
            .collect()
    }

    /// Returns all visible edges whose route bounds intersect `rect` (or whose curve touches it).
    pub fn edges_in_rect<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        rect: CanvasRect,
    ) -> Vec<EdgeId> {
        self.refresh_dirty_routes(source);
        let candidates = self.edge_index.query_rect(rect);
        candidates
            .into_iter()
            .filter(|&id| {
                self.routes.get(&id).is_some_and(|route| {
                    route.bounds.intersects(rect)
                        && (rect.contains_point(route.endpoints.source.point)
                            || rect.contains_point(route.endpoints.target.point)
                            || edge_touches_rect(&route.path, rect))
                })
            })
            .collect()
    }

    /// Cycles selectable nodes in reading order. Rows are 32 canvas units tall and ordered
    /// left to right, then by ID. Backdrops participate when there are no foreground candidates.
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

    /// Finds the closest selectable node center within 45 degrees of the requested direction.
    /// With no current selection it starts at the first node in reading order.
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
                    if policy.node_selectable(&node) {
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
        source.for_each_node(&mut |node| {
            if policy.node_selectable(&node)
                && let Some(rect) = self
                    .node_rect(source, node.id)
                    .filter(|r| r.is_positive_finite())
            {
                nodes.push((node.id, rect, node.z_index >= 0));
            }
        });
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

    /// Computes union bounds of all visible nodes (or only selected nodes if `only_selected`).
    #[must_use]
    pub fn content_bounds<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        only_selected: bool,
    ) -> Option<CanvasRect> {
        let mut union: Option<CanvasRect> = None;
        if only_selected {
            for &id in &self.selection.nodes {
                let Some(node) = source.node(id) else {
                    continue;
                };
                if node.hidden {
                    continue;
                }
                if let Some(rect) = self.node_rect(source, id) {
                    union = Some(match union {
                        Some(acc) => acc.union(rect).unwrap_or(acc),
                        None => rect,
                    });
                }
            }
            return union;
        }
        source.for_each_node(&mut |node| {
            if node.hidden {
                return;
            }
            if let Some(rect) = self.node_rect(source, node.id) {
                union = Some(match union {
                    Some(acc) => acc.union(rect).unwrap_or(acc),
                    None => rect,
                });
            }
        });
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
        let mut union: Option<CanvasRect> = None;
        for &id in nodes {
            let Some(facts) = source.node(id) else {
                continue;
            };
            if facts.hidden {
                continue;
            }
            if let Some(rect) = self.node_rect(source, id) {
                union = Some(match union {
                    Some(acc) => acc.union(rect).unwrap_or(acc),
                    None => rect,
                });
            }
        }
        union
    }

    /// Resolves a live route for `edge` using an ephemeral `route_override` (e.g. while dragging an
    /// orthogonal or smooth-step midpoint bend handle before committing `GraphChange::SetEdgeRoute`).
    #[must_use]
    pub fn resolve_edge_with_route<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        edge: &EdgeFacts<'_>,
        route_override: EdgeRoute,
    ) -> Option<CachedEdgeRoute> {
        if edge.hidden {
            return None;
        }
        let src_port = source.port(edge.from)?;
        let dst_port = source.port(edge.to)?;
        if source.node(src_port.node).is_none_or(|n| n.hidden)
            || source.node(dst_port.node).is_none_or(|n| n.hidden)
        {
            return None;
        }
        let endpoints = EdgePosition {
            source: self.port_anchor(source, edge.from)?,
            target: self.port_anchor(source, edge.to)?,
        };
        let path = resolve_edge_path(route_override, endpoints)?;
        let bounds = path.conservative_bounds()?;
        Some(CachedEdgeRoute {
            edge: edge.id,
            endpoints,
            path,
            bounds,
            interaction_width: edge
                .interaction_width
                .unwrap_or(DEFAULT_EDGE_INTERACTION_WIDTH),
        })
    }

    /// Computes a live edge route ONLY when at least one endpoint node belongs to `moving_nodes`
    /// and `delta` is non-zero. Returns `None` for stationary edges so renderers can hit cached
    /// routes and GPU path caches in O(1) while dragging a subset of nodes.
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
        let src_port = source.port(edge.from)?;
        let dst_port = source.port(edge.to)?;
        if !moving_nodes.contains(&src_port.node) && !moving_nodes.contains(&dst_port.node) {
            return None;
        }
        self.resolve_edge_with_offset(source, edge, |nid| {
            if moving_nodes.contains(&nid) {
                delta
            } else {
                CanvasPoint::default()
            }
        })
    }

    /// Returns a freshly computed route for one edge (even if nodes are currently being dragged with
    /// an ephemeral `drag_offset` closure).
    #[must_use]
    pub fn resolve_edge_with_offset<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        edge: &EdgeFacts<'_>,
        drag_offset: impl Fn(NodeId) -> CanvasPoint,
    ) -> Option<CachedEdgeRoute> {
        if edge.hidden {
            return None;
        }
        let src_port = source.port(edge.from)?;
        let dst_port = source.port(edge.to)?;
        if source.node(src_port.node).is_none_or(|n| n.hidden)
            || source.node(dst_port.node).is_none_or(|n| n.hidden)
        {
            return None;
        }
        let src_delta = drag_offset(src_port.node);
        let dst_delta = drag_offset(dst_port.node);
        let mut src_anchor = self.port_anchor(source, edge.from)?;
        let mut dst_anchor = self.port_anchor(source, edge.to)?;
        src_anchor.point = src_anchor.point.offset(src_delta);
        dst_anchor.point = dst_anchor.point.offset(dst_delta);
        let endpoints = EdgePosition {
            source: src_anchor,
            target: dst_anchor,
        };
        let route = if src_delta == dst_delta && (src_delta.x != 0.0 || src_delta.y != 0.0) {
            match edge.route.center() {
                Some(center) => edge.route.with_center(Some(center.offset(src_delta))),
                None => edge.route,
            }
        } else {
            edge.route
        };
        let path = resolve_edge_path(route, endpoints)?;
        let bounds = path.conservative_bounds()?;
        Some(CachedEdgeRoute {
            edge: edge.id,
            endpoints,
            path,
            bounds,
            interaction_width: edge
                .interaction_width
                .unwrap_or(DEFAULT_EDGE_INTERACTION_WIDTH),
        })
    }

    fn refresh_dirty_routes<S: GraphSource + ?Sized>(&mut self, source: &S) {
        if self.dirty_edges.is_empty() {
            return;
        }
        let dirty: Vec<EdgeId> = std::mem::take(&mut self.dirty_edges).into_iter().collect();
        for edge_id in dirty {
            let Some(edge) = source.edge(edge_id) else {
                self.routes.remove(&edge_id);
                self.edge_index.remove(edge_id);
                continue;
            };
            if let Some(route) =
                self.resolve_edge_with_offset(source, &edge, |_| CanvasPoint::default())
            {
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

fn edge_touches_rect(path: &EdgePath, rect: CanvasRect) -> bool {
    let Ok(flattened) = crate::routing::flatten_edge_path(path, Default::default()) else {
        return false;
    };
    let Some(rmax) = rect.checked_max() else {
        return false;
    };
    for seg in flattened.segments {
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
    // Liang-Barsky slab clipping in [0, 1]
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
