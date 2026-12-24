use std::collections::BTreeMap;

use rustc_hash::FxHashSet;

use crate::geometry::{CanvasPoint, CanvasRect, CanvasSize, ViewSize, include_canvas_rect};
use crate::ids::{NodeId, PortId};
use crate::interaction::InteractionPresentation;
use crate::model::normalized_origin;
use crate::routing::{EdgeEndpointPosition, HandleBounds, handle_anchor_position};
use crate::store::{GraphSource, NodeFacts};
use crate::viewport::fit_viewport;

use super::{
    CachedPortGeometry, CanvasView, InternalNode, MeasuredPort, MeasurementKind, PortGeometry,
};

pub(super) const MEASURE_GEOMETRY_EPSILON: f32 = 0.25;

#[derive(Default)]
pub(crate) struct GeometryUpdate {
    pub geometry: bool,
    pub ports: bool,
}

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
        let changed = self
            .update_node_geometry(source, node, bounds, ports, kind)
            .geometry;
        self.index_dirty_edges();
        self.refresh_hulls([]);
        changed
    }

    pub(crate) fn update_node_geometry<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        node: NodeId,
        bounds: CanvasRect,
        ports: Option<&[MeasuredPort]>,
        kind: MeasurementKind,
    ) -> GeometryUpdate {
        if self.container_rect_overrides.contains_key(&node)
            || kind == MeasurementKind::PresentationOnly
            || !bounds.is_positive_finite()
        {
            return GeometryUpdate::default();
        }
        let Some(facts) = source.node(node) else {
            return GeometryUpdate::default();
        };
        if self
            .container_fold_override(node)
            .unwrap_or(facts.container_collapsed)
        {
            return GeometryUpdate::default();
        }

        let resolved_size = facts
            .sizing
            .resolve(Some(bounds.size), self.default_node_size);
        let pos = self.resting_override(node).unwrap_or(facts.pos);
        let canonical_rect = rect_at(pos, normalized_origin(facts.origin), resolved_size);
        if !canonical_rect.is_positive_finite()
            || (pos != facts.pos
                && !node_rect_from_facts(&facts, resolved_size).is_positive_finite())
        {
            return GeometryUpdate::default();
        }

        let mut changed = false;
        let (prev_rect, canonical_rect, eff_visible) =
            if let Some(internal) = self.nodes.get_mut(&node) {
                let prev = internal.rect;
                if internal
                    .measured_size()
                    .is_none_or(|size| !sizes_close(size, bounds.size, MEASURE_GEOMETRY_EPSILON))
                {
                    internal.measured_axes = [true; 2];
                    internal.canonical_size = Some(bounds.size);
                }
                internal.sizing = facts.sizing;
                internal.origin = normalized_origin(facts.origin);
                internal.doc_pos = facts.pos;
                internal.pos = pos;
                let rect_changed = !rects_close(prev, canonical_rect, MEASURE_GEOMETRY_EPSILON);
                if rect_changed {
                    internal.rect = canonical_rect;
                    internal.expanded_rect = canonical_rect;
                    changed = true;
                }
                (Some(prev), internal.rect, internal.effectively_visible)
            } else {
                let eff_vis = !facts.hidden;
                self.effectively_visible_nodes += usize::from(eff_vis);
                self.nodes.insert(
                    node,
                    InternalNode {
                        doc_pos: facts.pos,
                        branch: Default::default(),
                        branch_layout: facts.branch_layout,
                        branch_connector: facts.branch_connector,
                        branch_summary: facts.branch_summary.cloned(),
                        pos,
                        rect: canonical_rect,
                        expanded_rect: canonical_rect,
                        measured_axes: [true; 2],
                        canonical_size: Some(bounds.size),
                        sizing: facts.sizing,
                        origin: normalized_origin(facts.origin),
                        z_index: facts.z_index,
                        draw_rank: u64::MAX,
                        branch_parent: facts.branch_parent,
                        sibling_order: facts.sibling_order,
                        branch_side: facts.branch_side,
                        doc_collapsed: facts.collapsed,
                        doc_container_collapsed: facts.container_collapsed,
                        container_block: None,
                        collapsed_member_count: 0,
                        container: facts.container,
                        is_container: facts.is_container,
                        doc_hidden: facts.hidden,
                        in_focus_scope: true,
                        effectively_visible: eff_vis,
                        collapsed_descendant_count: 0,
                        visibility_block: None,
                    },
                );
                changed = true;
                (None, canonical_rect, eff_vis)
            };

        if changed {
            self.hulls.mark(facts.container);
            self.cached_content_bounds = None;
            if eff_visible {
                self.node_index.upsert(node, canonical_rect);
            } else {
                self.node_index.remove(node);
            }
        } else if eff_visible && !self.node_index.contains(node) {
            self.node_index.upsert(node, canonical_rect);
        }

        let mut ports_changed = false;
        if let Some([]) = ports {
            ports_changed = self
                .node_ports
                .get(&node)
                .is_some_and(|ids| !ids.is_empty());
            self.invalidate_node_ports(node);
        } else if let Some(measured_ports) = ports {
            let resolve = |measured: &MeasuredPort| {
                let port = source.port(measured.id).filter(|port| port.node == node)?;
                let handle = HandleBounds {
                    rect: measured.rect_in_node,
                    position: measured.side,
                };
                let anchor = handle_anchor_position(canonical_rect, Some(handle), measured.side)?;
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
                Some((next, graph_side_at_measurement))
            };
            let matches = |prev: &CachedPortGeometry, next: PortGeometry| {
                prev.geometry.node == node
                    && prev.geometry.anchor.position == next.anchor.position
                    && rects_close(prev.geometry.bounds, next.bounds, MEASURE_GEOMETRY_EPSILON)
                    && rects_close(
                        prev.geometry.rect_in_node,
                        next.rect_in_node,
                        MEASURE_GEOMETRY_EPSILON,
                    )
            };
            // Compare the ordered stream of valid reports before allocating replacement storage.
            if !changed {
                let mut ids = self.node_ports.get(&node).into_iter().flatten();
                if measured_ports
                    .iter()
                    .filter_map(resolve)
                    .all(|(next, side)| {
                        ids.next() == Some(&next.id)
                            && self.port_geometry.get(&next.id).is_some_and(|prev| {
                                prev.graph_side_at_measurement == side && matches(prev, next)
                            })
                    })
                    && ids.next().is_none()
                {
                    return GeometryUpdate::default();
                }
            }
            let mut next_port_ids = Vec::with_capacity(measured_ports.len());
            let mut next_set = FxHashSet::default();
            for measured in measured_ports {
                let Some((next, graph_side_at_measurement)) = resolve(measured) else {
                    continue;
                };
                if let Some(prev) = self.port_geometry.get_mut(&measured.id)
                    && matches(prev, next)
                {
                    prev.graph_side_at_measurement = graph_side_at_measurement;
                } else {
                    self.port_index.upsert(measured.id, next.bounds);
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
                    ports_changed = true;
                }
                next_port_ids.push(measured.id);
                next_set.insert(measured.id);
            }
            if let Some(prev_ids) = self.node_ports.insert(node, next_port_ids) {
                for old_pid in prev_ids {
                    if !next_set.contains(&old_pid) {
                        self.port_index.remove(old_pid);
                        self.port_geometry.remove(&old_pid);
                        ports_changed = true;
                    }
                }
            }
        } else if changed {
            if prev_rect.is_some_and(|prev| {
                !sizes_close(prev.size, canonical_rect.size, MEASURE_GEOMETRY_EPSILON)
            }) {
                ports_changed = self
                    .node_ports
                    .get(&node)
                    .is_some_and(|ids| !ids.is_empty());
                self.invalidate_node_ports(node);
            } else {
                self.reproject_node_ports(node, canonical_rect);
            }
        }

        changed |= ports_changed;
        if changed {
            self.touch_scene();
            self.refresh_structural_nodes([node]);
            if !self.synced_indexes {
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
        GeometryUpdate {
            geometry: changed,
            ports: ports_changed,
        }
    }

    /// O(1) lookup for a single node's canonical measured canvas size.
    #[must_use]
    pub fn node_size(&self, node: NodeId) -> Option<CanvasSize> {
        self.nodes.get(&node).and_then(InternalNode::measured_size)
    }

    /// Updates fallback dimensions and refreshes the cached geometry of affected nodes.
    pub fn set_default_node_size(&mut self, size: CanvasSize) -> bool {
        if !size.is_positive_finite() || size == self.default_node_size {
            return false;
        }
        if self.nodes.values().any(|node| {
            !rect_at(
                node.pos,
                node.origin,
                node.sizing.resolve(node.resolved_measurement(size), size),
            )
            .is_positive_finite()
        }) {
            return false;
        }
        self.default_node_size = size;
        self.cached_content_bounds = None;
        self.touch_scene();
        let ids: Vec<_> = self.nodes.keys().copied().collect();
        self.refresh_measurement_geometry(ids, false);
        true
    }

    /// Forget canonical sizes and measured ports after a font, locale or DPI change.
    pub fn invalidate_measurements(&mut self, nodes: impl IntoIterator<Item = NodeId>) {
        self.refresh_measurement_geometry(nodes, true);
    }

    pub fn invalidate_all_measurements(&mut self) {
        let ids: Vec<_> = self.nodes.keys().copied().collect();
        self.invalidate_measurements(ids);
    }

    fn refresh_measurement_geometry(
        &mut self,
        ids: impl IntoIterator<Item = NodeId>,
        invalidate: bool,
    ) {
        let mut changed = Vec::new();
        let fallback = self.default_node_size;
        for id in ids {
            let Some(node) = self.nodes.get(&id) else {
                continue;
            };
            if invalidate && node.canonical_size.is_none() && !self.node_ports.contains_key(&id) {
                continue;
            }
            let measured = if invalidate {
                None
            } else {
                node.resolved_measurement(fallback)
            };
            let expanded = self
                .container_rect_overrides
                .get(&id)
                .copied()
                .unwrap_or_else(|| {
                    rect_at(
                        node.pos,
                        node.origin,
                        node.sizing.resolve(measured, fallback),
                    )
                });
            if !invalidate && node.expanded_rect == expanded {
                continue;
            }
            let rect = if self.is_container_collapsed(id) {
                self.folded_rect(id, expanded)
            } else {
                expanded
            };
            let node = self.nodes.get_mut(&id).unwrap();
            if invalidate {
                node.canonical_size = None;
                node.measured_axes = [false; 2];
            }
            if expanded.is_positive_finite() && rect.is_positive_finite() {
                node.expanded_rect = expanded;
                if node.rect != rect {
                    node.rect = rect;
                    if node.effectively_visible {
                        self.node_index.upsert(id, rect);
                    }
                }
            }
            changed.push(id);
        }
        if changed.is_empty() {
            return;
        }
        if invalidate {
            self.cached_content_bounds = None;
            self.touch_scene();
        }
        self.refresh_hulls(changed.iter().copied());
        self.refresh_structural_nodes(changed.iter().copied());
        for id in changed {
            self.invalidate_node_ports(id);
            self.dirty_edges.extend(
                self.node_route_edges
                    .get(&id)
                    .into_iter()
                    .flatten()
                    .copied(),
            );
        }
        self.index_dirty_edges();
    }

    /// Returns a deterministic map of canonical measured canvas sizes suitable for passing to
    /// `jellyflow-layout`.
    #[must_use]
    pub fn measured_node_sizes(&self) -> BTreeMap<NodeId, CanvasSize> {
        let mut out = BTreeMap::new();
        for (&id, node) in &self.nodes {
            if let Some(size) = node.measured_size() {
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
        let expanded = node_rect_from_facts(&facts, size);
        Some(if facts.container_collapsed {
            self.folded_rect(node, expanded)
        } else {
            expanded
        })
    }

    /// Returns the current rectangle of an effectively visible node, including drag, resize,
    /// and layout-animation geometry. Call [`Self::sync_graph`] before querying a new source.
    #[must_use]
    pub fn effective_node_rect(
        &self,
        node: NodeId,
        presentation: &InteractionPresentation,
    ) -> Option<CanvasRect> {
        let (pos, _, canonical) = self.visible_node_geometry(node)?;
        let rect = if let Some(rect) = presentation
            .group_resize
            .as_ref()
            .and_then(|resize| resize.nodes.get(&node))
        {
            *rect
        } else if let Some(resize) = presentation.resizing_node.filter(|r| r.node == node) {
            resize.rect
        } else if has_visual_override(presentation, node) {
            let (pos, size) = visual_position_size(presentation, node, pos, canonical.size);
            self.visual_rect_at(
                node,
                pos,
                size,
                presentation.folding_containers.contains(&node),
            )?
        } else {
            canonical
        };
        rect.is_finite().then_some(rect)
    }

    pub(crate) fn visual_rect_at(
        &self,
        id: NodeId,
        pos: CanvasPoint,
        size: CanvasSize,
        folding: bool,
    ) -> Option<CanvasRect> {
        let node = self.nodes.get(&id)?;
        let rect = if folding || self.is_container_collapsed(id) {
            CanvasRect::new(
                rect_at(pos, node.origin, node.expanded_rect.size).origin,
                size,
            )
        } else {
            rect_at(pos, node.origin, size)
        };
        rect.is_positive_finite().then_some(rect)
    }

    pub(crate) fn visible_node_geometry(
        &self,
        node: NodeId,
    ) -> Option<(CanvasPoint, (f32, f32), CanvasRect)> {
        self.nodes
            .get(&node)
            .filter(|node| node.effectively_visible)
            .map(|node| (node.pos, node.origin, node.rect))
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

    pub(crate) fn port_geometry_for_rect(
        &self,
        port_id: PortId,
        node: NodeId,
        live_rect: CanvasRect,
    ) -> Option<PortGeometry> {
        let mut geometry = self
            .port_geometry(port_id)
            .filter(|port| port.node == node)?;
        let canonical = self.nodes.get(&node)?.rect;
        if canonical == live_rect {
            return Some(geometry);
        }
        let scale_x = live_rect.size.width / canonical.size.width;
        let scale_y = live_rect.size.height / canonical.size.height;
        let measured = geometry.rect_in_node;
        geometry.rect_in_node = CanvasRect::new(
            CanvasPoint::new(measured.origin.x * scale_x, measured.origin.y * scale_y),
            CanvasSize::new(
                measured.size.width * scale_x,
                measured.size.height * scale_y,
            ),
        );
        let side = geometry.anchor.position;
        geometry.anchor = handle_anchor_position(
            live_rect,
            Some(HandleBounds {
                rect: geometry.rect_in_node,
                position: side,
            }),
            side,
        )?;
        geometry.bounds = geometry.rect_in_node.translated(live_rect.origin)?;
        Some(geometry)
    }

    pub(super) fn invalidate_node_ports(&mut self, node: NodeId) {
        if let Some(port_ids) = self.node_ports.remove(&node) {
            for id in port_ids {
                self.port_index.remove(id);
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
                    self.port_index.upsert(*pid, geom.bounds);
                } else {
                    self.port_index.remove(*pid);
                    self.port_geometry.remove(pid);
                }
            }
        }
    }

    /// Sets world-space bounds for host-painted content in the current document.
    /// Returns whether the bounds changed. Invalid rectangles are rejected.
    pub fn set_extra_content_bounds(&mut self, bounds: Option<CanvasRect>) -> bool {
        if bounds.is_some_and(|rect| !rect.is_positive_finite())
            || self.extra_content_bounds == bounds
        {
            return false;
        }
        self.extra_content_bounds = bounds;
        self.touch_scene();
        true
    }

    #[must_use]
    pub const fn extra_content_bounds(&self) -> Option<CanvasRect> {
        self.extra_content_bounds
    }

    /// Computes union bounds of all effectively visible nodes and host content (cached in `O(1)` when `only_selected`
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
        self.all_node_bounds()
    }

    pub(crate) fn active_hull<'a>(
        &'a self,
        id: NodeId,
        hulls: Option<&'a super::FrameHulls>,
    ) -> Option<&'a crate::RoundedHull> {
        hulls.map_or_else(|| self.container_hull(id), |live| live.get(id))
    }

    pub(crate) fn active_bounds(
        &self,
        id: NodeId,
        hulls: Option<&super::FrameHulls>,
        fallback: CanvasRect,
    ) -> CanvasRect {
        let Some(hull) = self.active_hull(id, hulls) else {
            return fallback;
        };
        if self.hulls.is_projected_only(id, self.is_projected_view()) {
            fallback.union(hull.bounds()).unwrap_or(fallback)
        } else {
            hull.bounds()
        }
    }

    pub(crate) fn motion_content_bounds(
        &self,
        presentation: &InteractionPresentation,
    ) -> Option<CanvasRect> {
        self.hulls.motion.with(|(nodes, hulls)| {
            nodes.clear();
            nodes.extend(
                visual_node_ids(presentation)
                    .map(|id| (id, self.effective_node_rect(id, presentation))),
            );
            self.frame_hulls_into(nodes, hulls);
            let mut bounds = self.extra_content_bounds;
            for &id in &self.draw_order {
                if let Some(rect) = self.effective_node_rect(id, presentation) {
                    include_canvas_rect(&mut bounds, self.active_bounds(id, Some(hulls), rect));
                }
            }
            hulls.resting_release();
            bounds
        })
    }

    fn all_node_bounds(&self) -> Option<CanvasRect> {
        if let Some(cached) = self.cached_content_bounds {
            return cached;
        }
        let mut union = self.extra_content_bounds;
        for (&id, internal) in &self.nodes {
            if internal.effectively_visible {
                include_canvas_rect(&mut union, self.active_bounds(id, None, internal.rect));
            }
        }
        union
    }

    /// Refreshes and caches the full content bounds.
    pub fn ensure_content_bounds_cached(&mut self) -> Option<CanvasRect> {
        let union = self.all_node_bounds();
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
        self.set_viewport(next);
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
        self.set_viewport(next);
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
                include_canvas_rect(&mut union, self.active_bounds(id, None, rect));
            }
        }
        union
    }
}

