use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::geometry::{CanvasPoint, CanvasRect, CanvasSize, ViewPoint, ViewRect, ViewSize};
use crate::ids::{EdgeId, NodeId, PortId};
use crate::model::{HandlePosition, normalized_origin};
use crate::routing::{
    DEFAULT_EDGE_INTERACTION_WIDTH, EdgeEndpointPosition, EdgeHitTestOptions, EdgePath,
    EdgePosition, HandleBounds, edge_path_distance, handle_anchor_position, resolve_edge_path,
};
use crate::spatial::HierarchicalSpatialIndex;
use crate::store::{EdgeFacts, GraphSource, NodeFacts, PortFacts};
use crate::viewport::{ViewportTransform, fit_viewport};

const DEFAULT_FALLBACK_NODE_SIZE: CanvasSize = CanvasSize::new(220.0, 120.0);
const GEOMETRY_EPSILON: f32 = 0.5;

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

/// Cached resolved route for one edge.
#[derive(Debug, Clone, PartialEq)]
pub struct CachedEdgeRoute {
    pub edge: EdgeId,
    pub endpoints: EdgePosition,
    pub path: EdgePath,
    pub bounds: CanvasRect,
    pub interaction_width: f32,
}

/// Per-canvas view state and ephemeral geometry/route/spatial cache.
///
/// Measured node sizes and port positions live strictly here — never written back into the
/// authoritative graph document.
#[derive(Debug, Clone)]
pub struct CanvasView {
    pub viewport: ViewportTransform,
    pub selection: Selection,
    pub draw_order: Vec<NodeId>,
    pub default_node_size: CanvasSize,
    node_rects: BTreeMap<NodeId, CanvasRect>,
    measured_sizes: BTreeMap<NodeId, CanvasSize>,
    node_ports: BTreeMap<NodeId, Vec<PortId>>,
    port_geometry: BTreeMap<PortId, PortGeometry>,
    routes: BTreeMap<EdgeId, CachedEdgeRoute>,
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
            node_rects: BTreeMap::new(),
            measured_sizes: BTreeMap::new(),
            node_ports: BTreeMap::new(),
            port_geometry: BTreeMap::new(),
            routes: BTreeMap::new(),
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
    pub fn restore_state(&mut self, state: ViewState, source: &dyn GraphSource) {
        if state.viewport.is_valid() {
            self.viewport = state.viewport;
        }
        self.selection = state.selection;
        self.draw_order = state.draw_order;
        self.last_revision = None;
        self.sync_graph(source);
    }

