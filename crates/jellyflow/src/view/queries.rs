use rustc_hash::FxHashSet;

use crate::geometry::{CanvasPoint, CanvasRect, CanvasSize, ViewPoint, ViewRect};
use crate::ids::{EdgeId, NodeId, PortId};
use crate::interaction::InteractionPresentation;
use crate::policy::GraphPolicy;
use crate::routing::{EdgeEndpointPosition, FlattenedEdgePath, handle_anchor_position};
use crate::scene::CanvasHitTarget;
use crate::store::{GraphSource, PortFacts};
use crate::viewport::ViewportTransform;

use super::{
    CachedEdgeRoute, CanvasView, InternalNode, LiveEdgeRoutes, LiveNodeRects, has_visual_override,
    visual_node_ids,
};

const PORT_OVERHANG_MARGIN_CANVAS: f32 = 24.0;

impl CanvasView {
    /// Tests exact viewport coverage by effectively visible nodes without overscan or allocation.
    #[must_use]
    pub fn has_visible_nodes(&self, viewport: ViewRect) -> bool {
        self.has_visible_nodes_where(viewport, self.viewport, |_| true)
    }

    /// Tests whether any node is visible within the canvas's current fold and focus scope.
    #[must_use]
    pub const fn has_effectively_visible_nodes(&self) -> bool {
        self.effectively_visible_nodes != 0
    }

    /// Returns whether the canvas has visible content entirely outside `viewport`.
    #[must_use]
    pub fn is_content_offscreen(&self, viewport: ViewRect) -> bool {
        self.has_effectively_visible_nodes() && !self.has_visible_nodes(viewport)
    }

    pub(crate) fn has_visible_nodes_where(
        &self,
        viewport: ViewRect,
        transform: ViewportTransform,
        mut include: impl FnMut(NodeId) -> bool,
    ) -> bool {
        viewport.to_canvas_rect(transform).is_some_and(|bounds| {
            self.node_index.any_in_rect(bounds, |id| {
                include(id)
                    && self.nodes.get(&id).is_some_and(|node| {
                        node.effectively_visible && has_positive_intersection(node.rect, bounds)
                    })
            }) || self.hulls.index.any_in_rect(bounds, |id| {
                include(id)
                    && self
                        .container_hull(id)
                        .is_some_and(|h| has_positive_intersection(h.bounds(), bounds))
            })
        })
    }

    pub(crate) fn live_rects_visible(
        &self,
        viewport: ViewRect,
        transform: ViewportTransform,
        rects: impl Iterator<Item = (NodeId, Option<CanvasRect>)>,
    ) -> bool {
        let Some(bounds) = viewport.to_canvas_rect(transform) else {
            return false;
        };
        self.visibility_scratch.with(|(nodes, hulls)| {
            nodes.clear();
            nodes.extend(rects);
            self.frame_hulls_into(nodes, hulls);
            let mut visible = false;
            self.visit_hull_candidates(bounds, Some(hulls), |id| {
                visible |= hulls
                    .get(id)
                    .is_some_and(|h| has_positive_intersection(h.bounds(), bounds));
            });
            hulls.resting_release();
            visible
                || nodes
                    .values()
                    .flatten()
                    .any(|r| has_positive_intersection(*r, bounds))
                || self.node_index.any_in_rect(bounds, |id| {
                    !nodes.contains_key(&id)
                        && self.nodes.get(&id).is_some_and(|n| {
                            n.effectively_visible && has_positive_intersection(n.rect, bounds)
                        })
                })
        })
    }

    /// Tests live drag, resize, and animation coverage without allocating after warm-up.
    #[must_use]
    pub fn has_live_visible_nodes(
        &self,
        viewport: ViewRect,
        transform: ViewportTransform,
        presentation: &InteractionPresentation,
    ) -> bool {
        if self.has_container_hulls() && visual_node_ids(presentation).next().is_some() {
            let nodes = visual_node_ids(presentation)
                .map(|id| (id, self.effective_node_rect(id, presentation)));
            return self.live_rects_visible(viewport, transform, nodes);
        }
        self.has_visible_nodes_where(viewport, transform, |id| {
            !has_visual_override(presentation, id)
        }) || viewport.to_canvas_rect(transform).is_some_and(|bounds| {
            visual_node_ids(presentation).any(|id| {
                self.effective_node_rect(id, presentation)
                    .is_some_and(|rect| has_positive_intersection(rect, bounds))
            })
        })
    }

    pub(crate) fn live_node_overrides(
        &self,
        presentation: &InteractionPresentation,
    ) -> LiveNodeRects {
        visual_node_ids(presentation)
            .map(|id| (id, self.effective_node_rect(id, presentation)))
            .collect()
    }

