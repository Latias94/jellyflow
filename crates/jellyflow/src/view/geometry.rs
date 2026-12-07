use std::collections::BTreeMap;

use rustc_hash::FxHashSet;

use crate::geometry::{CanvasPoint, CanvasRect, CanvasSize, ViewSize, include_canvas_rect};
use crate::ids::{NodeId, PortId};
use crate::model::normalized_origin;
use crate::routing::{EdgeEndpointPosition, HandleBounds, handle_anchor_position};
use crate::store::{GraphSource, NodeFacts};
use crate::viewport::fit_viewport;

use super::{
    CachedPortGeometry, CanvasView, InternalNode, MeasuredPort, MeasurementKind, PortGeometry,
};

pub(super) const MEASURE_GEOMETRY_EPSILON: f32 = 0.25;

impl CanvasView {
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

    pub(super) fn invalidate_node_ports(&mut self, node: NodeId) {
        if let Some(port_ids) = self.node_ports.remove(&node) {
            for id in port_ids {
                self.port_geometry.remove(&id);
            }
        }
    }

    pub(super) fn reproject_node_ports(&mut self, node: NodeId, new_bounds: CanvasRect) {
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

    pub(super) fn visible_node_bounds<S: GraphSource + ?Sized>(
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
}

pub(super) fn node_rect_from_facts(node: &NodeFacts<'_>, size: CanvasSize) -> CanvasRect {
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

pub(super) fn sizes_close(a: CanvasSize, b: CanvasSize, eps: f32) -> bool {
    (a.width - b.width).abs() < eps && (a.height - b.height).abs() < eps
}