    /// Synchronizes view caches, draw order, and selection with `source`.
    /// Cheap no-op when `source.revision()` has not changed.
    pub fn sync_graph(&mut self, source: &dyn GraphSource) {
        let rev = source.revision();
        if self.last_revision == Some(rev) && rev != 0 {
            return;
        }
        self.last_revision = Some(rev);

        let mut live_nodes = BTreeSet::new();
        let mut live_ports = BTreeSet::new();
        let mut live_edges = BTreeSet::new();

        source.for_each_node(&mut |node| {
            live_nodes.insert(node.id);
            let expected_size = node
                .size
                .or_else(|| self.measured_sizes.get(&node.id).copied())
                .unwrap_or(self.default_node_size);
            let rect = node_rect_from_facts(node, expected_size);
            let moved = self
                .node_rects
                .get(&node.id)
                .is_none_or(|prev| !rects_close(*prev, rect));
            if moved {
                self.node_rects.insert(node.id, rect);
                if node.hidden {
                    self.node_index.remove(node.id);
                } else {
                    self.node_index.upsert(node.id, rect);
                }
                self.reproject_node_ports(node.id, rect);
                source.for_each_node_edge(node.id, &mut |edge_id| {
                    self.dirty_edges.insert(edge_id);
                });
            } else if node.hidden {
                self.node_index.remove(node.id);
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
            self.node_index.remove(id);
            if let Some(ports) = self.node_ports.remove(&id) {
                for pid in ports {
                    self.port_geometry.remove(&pid);
                }
            }
        }
        self.selection.nodes.retain(|id| live_nodes.contains(id));

        // Keep existing draw_order for surviving nodes, append new ones deterministically
        self.draw_order.retain(|id| live_nodes.contains(id));
        let in_order: BTreeSet<NodeId> = self.draw_order.iter().copied().collect();
        for id in &live_nodes {
            if !in_order.contains(id) {
                self.draw_order.push(*id);
            }
        }

        // Track live ports & edges
        for &node_id in &live_nodes {
            source.for_each_node_port(node_id, &mut |port| {
                live_ports.insert(port.id);
            });
        }
        self.port_geometry.retain(|pid, _| live_ports.contains(pid));

        source.for_each_edge(&mut |edge| {
            live_edges.insert(edge.id);
            if !self.routes.contains_key(&edge.id) || edge.hidden {
                self.dirty_edges.insert(edge.id);
            }
        });
        let dead_edges: Vec<EdgeId> = self
            .routes
            .keys()
            .copied()
            .filter(|id| !live_edges.contains(id))
            .collect();
        for id in dead_edges {
            self.routes.remove(&id);
            self.edge_index.remove(id);
            self.dirty_edges.remove(&id);
        }
        self.selection.edges.retain(|id| live_edges.contains(id));
    }

    /// Records measured node bounds and node-local port rects from a UI framework layout pass.
    /// Returns `true` if any cached geometry changed beyond epsilon.
    pub fn set_node_geometry(
        &mut self,
        source: &dyn GraphSource,
        node: NodeId,
        bounds: CanvasRect,
        ports: &[MeasuredPort],
    ) -> bool {
        if !bounds.is_positive_finite() {
            return false;
        }
        let mut changed = false;
        let prev_rect = self.node_rects.get(&node).copied();
        if prev_rect.is_none_or(|prev| !rects_close(prev, bounds)) {
            self.node_rects.insert(node, bounds);
            self.measured_sizes.insert(node, bounds.size);
            self.node_index.upsert(node, bounds);
            changed = true;
        }

        let mut port_ids = Vec::with_capacity(ports.len());
        for measured in ports {
            if !measured.rect_in_node.is_positive_finite() {
                continue;
            }
            let handle = HandleBounds {
                rect: measured.rect_in_node,
                position: measured.side,
            };
            let Some(anchor) = handle_anchor_position(bounds, Some(handle), measured.side) else {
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
            let port_changed = self.port_geometry.get(&measured.id).is_none_or(|prev| {
                prev.anchor.position != next.anchor.position
                    || !rects_close(prev.bounds, next.bounds)
            });
            if port_changed {
                self.port_geometry.insert(measured.id, next);
                changed = true;
            }
            port_ids.push(measured.id);
        }
        self.node_ports.insert(node, port_ids);

        if changed {
            source.for_each_node_edge(node, &mut |edge_id| {
                self.dirty_edges.insert(edge_id);
            });
        }
        changed
    }

    /// Returns the map of measured canvas sizes suitable for passing to `jellyflow-layout`.
    #[must_use]
    pub fn measured_node_sizes(&self) -> BTreeMap<NodeId, CanvasSize> {
        self.measured_sizes.clone()
    }

    /// Returns the best-known canvas rectangle for `node` (measured or fallback).
    #[must_use]
    pub fn node_rect(&self, source: &dyn GraphSource, node: NodeId) -> Option<CanvasRect> {
        if let Some(&rect) = self.node_rects.get(&node) {
            return Some(rect);
        }
        let facts = source.node(node)?;
        let size = facts
            .size
            .or_else(|| self.measured_sizes.get(&node).copied())
            .unwrap_or(self.default_node_size);
        Some(node_rect_from_facts(facts, size))
    }

    /// Returns the best-known canvas anchor for `port` (measured handle or node fallback side).
    #[must_use]
    pub fn port_anchor(
        &self,
        source: &dyn GraphSource,
        port_id: PortId,
    ) -> Option<EdgeEndpointPosition> {
        if let Some(geom) = self.port_geometry.get(&port_id) {
            return Some(geom.anchor);
        }
        let port = source.port(port_id)?;
        let node_rect = self.node_rect(source, port.node)?;
        handle_anchor_position(node_rect, None, port.resolved_side())
    }

    /// Returns cached port geometry when measured by the adapter.
    #[must_use]
    pub fn port_geometry(&self, port_id: PortId) -> Option<PortGeometry> {
        self.port_geometry.get(&port_id).copied()
    }

    /// Brings `node` to the top of `draw_order`.
    pub fn bring_to_front(&mut self, node: NodeId) {
        if let Some(pos) = self.draw_order.iter().position(|&id| id == node) {
            let id = self.draw_order.remove(pos);
            self.draw_order.push(id);
        }
    }

    /// Returns visible non-hidden node IDs intersecting `viewport` (expanded by `overscan_px`),
    /// sorted in `draw_order` (back to front).
    #[must_use]
    pub fn visible_nodes(
        &self,
        source: &dyn GraphSource,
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
        let mut out = Vec::new();
        for &node_id in &self.draw_order {
            if !candidates.contains(&node_id) {
                continue;
            }
            if source.node(node_id).is_some_and(|n| !n.hidden)
                && self
                    .node_rects
                    .get(&node_id)
                    .is_some_and(|r| r.intersects(query_rect))
            {
                out.push(node_id);
            }
        }
        out
    }

    /// Recomputes any dirty edge routes and returns all visible edges intersecting `viewport`.
    pub fn visible_edges(
        &mut self,
        source: &dyn GraphSource,
        viewport: ViewRect,
    ) -> Vec<CachedEdgeRoute> {
        self.refresh_dirty_routes(source);
        let Some(canvas_rect) = viewport.to_canvas_rect(self.viewport) else {
            return Vec::new();
        };
        let query_rect = canvas_rect
            .expand(32.0 / self.viewport.zoom)
            .unwrap_or(canvas_rect);
        let candidates = self.edge_index.query_rect(query_rect);
        let mut out = Vec::new();
        for edge_id in candidates {
            if let Some(route) = self.routes.get(&edge_id)
                && route.bounds.intersects(query_rect)
            {
                out.push(route.clone());
            }
        }
        out
    }

    /// Returns the topmost visible node containing `view_point`.
    #[must_use]
    pub fn pick_node(&self, source: &dyn GraphSource, view_point: ViewPoint) -> Option<NodeId> {
        let canvas_pt = view_point.to_canvas_point(self.viewport)?;
        let query = CanvasRect::new(canvas_pt, CanvasSize::new(1.0, 1.0));
        let candidates = self.node_index.query_rect(query);
        for &node_id in self.draw_order.iter().rev() {
            if !candidates.contains(&node_id) {
                continue;
            }
            if source.node(node_id).is_some_and(|n| !n.hidden)
                && self
                    .node_rects
                    .get(&node_id)
                    .is_some_and(|r| r.contains_point(canvas_pt))
            {
                return Some(node_id);
            }
        }
        None
    }

    /// Returns the closest port within `radius_px` screen pixels of `view_point`.
    #[must_use]
    pub fn pick_port(
        &self,
        source: &dyn GraphSource,
        view_point: ViewPoint,
        radius_px: f32,
        mut filter: impl FnMut(PortFacts<'_>) -> bool,
    ) -> Option<PortId> {
        if !view_point.is_finite() || !radius_px.is_finite() || radius_px < 0.0 {
            return None;
        }
        let canvas_pt = view_point.to_canvas_point(self.viewport)?;
        let radius_canvas = radius_px / self.viewport.zoom;
        let query = CanvasRect::new(
            CanvasPoint::new(canvas_pt.x - radius_canvas, canvas_pt.y - radius_canvas),
            CanvasSize::new(radius_canvas * 2.0, radius_canvas * 2.0),
        );
        let candidate_nodes = self.node_index.query_rect(query);

        let mut best: Option<(PortId, f32)> = None;
        for node_id in candidate_nodes {
            if source.node(node_id).is_none_or(|n| n.hidden) {
                continue;
            }
            source.for_each_node_port(node_id, &mut |port| {
                if !filter(port) {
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
                    && best.is_none_or(|(best_id, best_dist)| {
                        dist < best_dist || (dist == best_dist && port.id < best_id)
                    })
                {
                    best = Some((port.id, dist));
                }
            });
        }
        best.map(|(id, _)| id)
    }

    /// Returns the closest visible edge within `radius_px` screen pixels of `view_point`.
    pub fn pick_edge(
        &mut self,
        source: &dyn GraphSource,
        view_point: ViewPoint,
        radius_px: f32,
    ) -> Option<EdgeId> {
        if !view_point.is_finite() || !radius_px.is_finite() || radius_px <= 0.0 {
            return None;
        }
        self.refresh_dirty_routes(source);
        let canvas_pt = view_point.to_canvas_point(self.viewport)?;
        let pad_canvas = (radius_px.max(DEFAULT_EDGE_INTERACTION_WIDTH * 0.5)) / self.viewport.zoom;
        let query = CanvasRect::new(
            CanvasPoint::new(canvas_pt.x - pad_canvas, canvas_pt.y - pad_canvas),
            CanvasSize::new(pad_canvas * 2.0, pad_canvas * 2.0),
        );
        let candidates = self.edge_index.query_rect(query);

        let mut best: Option<(EdgeId, f32)> = None;
        for edge_id in candidates {
            let Some(route) = self.routes.get(&edge_id) else {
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
    pub fn nodes_in_rect(&self, source: &dyn GraphSource, rect: CanvasRect) -> Vec<NodeId> {
        let candidates = self.node_index.query_rect(rect);
        candidates
            .into_iter()
            .filter(|&id| {
                source.node(id).is_some_and(|n| !n.hidden)
                    && self.node_rects.get(&id).is_some_and(|r| r.intersects(rect))
            })
            .collect()
    }

    /// Computes union bounds of all visible nodes (or only selected nodes if `only_selected`).
    #[must_use]
    pub fn content_bounds(
        &self,
        source: &dyn GraphSource,
        only_selected: bool,
    ) -> Option<CanvasRect> {
        let mut union: Option<CanvasRect> = None;
        source.for_each_node(&mut |node| {
            if node.hidden {
                return;
            }
            if only_selected && !self.selection.nodes.contains(&node.id) {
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
    pub fn fit_view(
        &mut self,
        source: &dyn GraphSource,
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

    /// Returns a freshly computed route for one edge (even if nodes are currently being dragged with
    /// an ephemeral `drag_offsets` map).
    #[must_use]
    pub fn resolve_edge_with_offset(
        &self,
        source: &dyn GraphSource,
        edge: EdgeFacts<'_>,
        drag_offset: impl Fn(NodeId) -> CanvasPoint,
    ) -> Option<CachedEdgeRoute> {
        let src_port = source.port(edge.from)?;
        let dst_port = source.port(edge.to)?;
        let mut src_anchor = self.port_anchor(source, edge.from)?;
        let mut dst_anchor = self.port_anchor(source, edge.to)?;
        src_anchor.point = src_anchor.point.offset(drag_offset(src_port.node));
        dst_anchor.point = dst_anchor.point.offset(drag_offset(dst_port.node));
        let endpoints = EdgePosition {
            source: src_anchor,
            target: dst_anchor,
        };
        let path = resolve_edge_path(edge.route, endpoints)?;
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

    fn refresh_dirty_routes(&mut self, source: &dyn GraphSource) {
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
            if edge.hidden {
                self.routes.remove(&edge_id);
                self.edge_index.remove(edge_id);
                continue;
            }
            if let Some(route) =
                self.resolve_edge_with_offset(source, edge, |_| CanvasPoint::default())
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

    fn reproject_node_ports(&mut self, node: NodeId, new_bounds: CanvasRect) {
        let Some(port_ids) = self.node_ports.get(&node).cloned() else {
            return;
        };
        for pid in port_ids {
            if let Some(geom) = self.port_geometry.get_mut(&pid) {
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

fn node_rect_from_facts(node: NodeFacts<'_>, size: CanvasSize) -> CanvasRect {
    let origin = normalized_origin(node.origin);
    CanvasRect::new(
        CanvasPoint::new(
            node.pos.x - size.width * origin.0,
            node.pos.y - size.height * origin.1,
        ),
        size,
    )
}

fn rects_close(a: CanvasRect, b: CanvasRect) -> bool {
    (a.origin.x - b.origin.x).abs() < GEOMETRY_EPSILON
        && (a.origin.y - b.origin.y).abs() < GEOMETRY_EPSILON
        && (a.size.width - b.size.width).abs() < GEOMETRY_EPSILON
        && (a.size.height - b.size.height).abs() < GEOMETRY_EPSILON
}