    /// Returns effectively visible node IDs intersecting `viewport` (expanded by `overscan_px`),
    /// sorted in `draw_order` (back to front) in `O(k log k)` over spatially visible candidates.
    #[must_use]
    pub fn visible_nodes<S: GraphSource + ?Sized>(
        &self,
        _source: &S,
        viewport: ViewRect,
        overscan_px: f32,
    ) -> Vec<NodeId> {
        let mut out = Vec::new();
        self.visible_nodes_into(viewport, overscan_px, &mut out);
        out
    }
    pub(crate) fn visible_nodes_into(
        &self,
        viewport: ViewRect,
        overscan_px: f32,
        out: &mut Vec<NodeId>,
    ) {
        out.clear();
        let Some(canvas_rect) = viewport.to_canvas_rect(self.viewport) else {
            return;
        };
        let query_rect = canvas_rect
            .expand((overscan_px.max(0.0)) / self.viewport.zoom)
            .unwrap_or(canvas_rect);
        self.node_query.with(|scratch| {
            out.extend(
                self.node_index
                    .query_rect_into_with_scratch(query_rect, scratch)
                    .iter()
                    .copied()
                    .filter(|&node_id| {
                        self.nodes
                            .get(&node_id)
                            .is_some_and(|n| n.effectively_visible && n.rect.intersects(query_rect))
                    }),
            )
        });
        self.sort_nodes_for_paint(out);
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

        if self.hulls.options.contains_key(&container) {
            return out;
        }
        // Spatial members (higher z_index whose center lies inside container rect).
        self.node_query.with(|scratch| {
            for &id in self
                .node_index
                .query_rect_into_with_scratch(container_rect, scratch)
            {
                if id == container || !seen.insert(id) {
                    continue;
                }
                let Some(internal) = self.nodes.get(&id) else {
                    continue;
                };
                if !internal.effectively_visible
                    || internal.container.is_some_and(|owner| owner != container)
                    || internal.z_index <= container_facts.z_index
                {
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
        });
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
        let Some(query_rect) = self.resolve_viewport_edges(source, viewport) else {
            return Vec::new();
        };
        let mut ids: Vec<EdgeId> = self
            .edge_index
            .query_rect_into_with_scratch(query_rect, &mut self.edge_scratch)
            .iter()
            .copied()
            .filter(|eid| {
                self.routes
                    .get(eid)
                    .is_some_and(|r| r.bounds.intersects(query_rect))
            })
            .collect();
        if let Some(active_nodes) = extra_active_nodes
            && !active_nodes.is_empty()
        {
            // Include active effective endpoints even when the resting route is culled or
            // cannot be built. Phase B resolves the live path from the new geometry.
            let active = self.incident_route_ids(active_nodes.iter().copied());
            self.resolve_dirty_edge_ids(source, active.iter().copied());
            ids.extend(active);
        }
        ids.sort_unstable();
        ids.dedup();
        ids
    }

    pub(crate) fn resolve_viewport_edges<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        viewport: ViewRect,
    ) -> Option<CanvasRect> {
        let canvas_rect = viewport.to_canvas_rect(self.viewport)?;
        let query_rect = canvas_rect
            .expand(32.0 / self.viewport.zoom)
            .unwrap_or(canvas_rect);
        self.resolve_dirty_edges_in_rect(source, query_rect);
        if !self.selection.edges.is_empty() {
            let mut scratch = std::mem::take(&mut self.edge_scratch);
            scratch.keys.clear();
            scratch.keys.extend(self.selection.edges.iter().copied());
            self.resolve_dirty_edge_ids(source, scratch.keys.iter().copied());
            self.edge_scratch = scratch;
        }
        Some(query_rect)
    }

    pub(crate) fn indexed_edge_ids_into(&self, bounds: CanvasRect, out: &mut Vec<EdgeId>) {
        self.edge_query.with(|scratch| {
            out.clear();
            out.extend_from_slice(
                self.edge_index
                    .query_rect_into_with_scratch(bounds, scratch),
            );
        });
    }

    /// The complete resting edge projection, with separate namespaces for stored and derived paths.
    pub fn visible_view_edge_ids<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        viewport: ViewRect,
    ) -> Vec<crate::ViewEdgeId> {
        use crate::ViewEdgeId;
        let mut ids: Vec<_> = self
            .visible_edge_ids(source, viewport, None)
            .into_iter()
            .map(ViewEdgeId::Authored)
            .collect();
        if self.derived_route().is_some()
            && let Some(bounds) = viewport.to_canvas_rect(self.viewport)
        {
            let query = bounds.expand(32.0 / self.viewport.zoom).unwrap_or(bounds);
            ids.extend(
                self.structural_candidates(query, None)
                    .into_iter()
                    .map(ViewEdgeId::Structural),
            );
        }
        ids
    }