pub(super) fn node_rect_from_facts(node: &NodeFacts<'_>, size: CanvasSize) -> CanvasRect {
    rect_at(node.pos, normalized_origin(node.origin), size)
}

pub(super) use crate::model::node_bounds as rect_at;

pub(crate) fn visual_node_ids(
    presentation: &InteractionPresentation,
) -> impl Iterator<Item = NodeId> + '_ {
    presentation
        .dragging_nodes
        .iter()
        .copied()
        .chain(presentation.resizing_node.map(|resize| resize.node))
        .chain(
            presentation
                .group_resize
                .iter()
                .flat_map(|resize| resize.nodes.keys().copied()),
        )
        .chain(presentation.node_visual_overrides.keys().copied())
        .chain(presentation.node_size_overrides.keys().copied())
}

pub(crate) fn has_visual_override(presentation: &InteractionPresentation, node: NodeId) -> bool {
    presentation.dragging_nodes.contains(&node)
        || presentation
            .group_resize
            .as_ref()
            .is_some_and(|resize| resize.nodes.contains_key(&node))
        || presentation
            .resizing_node
            .is_some_and(|resize| resize.node == node)
        || presentation.node_visual_overrides.contains_key(&node)
        || presentation.node_size_overrides.contains_key(&node)
}

pub(crate) fn visual_position_size(
    presentation: &InteractionPresentation,
    node: NodeId,
    canonical_pos: CanvasPoint,
    canonical_size: CanvasSize,
) -> (CanvasPoint, CanvasSize) {
    let pos = if presentation.dragging_nodes.contains(&node) {
        presentation
            .node_visual_overrides
            .get(&node)
            .copied()
            .unwrap_or_else(|| canonical_pos.offset(presentation.drag_delta))
    } else {
        presentation
            .node_visual_overrides
            .get(&node)
            .copied()
            .unwrap_or(canonical_pos)
    };
    let size = presentation
        .node_size_overrides
        .get(&node)
        .copied()
        .unwrap_or(canonical_size);
    (pos, size)
}

fn rects_close(a: CanvasRect, b: CanvasRect, eps: f32) -> bool {
    (a.origin.x - b.origin.x).abs() < eps
        && (a.origin.y - b.origin.y).abs() < eps
        && sizes_close(a.size, b.size, eps)
}

pub(super) fn sizes_close(a: CanvasSize, b: CanvasSize, eps: f32) -> bool {
    (a.width - b.width).abs() < eps && (a.height - b.height).abs() < eps
}