    /// Recomputes any dirty edge routes and returns references to all visible edges in `viewport`.
    pub fn visible_edges<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        viewport: ViewRect,
    ) -> Vec<&CachedEdgeRoute> {
        let ids = self.visible_edge_ids(source, viewport, None);
        ids.into_iter()
            .filter_map(|id| self.routes.get(&id).map(AsRef::as_ref))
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

    pub(crate) fn is_projected_only_hull(&self, id: NodeId) -> bool {
        self.hulls.is_projected_only(id, self.is_projected_view())
    }

    pub(crate) fn container_hit_contains(
        &self,
        id: NodeId,
        rect: CanvasRect,
        hulls: Option<&super::FrameHulls>,
        pt: CanvasPoint,
        min_size: f32,
    ) -> bool {
        match self.active_hull(id, hulls) {
            Some(hull) if self.hulls.is_projected_only(id, self.is_projected_view()) => {
                hull.contains_point(pt) || node_hit_contains(rect, pt, min_size)
            }
            Some(hull) => hull.contains_point(pt),
            None => node_hit_contains(rect, pt, min_size),
        }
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
        self.node_query.with(|scratch| {
            self.node_index.query_rect_into_with_scratch(query, scratch);
            if self.has_container_hulls() {
                self.hull_query.with(|hulls| {
                    for &id in self.hulls.index.query_rect_into_with_scratch(query, hulls) {
                        scratch.push_unique(id);
                    }
                });
            }
            scratch
                .keys
                .iter()
                .copied()
                .filter(|&node_id| {
                    self.nodes.get(&node_id).is_some_and(|n| {
                        n.effectively_visible
                            && pred(n)
                            && self
                                .container_hit_contains(node_id, n.rect, None, canvas_pt, min_size)
                    })
                })
                .max_by_key(|id| {
                    let n = &self.nodes[id];
                    (n.z_index, n.draw_rank, *id)
                })
        })
    }

    pub(crate) fn pick_live_node(
        &self,
        view_point: ViewPoint,
        min_size_px: Option<f32>,
        overrides: &LiveNodeRects,
        dragging: &FxHashSet<NodeId>,
        hulls: &super::FrameHulls,
        foreground: Option<bool>,
    ) -> Option<NodeId> {
        let point = view_point.to_canvas_point(self.viewport)?;
        let min_size = min_size_px
            .filter(|size| size.is_finite())
            .unwrap_or(0.0)
            .max(0.0)
            / self.viewport.zoom;
        let query = CanvasRect::new(point, CanvasSize::default()).expand(min_size * 0.5)?;
        let mut best = None;
        let mut consider = |id, node: &InternalNode, rect| {
            if node.effectively_visible
                && foreground.is_none_or(|fg| fg == (node.z_index >= 0))
                && self.container_hit_contains(id, rect, Some(hulls), point, min_size)
            {
                let rank = (
                    node.z_index >= 0,
                    node.z_index >= 0 && dragging.contains(&id),
                    node.z_index,
                    node.draw_rank,
                    id,
                );
                if best.is_none_or(|previous| rank > previous) {
                    best = Some(rank);
                }
            }
        };
        let _ = self.node_index.any_in_rect(query, |id| {
            if !overrides.contains_key(&id)
                && let Some(node) = self.nodes.get(&id)
            {
                consider(id, node, node.rect);
            }
            false
        });
        for (&id, &rect) in overrides {
            if let (Some(rect), Some(node)) = (rect, self.nodes.get(&id)) {
                consider(id, node, rect);
            }
        }
        self.visit_hull_candidates(query, Some(hulls), |id| {
            if !overrides.contains_key(&id)
                && let Some(node) = self.nodes.get(&id)
            {
                consider(id, node, node.rect);
            }
        });
        best.map(|(_, _, _, _, id)| id)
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
        if let Some(port) = self.nearest_port(source, point, port_radius_px, filter) {
            CanvasHitTarget::Port(port)
        } else if let Some(node) = self.pick_foreground_node(source, point) {
            CanvasHitTarget::ForegroundNode(node)
        } else if let Some(edge) = point
            .to_canvas_point(self.viewport)
            .and_then(|p| self.pick_live_view_edge(source, p, edge_radius_px, None, None))
        {
            match edge {
                crate::ViewEdgeId::Authored(id) => CanvasHitTarget::Edge(id),
                crate::ViewEdgeId::Structural(id) => CanvasHitTarget::StructuralBranch(id),
            }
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
        let mut hits = Vec::new();
        self.visit_nearby_ports(source, view_point, radius_px, None, |port, dist| {
            if filter(&port) {
                hits.push((port.id, dist));
            }
        });
        hits.sort_unstable_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
        hits
    }

    pub fn nearest_port<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        point: ViewPoint,
        radius: f32,
        filter: impl FnMut(&PortFacts<'_>) -> bool,
    ) -> Option<PortId> {
        self.nearest_compatible_port(source, point, radius, None, filter)
    }
    pub fn nearest_compatible_port<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        point: ViewPoint,
        radius: f32,
        overrides: Option<&LiveNodeRects>,
        mut filter: impl FnMut(&PortFacts<'_>) -> bool,
    ) -> Option<PortId> {
        self.nearest_port_by_distance(source, point, radius, overrides, |p, _| filter(p))
    }
    pub(crate) fn nearest_port_by_distance<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        point: ViewPoint,
        radius: f32,
        overrides: Option<&LiveNodeRects>,
        mut filter: impl FnMut(&PortFacts<'_>, f32) -> bool,
    ) -> Option<PortId> {
        let mut best = None;
        self.visit_nearby_ports(source, point, radius, overrides, |port, dist| {
            if best.is_none_or(|(d, id)| dist.total_cmp(&d).then(port.id.cmp(&id)).is_lt())
                && filter(&port, dist)
            {
                best = Some((dist, port.id))
            }
        });
        best.map(|(_, id)| id)
    }

    fn visit_nearby_ports<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        point: ViewPoint,
        radius_px: f32,
        overrides: Option<&LiveNodeRects>,
        mut visit: impl FnMut(PortFacts<'_>, f32),
    ) {
        if !radius_px.is_finite() || radius_px < 0.0 {
            return;
        }
        let Some(canvas_point) = point.to_canvas_point(self.viewport) else {
            return;
        };
        let hit_radius_px = self.min_measured_port_hit_size.unwrap_or_default() * 0.5;
        let radius =
            radius_px.max(hit_radius_px) / self.viewport.zoom + PORT_OVERHANG_MARGIN_CANVAS;
        let Some(query) = CanvasRect::new(canvas_point, CanvasSize::default()).expand(radius)
        else {
            return;
        };
        if !source.index_capabilities().node_ports {
            self.live_scratch.with(|scratch| {
                let owners = &mut scratch.port_owners;
                owners.clear();
                self.node_query.with(|nodes| {
                    owners.extend(
                        self.node_index
                            .query_rect_into_with_scratch(query, nodes)
                            .iter()
                            .copied(),
                    );
                });
                self.port_query.with(|ports| {
                    owners.extend(
                        self.port_index
                            .query_rect_into_with_scratch(query, ports)
                            .iter()
                            .filter_map(|&id| self.port_geometry(id).map(|g| g.node)),
                    );
                });
                if let Some(live) = overrides {
                    owners.extend(live.keys().copied());
                }
                source.for_each_port(&mut |port| {
                    if owners.contains(&port.node)
                        && self.is_node_effectively_visible(port.node)
                        && let Some(dist) =
                            self.port_hit_distance(&port, canvas_point, point, radius_px, overrides)
                    {
                        visit(port, dist);
                    }
                });
            });
            return;
        }
        let mut visit_node = |id| {
            source.visit_node_ports(id, &mut |port| {
                if let Some(dist) =
                    self.port_hit_distance(&port, canvas_point, point, radius_px, overrides)
                {
                    visit(port, dist);
                }
            });
        };
        self.node_query.with(|scratch| {
            self.node_index.query_rect_into_with_scratch(query, scratch);
            self.port_query.with(|ports| {
                for &pid in self.port_index.query_rect_into_with_scratch(query, ports) {
                    if let Some(g) = self.port_geometry(pid) {
                        scratch.push_unique(g.node);
                    }
                }
            });
            for &id in &scratch.keys {
                if self.is_node_effectively_visible(id)
                    && overrides.is_none_or(|items| !items.contains_key(&id))
                {
                    visit_node(id);
                }
            }
        });
        if let Some(overrides) = overrides {
            for (&id, rect) in overrides {
                if rect.is_some() {
                    visit_node(id);
                }
            }
        }
    }

    pub(crate) fn port_hit_distance(
        &self,
        port: &PortFacts<'_>,
        canvas_point: CanvasPoint,
        point: ViewPoint,
        radius_px: f32,
        overrides: Option<&LiveNodeRects>,
    ) -> Option<f32> {
        let (anchor, measured_bounds) = self.port_hit_geometry(port, overrides)?;
        let dist = self
            .viewport
            .screen_point_for_canvas(anchor.point)?
            .distance_to(point);
        let min_hit_size = self.min_measured_port_hit_size.or(overrides.map(|_| 0.0));
        (dist <= radius_px
            || measured_bounds
                .zip(min_hit_size)
                .is_some_and(|(rect, min)| {
                    node_hit_contains(rect, canvas_point, min / self.viewport.zoom)
                }))
        .then_some(dist)
    }

    fn port_hit_geometry(
        &self,
        port: &PortFacts<'_>,
        overrides: Option<&LiveNodeRects>,
    ) -> Option<(EdgeEndpointPosition, Option<CanvasRect>)> {
        let (node_rect, geometry) =
            if let Some(rect) = overrides.and_then(|items| items.get(&port.node)) {
                let rect = (*rect)?;
                (rect, self.port_geometry_for_rect(port.id, port.node, rect))
            } else {
                (
                    self.nodes.get(&port.node)?.rect,
                    self.port_geometry(port.id),
                )
            };
        if let Some(measured) = geometry {
            return Some((measured.anchor, Some(measured.bounds)));
        }
        Some((
            handle_anchor_position(node_rect, None, port.resolved_side())?,
            None,
        ))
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
        self.nearest_port(source, view_point, radius_px, filter)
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
        let point = view_point.to_canvas_point(self.viewport)?;
        self.resolve_dirty_edges_in_rect(source, self.edge_pick_rect(point, radius_px));
        self.pick_edge_in_canvas(source, point, radius_px, None, true, |_| true)
            .map(|(id, _)| id)
    }

    /// Pick an authored edge or a derived branch using the same distances as the hit plan.
    pub fn pick_view_edge<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        point: ViewPoint,
        radius_px: f32,
    ) -> Option<crate::ViewEdgeId> {
        if !radius_px.is_finite() || radius_px <= 0.0 {
            return None;
        }
        let point = point.to_canvas_point(self.viewport)?;
        self.resolve_dirty_edges_in_rect(source, self.edge_pick_rect(point, radius_px));
        self.pick_live_view_edge(source, point, radius_px, None, None)
    }

    pub(crate) fn pick_live_view_edge<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        point: CanvasPoint,
        radius: f32,
        edges: Option<&LiveEdgeRoutes>,
        branches: Option<&super::LiveStructuralRoutes>,
    ) -> Option<crate::ViewEdgeId> {
        let authored = self.pick_edge_in_canvas(source, point, radius, edges, true, |_| true);
        if self.derived_route().is_none() || radius <= 0.0 || !radius.is_finite() {
            return authored.map(|(id, _)| crate::ViewEdgeId::Authored(id));
        }
        let mut best = authored.map(|(id, distance)| (crate::ViewEdgeId::Authored(id), distance));
        let pad = radius.max(crate::DEFAULT_EDGE_INTERACTION_WIDTH * 0.5) / self.viewport.zoom;
        let rect = CanvasRect::new(
            point - CanvasPoint::new(pad, pad),
            CanvasSize::new(2.0 * pad, 2.0 * pad),
        );
        self.visit_structural_candidates(rect, branches, |id| {
            if let Some(route) = branches
                .and_then(|b| b.get(&id))
                .map_or_else(|| self.structural_route(id), Option::as_ref)
                && !route.underline_end.is_some_and(|end| {
                    let near = route.endpoints.target.point;
                    (near.x.min(end.x)..=near.x.max(end.x)).contains(&point.x)
                        && (point.y - near.y).abs() <= pad
                })
                && let Ok(Some(distance)) = route.curves.distance(&route.flattened, point, pad)
                && distance <= pad
                && best.is_none_or(|(_, d)| distance < d)
            {
                best = Some((crate::ViewEdgeId::Structural(id), distance));
            }
        });
        best.map(|(id, _)| id)
    }
    pub(crate) fn visit_crossed_branches(
        &self,
        a: CanvasPoint,
        b: CanvasPoint,
        live: Option<&super::LiveStructuralRoutes>,
        mut visit: impl FnMut(NodeId),
    ) {
        let Some(rect) = CanvasRect::from_points(a, b).and_then(|r| r.expand(2.0)) else {
            return;
        };
        self.visit_structural_candidates(rect, live, |id| {
            if live
                .and_then(|routes| routes.get(&id))
                .map_or_else(|| self.structural_route(id), Option::as_ref)
                .is_some_and(|r| {
                    r.curves.intersects(&r.flattened, rect, |s| {
                        segments_intersect(a, b, s.from, s.to)
                    })
                })
            {
                visit(id);
            }
        });
    }

    fn edge_pick_rect(&self, point: CanvasPoint, radius_px: f32) -> CanvasRect {
        let pad = radius_px.max(self.max_edge_interaction_width * 0.5) / self.viewport.zoom;
        CanvasRect::new(
            CanvasPoint::new(point.x - pad, point.y - pad),
            CanvasSize::new(pad * 2.0, pad * 2.0),
        )
    }

    pub(crate) fn pick_edge_in_canvas<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        canvas_pt: CanvasPoint,
        radius_px: f32,
        overrides: Option<&LiveEdgeRoutes>,
        allow_proxied: bool,
        mut include: impl FnMut(EdgeId) -> bool,
    ) -> Option<(EdgeId, f32)> {
        if !canvas_pt.is_finite()
            || !self.viewport.is_valid()
            || !radius_px.is_finite()
            || radius_px <= 0.0
        {
            return None;
        }
        let query = self.edge_pick_rect(canvas_pt, radius_px);
        let mut best: Option<(EdgeId, f32)> = None;
        self.visit_edge_routes(source, query, overrides, |edge_id, route| {
            if (!allow_proxied && route.proxied) || !include(edge_id) {
                return;
            }
            let hit_radius_canvas =
                (route.interaction_width.max(radius_px * 2.0) * 0.5) / self.viewport.zoom;
            if !hit_radius_canvas.is_finite() || hit_radius_canvas <= 0.0 {
                return;
            }
            // Zero-allocation hit test directly against pre-flattened segments!
            if let Ok(Some(dist)) =
                route
                    .curves
                    .distance(&route.flattened, canvas_pt, hit_radius_canvas)
                && dist <= hit_radius_canvas
                && best.is_none_or(|(best_id, best_dist)| {
                    dist < best_dist || (dist == best_dist && edge_id < best_id)
                })
            {
                best = Some((edge_id, dist));
            }
        });
        best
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
        subject_nodes: &[NodeId],
        overrides: Option<&LiveEdgeRoutes>,
    ) -> Option<EdgeId> {
        let excluded = |node| excluded_nodes.contains(&node) || subject_nodes.contains(&node);
        self.pick_edge_in_canvas(source, canvas_pt, radius_px, overrides, false, |edge| {
            source.edge(edge).is_some_and(|edge| {
                !edge.hidden && !excluded(edge.source) && !excluded(edge.target)
            })
        })
        .map(|(id, _)| id)
    }

    /// Returns all visible non-proxied edges whose flattened curve intersects the canvas segment
    /// `a -> b` (used by the Knife / Edge-Cut gesture).
    pub fn edges_crossing_segment<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        a: CanvasPoint,
        b: CanvasPoint,
    ) -> Vec<EdgeId> {
        self.live_edges_crossing_segment(source, a, b, None)
    }

    pub(crate) fn live_edges_crossing_segment<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        a: CanvasPoint,
        b: CanvasPoint,
        overrides: Option<&LiveEdgeRoutes>,
    ) -> Vec<EdgeId> {
        let mut crossed = Vec::new();
        self.visit_crossed_edges(source, a, b, overrides, |id| crossed.push(id));
        crossed.sort_unstable();
        crossed
    }

    pub(crate) fn visit_crossed_edges<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        a: CanvasPoint,
        b: CanvasPoint,
        overrides: Option<&LiveEdgeRoutes>,
        mut visit: impl FnMut(EdgeId),
    ) {
        let Some(query) = CanvasRect::from_points(a, b).and_then(|r| r.expand(2.)) else {
            return;
        };
        if overrides.is_none() {
            self.resolve_dirty_edges_in_rect(source, query);
        }
        self.visit_edge_routes(source, query, overrides, |edge, route| {
            if !route.proxied
                && route.curves.intersects(&route.flattened, query, |s| {
                    segments_intersect(a, b, s.from, s.to)
                })
            {
                visit(edge);
            }
        });
    }

    fn visit_edge_routes<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        query: CanvasRect,
        overrides: Option<&LiveEdgeRoutes>,
        mut visit: impl FnMut(EdgeId, &CachedEdgeRoute),
    ) {
        let masked = |edge| overrides.is_some_and(|routes| routes.contains_key(&edge));
        // Immutable hit plans can run before the next mutable query. Pending
        // measurements supersede their old cells, and live overrides win over both.
        let pending = &self.dirty_edges.pending;
        self.edge_query.with(|scratch| {
            let indexed = self
                .edge_index
                .query_rect_into_with_scratch(query, scratch)
                .iter()
                .copied()
                .filter(|id| {
                    !pending.contains(id)
                        && self
                            .dirty_edges
                            .bounds
                            .get(id)
                            .is_none_or(|b| b.intersects(query))
                });
            for edge in indexed.chain(pending.union(&self.unbounded_dirty_edges).copied()) {
                if masked(edge) {
                    continue;
                }
                let temporary;
                let route = if let Some(route) = self.edge_route(edge) {
                    Some(route)
                } else {
                    temporary = source.edge(edge).and_then(|facts| {
                        self.resolve_edge_with_route(source, &facts, facts.route)
                    });
                    temporary.as_ref()
                };
                if let Some(route) = route.filter(|route| route.bounds.intersects(query)) {
                    visit(edge, route);
                }
            }
        });
        let Some(overrides) = overrides else { return };
        if let Some(deferred) = &overrides.deferred {
            for (&edge, candidate) in &deferred.candidates {
                if !candidate.bounds.intersects(query) {
                    continue;
                }
                let route = candidate.route.get_or_init(|| {
                    let facts = source.edge(edge)?;
                    self.scene_edge_route_with_fan(
                        source,
                        &facts,
                        &deferred.presentation,
                        candidate.fan,
                    )
                    .map(|route| route.into_owned())
                });
                if let Some(route) = route.as_ref().filter(|r| r.bounds.intersects(query)) {
                    visit(edge, route);
                }
            }
        }
        for (&edge, route) in &overrides.ready {
            if let Some(route) = route
                .as_ref()
                .filter(|route| route.bounds.intersects(query))
            {
                visit(edge, route);
            }
        }
    }

    pub(crate) fn has_container_hulls(&self) -> bool {
        self.hulls.has_any(self.is_projected_view())
    }

    pub(crate) fn hull_crosses_region(
        &self,
        hull: &crate::RoundedHull,
        region: &[CanvasPoint],
    ) -> bool {
        let Some(mut options) =
            crate::routing::EdgeFlattenOptions::new(0.1).for_zoom(self.viewport.zoom)
        else {
            return false;
        };
        options.max_segments = options
            .max_segments
            .max(hull.vertices().len().saturating_mul(8));
        self.live_scratch.with(|scratch| {
            let segments = &mut scratch.hull_segments;
            crate::routing::flatten_commands_into(hull.path(), options, segments).is_ok()
                && region
                    .iter()
                    .zip(region.iter().cycle().skip(1))
                    .any(|(&a, &b)| {
                        segments
                            .iter()
                            .any(|s| segments_intersect(a, b, s.from, s.to))
                    })
        })
    }

    /// A card spanning several grid cells may be visited repeatedly.
    pub(crate) fn visit_overlapping_cards(
        &self,
        rect: CanvasRect,
        mut visit: impl FnMut(CanvasRect),
    ) {
        let _ = self.node_index.any_in_rect(rect, |id| {
            if let Some(node) = self.nodes.get(&id)
                && node.effectively_visible
                && (!node.is_container || self.is_container_collapsed(id))
                && node.rect.intersects(rect)
            {
                visit(node.rect);
            }
            false
        });
    }

    /// Returns all effectively visible nodes whose bounding box intersects `rect`.
    #[must_use]
    pub fn nodes_in_rect<S: GraphSource + ?Sized>(
        &self,
        _source: &S,
        rect: CanvasRect,
    ) -> Vec<NodeId> {
        if self.has_container_hulls() && !self.node_index.any_in_rect(rect, |_| true) {
            let mut ids = self.hull_candidates(rect, None);
            ids.sort_unstable();
            ids.dedup();
            return ids;
        }
        self.live_nodes_in_rect(rect, None, None)
    }

    pub(crate) fn live_nodes_in_rect(
        &self,
        rect: CanvasRect,
        overrides: Option<&LiveNodeRects>,
        hulls: Option<&super::FrameHulls>,
    ) -> Vec<NodeId> {
        let mut out = Vec::new();
        self.live_nodes_in_rect_into(rect, overrides, hulls, &mut out);
        out
    }
    pub(crate) fn live_nodes_in_rect_into(
        &self,
        rect: CanvasRect,
        overrides: Option<&LiveNodeRects>,
        hulls: Option<&super::FrameHulls>,
        out: &mut Vec<NodeId>,
    ) {
        out.clear();
        self.node_query.with(|scratch| {
            out.extend(
                self.node_index
                    .query_rect_into_with_scratch(rect, scratch)
                    .iter()
                    .copied()
                    .filter(|&id| {
                        overrides.is_none_or(|nodes| !nodes.contains_key(&id))
                            && self
                                .nodes
                                .get(&id)
                                .is_some_and(|n| n.effectively_visible && n.rect.intersects(rect))
                    }),
            )
        });
        out.extend(overrides.into_iter().flatten().filter_map(|(&id, live)| {
            live.is_some_and(|live| live.intersects(rect)).then_some(id)
        }));
        if self.has_container_hulls() {
            out.retain(|&id| {
                self.active_hull(id, hulls).is_none()
                    || self.hulls.is_projected_only(id, self.is_projected_view())
            });
            self.visit_hull_candidates(rect, hulls, |id| {
                if self
                    .active_hull(id, hulls)
                    .is_some_and(|h| h.bounds().intersects(rect))
                {
                    out.push(id)
                }
            });
        }
        out.sort_unstable();
        out.dedup();
    }

    /// Returns all effectively visible edges whose route bounds intersect `rect` (or whose curve
    /// touches it), reusing cached flattened polylines.
    pub fn edges_in_rect<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        rect: CanvasRect,
    ) -> Vec<EdgeId> {
        self.live_edges_in_rect(source, rect, None, None)
    }

    pub(crate) fn live_edges_in_rect<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        rect: CanvasRect,
        overrides: Option<&LiveEdgeRoutes>,
        label_filter: Option<&dyn Fn(CanvasPoint) -> bool>,
    ) -> Vec<EdgeId> {
        let mut out = Vec::new();
        self.live_edges_in_rect_into(source, rect, overrides, label_filter, &mut out);
        out
    }

    pub(crate) fn live_edges_in_rect_into<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        rect: CanvasRect,
        overrides: Option<&LiveEdgeRoutes>,
        label_filter: Option<&dyn Fn(CanvasPoint) -> bool>,
        out: &mut Vec<EdgeId>,
    ) {
        if overrides.is_none() {
            self.resolve_dirty_edges_in_rect(source, rect);
        }
        out.clear();
        self.visit_edge_routes(source, rect, overrides, |id, route| {
            if ((route.trunk_segment.is_none()
                && rect.contains_point(route.endpoints.source.point))
                || rect.contains_point(route.endpoints.target.point)
                || flattened_touches_rect(&route.flattened, &route.curves, rect))
                && label_filter.is_none_or(|accept| accept(route.path.label.point))
            {
                out.push(id);
            }
        });
        out.sort_unstable();
        out.dedup();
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

    /// Includes measured port rectangles in hit testing, expanding them to at least `size`
    /// screen pixels on each axis. Pass `None` for anchor-distance-only hit testing.
    pub fn set_min_measured_port_hit_size(&mut self, size: Option<f32>) {
        let size = size.filter(|size| size.is_finite() && *size >= 0.0);
        if self.min_measured_port_hit_size != size {
            self.min_measured_port_hit_size = size;
            self.touch_chrome();
        }
    }

    /// Expands tiny node hit boxes (such as Shader Graph reroute knots) to at least `size`
    /// canvas units on each axis during node picking. Pass `None` to use exact node bounds.
    pub fn set_min_node_hit_size(&mut self, size: Option<f32>) {
        let size = size.filter(|size| size.is_finite() && *size >= 0.0);
        if self.min_node_hit_size != size {
            self.min_node_hit_size = size;
            self.touch_chrome();
        }
    }

    #[must_use]
    pub fn min_node_hit_size(&self) -> Option<f32> {
        self.min_node_hit_size
    }

    /// Cycles selectable visible nodes in reading order.
    #[must_use]
    pub fn focus_next_node<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        policy: &GraphPolicy,
        reverse: bool,
    ) -> Option<NodeId> {
        self.tab_target(source, policy, reverse, true)
    }

    pub(crate) fn tab_target<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        policy: &GraphPolicy,
        reverse: bool,
        wrap: bool,
    ) -> Option<NodeId> {
        let mut nodes = self.navigation_nodes(source, policy);
        if nodes.iter().any(|(_, _, foreground)| *foreground) {
            nodes.retain(|(_, _, foreground)| *foreground);
        }
        if reverse {
            nodes.reverse();
        }
        let next = match nodes
            .iter()
            .position(|(id, _, _)| self.selection.nodes.contains(id))
        {
            Some(i) if !wrap || i + 1 < nodes.len() => nodes.get(i + 1),
            _ => nodes.first(),
        }?;
        Some(next.0)
    }

    /// Prefers nearby facing edges in a 60-degree cone, then the forward half-plane.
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
        let Some(&(_, current, _)) = nodes
            .iter()
            .find(|(id, _, _)| self.selection.nodes.contains(id))
        else {
            return nodes.first().map(|item| item.0);
        };
        let origin = current.center()?;
        let (dx, dy) = (f64::from(dx), f64::from(dy));
        let len = dx.hypot(dy);
        let (dx, dy) = (dx / len, dy / len);
        nodes
            .into_iter()
            .filter_map(|(node, rect, _)| {
                let point = rect.center()?;
                let x = f64::from(point.x) - f64::from(origin.x);
                let y = f64::from(point.y) - f64::from(origin.y);
                let forward = x * dx + y * dy;
                if forward <= 0.0 {
                    return None;
                }
                let lateral = (x * dy - y * dx).abs();
                let gap_x = (rect.left() - current.right())
                    .max(current.left() - rect.right())
                    .max(0.0);
                let gap_y = (rect.top() - current.bottom())
                    .max(current.top() - rect.bottom())
                    .max(0.0);
                let gap = f64::from(gap_x).hypot(f64::from(gap_y));
                Some((
                    lateral * 3.0_f64.sqrt() > forward,
                    gap + 0.05 * lateral,
                    forward,
                    node,
                ))
            })
            .min_by(|a, b| {
                a.0.cmp(&b.0)
                    .then(a.1.total_cmp(&b.1))
                    .then(a.2.total_cmp(&b.2))
                    .then(a.3.cmp(&b.3))
            })
            .map(|item| item.3)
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
        nodes.sort_unstable_by(|(a, ar, _), (b, br, _)| {
            (ar.origin.y / 32.0)
                .floor()
                .total_cmp(&(br.origin.y / 32.0).floor())
                .then_with(|| ar.origin.x.total_cmp(&br.origin.x))
                .then_with(|| a.cmp(b))
        });
        nodes
    }
}

pub(crate) fn flattened_touches_rect(
    flattened: &FlattenedEdgePath,
    curves: &crate::routing::QueryCurves,
    rect: CanvasRect,
) -> bool {
    rect.is_finite()
        && curves.intersects(flattened, rect, |s| {
            segment_intersects_rect(s.from, s.to, rect)
        })
}

fn segment_intersects_rect(a: CanvasPoint, b: CanvasPoint, rect: CanvasRect) -> bool {
    crate::stroke::clip_axes([
        (a.x, b.x, rect.origin.x, rect.size.width),
        (a.y, b.y, rect.origin.y, rect.size.height),
    ])
    .is_some()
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

fn has_positive_intersection(a: CanvasRect, b: CanvasRect) -> bool {
    a.is_positive_finite()
        && a.left() < b.right()
        && b.left() < a.right()
        && a.top() < b.bottom()
        && b.top() < a.bottom()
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
mod underline_tests {
    use crate::{
        BranchAttachment, CanvasPoint, CanvasSize, CanvasView, EdgeRoute, Graph, Node,
        StructuralConnectorMode,
    };

    #[test]
    fn dirty_reference_competes_using_its_temporary_route_distance() {
        let mut graph: Graph = Graph::new();
        let card = |x, y| {
            Node::new("card", CanvasPoint::new(x, y), ()).with_fixed_size(CanvasSize::new(80., 40.))
        };
        let parent = graph.add_node(card(0., 3.));
        graph.add_node(card(300., 3.).with_branch_parent(parent, 0));
        let a = graph.add_node(card(0., 100.));
        let b = graph.add_node(card(300., 100.));
        let edge = graph.add_edge(crate::Edge::reference(a, b).with_route(EdgeRoute::Straight));
        let mut view = CanvasView::new();
        view.set_structural_connectors(StructuralConnectorMode::derived(EdgeRoute::Straight));
        view.sync_graph(&graph);
        view.refresh_routes(&graph);
        let mut delta = crate::GraphDelta::default();
        for id in [a, b] {
            graph.nodes.get_mut(&id).unwrap().pos.y = 0.;
            delta.dirty_nodes.push(id);
        }
        view.sync_delta(&graph, &delta);
        assert!(view.dirty_edges.bounds.contains_key(&edge));
        assert_eq!(
            view.pick_live_view_edge(&graph, CanvasPoint::new(170., 20.), 6., None, None),
            Some(crate::ViewEdgeId::Authored(edge))
        );
    }

    #[test]
    fn deferred_branch_pick_and_knife_follow_a_moving_reference_peer() {
        use crate::{Edge, InteractionPresentation, SideAnchorFanOutPolicy, ViewEdgeId};
        let mut graph: Graph = Graph::new();
        let card = |x, y| {
            Node::new("card", CanvasPoint::new(x, y), ())
                .with_fixed_size(CanvasSize::new(100., 100.))
        };
        let root = graph.add_node(card(0., 200.));
        let child = graph.add_node(card(500., 200.).with_branch_parent(root, 0));
        let peer = graph.add_node(card(500., 300.));
        graph.add_edge(Edge::reference(root, peer).with_route(EdgeRoute::Straight));
        let mut view = CanvasView::new();
        view.set_structural_connectors(StructuralConnectorMode::derived(EdgeRoute::Straight));
        view.set_side_anchor_fan_out(SideAnchorFanOutPolicy::balanced());
        view.sync_graph(&graph);
        let mut presentation = InteractionPresentation::default();
        presentation
            .node_visual_overrides
            .insert(peer, CanvasPoint::new(500., 100.));
        let live = view.gesture_geometry(&graph, presentation);
        let point = |y| CanvasPoint::new(140., y);
        let mut cut = Vec::new();
        view.visit_crossed_branches(point(256.), point(260.), Some(&live.structural), |id| {
            cut.push(id)
        });
        assert_eq!(cut, [child]);
        assert_eq!(
            view.pick_live_view_edge(
                &graph,
                point(258.),
                3.,
                Some(&live.edges),
                Some(&live.structural)
            ),
            Some(ViewEdgeId::Structural(child))
        );
        assert_eq!(
            view.structural_route(child)
                .unwrap()
                .endpoints
                .source
                .point
                .y,
            241.
        );
    }

    #[test]
    fn cuts_only_intersect_the_branch_leg() {
        let mut graph: Graph = Graph::new();
        let card = |left| {
            Node::new("card", CanvasPoint::new(left, 0.), ())
                .with_fixed_size(CanvasSize::new(80., 40.))
        };
        let root = graph.add_node(card(0.));
        let child = graph.add_node(card(180.).with_branch_parent(root, 0));
        let mut view = CanvasView::new();
        view.set_structural_connectors(StructuralConnectorMode::derived_with_attachment(
            EdgeRoute::mindmap_branch(),
            BranchAttachment::bottom_underline(0),
        ));
        view.sync_graph(&graph);
        let slice = |left| {
            let mut hits = Vec::new();
            view.visit_crossed_branches(
                CanvasPoint::new(left, 20.),
                CanvasPoint::new(left, 60.),
                None,
                |id| hits.push(id),
            );
            hits
        };
        assert_eq!(slice(130.), [child]);
        assert!(slice(220.).is_empty());
    }
}
