use std::borrow::Cow;

use rustc_hash::FxHashSet;

use crate::model::{EdgeKind, EdgeMarkerKind};
use crate::profile::EdgeLodPolicy;
use crate::view::{
    LiveGeometry, NodeEmphasis, has_visual_override, shared_edge_translation, visual_node_ids,
};
use crate::{
    CachedEdgeRoute, CanvasPoint, CanvasRect, CanvasView, EdgeFacts, EdgeId, EdgePath, GraphSource,
    HandlePosition, InteractionPresentation, PortId, ViewPoint, ViewRect, ViewSize,
};

use super::{EdgePaintItem, EdgePaintPlan, EdgePathRef, ForkTrunkPaintItem};

impl CanvasView {
    /// Resolves paths and layer membership from post-flush measurements.
    pub fn build_edge_paint_plan<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        viewport_size: ViewSize,
        presentation: &InteractionPresentation,
    ) -> EdgePaintPlan {
        let view_rect = ViewRect::new(ViewPoint::default(), viewport_size);
        let scene_edges = self.scene_edges(source, view_rect, presentation);
        self.resolve_dirty_edge_ids(source, scene_edges.iter().copied());
        let live = self.live_geometry(source, presentation);
        self.paint_edges(
            &live,
            source,
            presentation,
            &scene_edges,
            view_rect.to_canvas_rect(self.viewport),
            EdgeLodPolicy::Full,
        )
    }

    /// Resolves paths and layer membership from post-flush measurements using a precomputed
    /// visible-edge candidate set from Phase A ([`RenderLayoutPlan::visible_edges`](crate::scene::RenderLayoutPlan::visible_edges)).
    pub fn build_edge_paint_plan_for_edges<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        presentation: &InteractionPresentation,
        edges: &[EdgeId],
    ) -> EdgePaintPlan {
        self.resolve_dirty_edge_ids(source, edges.iter().copied());
        let live = self.live_geometry(source, presentation);
        self.paint_edges(
            &live,
            source,
            presentation,
            edges,
            None,
            EdgeLodPolicy::Full,
        )
    }

    pub(super) fn paint_edges<S: GraphSource + ?Sized>(
        &self,
        live: &LiveGeometry,
        source: &S,
        presentation: &InteractionPresentation,
        edges: &[EdgeId],
        bounds: Option<CanvasRect>,
        lod_policy: EdgeLodPolicy,
    ) -> EdgePaintPlan {
        let emphasis_reach = self.cached_emphasis(source);
        let mut plan = EdgePaintPlan::default();
        let mut stems = FxHashSet::default();
        let mut spines = rustc_hash::FxHashMap::default();
        // Quantize subpixel noise without conflating distinct ports or offsets on a wing.
        let key = |p: CanvasPoint| {
            (
                (f64::from(p.x) * 1024.).round() as i64,
                (f64::from(p.y) * 1024.).round() as i64,
            )
        };
        let mut trunk =
            |parent, side, segment: Option<(CanvasPoint, CanvasPoint)>, path: &EdgePath| {
                let Some((start, end)) = segment else {
                    return;
                };
                if start != end && stems.insert((parent, side, key(start), key(end))) {
                    plan.fork_trunks.push(ForkTrunkPaintItem {
                        parent,
                        side,
                        start,
                        end,
                    });
                }
                let Some(&crate::PathCommand::MoveTo(leg)) = path.commands.first() else {
                    return;
                };
                if leg == end {
                    return;
                }
                // Collinear runs on the same ray overlap. Paint their union only once.
                let ray = (
                    parent,
                    side,
                    key(end),
                    leg.x.total_cmp(&end.x),
                    leg.y.total_cmp(&end.y),
                );
                let index = *spines.entry(ray).or_insert_with(|| {
                    plan.fork_trunks.push(ForkTrunkPaintItem {
                        parent,
                        side,
                        start: end,
                        end: leg,
                    });
                    plan.fork_trunks.len() - 1
                });
                let spine = &mut plan.fork_trunks[index];
                if end.distance_to(leg) > end.distance_to(spine.end) {
                    spine.end = leg;
                }
            };
        for &edge in edges {
            let Some(facts) = source.edge(edge) else {
                continue;
            };
            let Some(route) = live
                .edges
                .get(&edge)
                .map_or_else(|| self.edge_route(edge), Option::as_ref)
            else {
                continue;
            };
            let proxied = route.proxied;
            let has_fork_trunk = route.trunk_segment.is_some();
            let effective_source = route.effective_source;
            let effective_target = route.effective_target;
            let source_side = route.endpoints.source.position;
            trunk(
                effective_source,
                source_side,
                route.trunk_segment,
                &route.path,
            );
            let (branch_depth, root_branch) = self.branch_metadata(facts.target);
            let path = if live.edges.contains_key(&edge) {
                EdgePathRef::Dynamic(route.path.clone())
            } else {
                EdgePathRef::Cached(edge)
            };
            let selected = self.selection.edges.contains(&edge);
            let hovered = presentation.hovered_edge == Some(edge);
            let (simplified_lod, hide_markers, lod_opacity) = edge_lod(
                lod_policy,
                self.viewport.zoom,
                selected || hovered || keeps_edge_detail(presentation, edge),
            );
            let emphasis = emphasis_reach
                .as_ref()
                .map_or(NodeEmphasis::Normal, |r| r.edge_emphasis(edge));
            let elevated = selected || hovered || emphasis == NodeEmphasis::Highlighted;
            let target_backoff = if proxied {
                0.0
            } else {
                facts
                    .target_anchor
                    .port_id()
                    .map_or(0.0, |pid| self.target_border_backoff_px(pid, presentation))
            };
            let item = EdgePaintItem {
                has_fork_trunk,
                view_edge: crate::ViewEdgeId::Authored(edge),
                source: facts.source,
                target: facts.target,
                effective_source,
                effective_target,
                branch_depth,
                root_branch,
                source_side,
                kind: facts.kind,
                proxied,
                selected,
                hovered,
                simplified_lod,
                hide_markers,
                lod_opacity,
                emphasis,
                source_marker: facts.source_marker,
                target_marker: facts.target_marker,
                target_marker_backoff_px: target_backoff,
                path,
            };
            if elevated {
                plan.elevated_edges.push(item);
            } else {
                plan.resting_edges.push(item);
            }
        }
        plan.summary_brackets = self.summary_brackets(&live.nodes, bounds);
        for item in &mut plan.summary_brackets {
            item.hovered = presentation.hovered_node == Some(item.summary_node);
            item.emphasis = emphasis_reach
                .as_ref()
                .map_or(NodeEmphasis::Normal, |reach| {
                    reach.node_emphasis(item.summary_node)
                });
        }
        if self.derived_route().is_some() {
            let live = &live.structural;
            let ids = if let Some(bounds) = bounds {
                self.structural_candidates(
                    bounds.expand(32.0 / self.viewport.zoom).unwrap_or(bounds),
                    Some(live),
                )
            } else {
                self.draw_order.clone()
            };
            for child in ids {
                let Some(route) = live
                    .get(&child)
                    .map_or_else(|| self.structural_route(child), Option::as_ref)
                else {
                    continue;
                };
                let parent = route.parent;
                trunk(
                    parent,
                    route.endpoints.source.position,
                    route.trunk_segment,
                    &route.path,
                );
                let (branch_depth, root_branch) = self.branch_metadata(child);
                let selected = self.selection.structural_branches.contains(&child);
                let hovered = presentation.hovered_structural_branch == Some(child);
                let (simplified_lod, hide_markers, lod_opacity) =
                    edge_lod(lod_policy, self.viewport.zoom, selected || hovered);
                let emphasis = emphasis_reach.as_ref().map_or(NodeEmphasis::Normal, |r| {
                    if !matches!(
                        self.emphasis_mode(),
                        crate::EmphasisMode::Custom { edges, .. }
                            | crate::EmphasisMode::CustomWithPrimary { edges, .. }
                            if !edges.is_empty()
                    ) && r.nodes.contains(&parent)
                        && r.nodes.contains(&child)
                    {
                        NodeEmphasis::Highlighted
                    } else {
                        NodeEmphasis::Dimmed
                    }
                });
                let item = EdgePaintItem {
                    has_fork_trunk: route.trunk_segment.is_some(),
                    view_edge: crate::ViewEdgeId::Structural(child),
                    source_side: route.endpoints.source.position,
                    kind: EdgeKind::Structural,
                    source: parent,
                    target: child,
                    effective_source: parent,
                    effective_target: child,
                    branch_depth,
                    root_branch,
                    selected,
                    hovered,
                    simplified_lod,
                    hide_markers,
                    lod_opacity,
                    emphasis,
                    proxied: false,
                    source_marker: EdgeMarkerKind::None,
                    target_marker: EdgeMarkerKind::None,
                    target_marker_backoff_px: 0.0,
                    path: if live.contains_key(&child) {
                        EdgePathRef::Dynamic(route.path.clone())
                    } else {
                        EdgePathRef::Structural(child)
                    },
                };
                if selected || hovered || emphasis == NodeEmphasis::Highlighted {
                    plan.elevated_edges.push(item);
                } else {
                    plan.resting_edges.push(item);
                }
            }
        }
        plan
    }

    pub(super) fn scene_edges<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        viewport: ViewRect,
        presentation: &InteractionPresentation,
    ) -> Vec<EdgeId> {
        if !viewport.is_positive_finite() {
            return Vec::new();
        }
        let active_nodes: FxHashSet<_> = visual_node_ids(presentation).collect();

        let extra = (!active_nodes.is_empty()).then_some(&active_nodes);
        let mut edges = self.visible_edge_ids(source, viewport, extra);
        if let Some(bend) = presentation.bending_edge
            && let Err(index) = edges.binary_search(&bend.edge)
            && self.edge_route(bend.edge).is_some()
        {
            edges.insert(index, bend.edge);
        }
        if let Some(hidden) = reconnecting_edge(presentation) {
            edges.retain(|&edge| edge != hidden);
        }
        edges
    }

    pub(crate) fn live_geometry<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        presentation: &InteractionPresentation,
    ) -> LiveGeometry {
        let mut active_edges = self.incident_route_ids(visual_node_ids(presentation));
        active_edges.extend(presentation.bending_edge.map(|bend| bend.edge));
        let mut edges = active_edges
            .into_iter()
            .filter_map(|edge| {
                match source
                    .edge(edge)
                    .and_then(|facts| self.scene_edge_route(source, &facts, presentation))
                {
                    Some(Cow::Borrowed(_)) => None,
                    Some(Cow::Owned(route)) => Some((edge, Some(route))),
                    None => Some((edge, None)),
                }
            })
            .collect::<crate::view::LiveEdgeRoutes>();
        if let Some(hidden) = reconnecting_edge(presentation) {
            edges.insert(hidden, None);
        }
        let nodes = self.live_node_overrides(presentation);
        LiveGeometry {
            hulls: self.frame_hulls(&nodes),
            structural: self.live_structural(presentation, &nodes),
            nodes,
            edges,
        }
    }

    pub(super) fn scene_edge_route<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        edge: &EdgeFacts<'_>,
        presentation: &InteractionPresentation,
    ) -> Option<Cow<'_, CachedEdgeRoute>> {
        if self.suppresses(edge.kind) {
            return None;
        }
        let bend = presentation.bending_edge.filter(|b| b.edge == edge.id);
        let eff_src = self.visible_endpoint_or_proxy(edge.source)?;
        let eff_dst = self.visible_endpoint_or_proxy(edge.target)?;
        let translation = |nid| {
            if let Some(rect) = presentation
                .group_resize
                .as_ref()
                .and_then(|group| group.nodes.get(&nid))
            {
                let old = self.node_rect(source, nid)?;
                return (old.size == rect.size).then_some(rect.origin - old.origin);
            }
            if presentation.resizing_node.is_some_and(|r| r.node == nid)
                || presentation.node_size_overrides.contains_key(&nid)
            {
                None
            } else if presentation.dragging_nodes.contains(&nid) {
                Some(presentation.drag_delta)
            } else if let Some(&anim_pos) = presentation.node_visual_overrides.get(&nid) {
                source.node(nid).map(|n| anim_pos - n.pos)
            } else {
                None
            }
        };
        if !has_visual_override(presentation, eff_src)
            && !has_visual_override(presentation, eff_dst)
            && bend.is_none()
            && shared_edge_translation(edge, translation).is_none()
        {
            return self.edge_route(edge.id).map(Cow::Borrowed);
        }

        self.resolve_edge_live(
            source,
            edge,
            bend.map(|b| b.route),
            bend.is_none(),
            |nid| self.effective_node_rect(nid, presentation),
            translation,
        )
        .map(Cow::Owned)
    }

    fn target_border_backoff_px(
        &self,
        port: PortId,
        presentation: &InteractionPresentation,
    ) -> f32 {
        let Some(geom) = self.port_geometry(port) else {
            return 0.0;
        };
        let Some(node) = self.effective_node_rect(geom.node, presentation) else {
            return 0.0;
        };
        let Some(geom) = self.port_geometry_for_rect(port, geom.node, node) else {
            return 0.0;
        };
        let r = geom.rect_in_node;
        let inset = match geom.anchor.position {
            HandlePosition::Left => r.origin.x,
            HandlePosition::Right => node.size.width - (r.origin.x + r.size.width),
            HandlePosition::Top => r.origin.y,
            HandlePosition::Bottom => node.size.height - (r.origin.y + r.size.height),
        };
        if inset > 0.5 {
            inset * self.viewport.zoom + 1.5
        } else {
            0.0
        }
    }
}

pub(super) fn reconnecting_edge(presentation: &InteractionPresentation) -> Option<EdgeId> {
    presentation
        .connection_preview
        .as_ref()
        .and_then(|preview| preview.reconnecting_edge)
}

pub(super) fn keeps_edge_detail(presentation: &InteractionPresentation, edge: EdgeId) -> bool {
    use crate::DropIntent;
    presentation.drop_preview.is_some_and(|preview| {
        matches!(preview.intent,
            DropIntent::SpliceEdge { edge: target, .. } | DropIntent::AttachToEdge { edge: target, .. }
            if target == edge)
    }) || presentation.bending_edge.is_some_and(|bend| bend.edge == edge)
        || presentation.dragging_edge_label.is_some_and(|label| label.edge == edge)
}

fn edge_lod(policy: EdgeLodPolicy, zoom: f32, full_detail: bool) -> (bool, bool, f32) {
    match policy {
        EdgeLodPolicy::SimplifyBelow {
            simplify_zoom,
            hide_markers_below,
            fade_non_selected_below,
            ..
        } if !full_detail => (
            zoom < simplify_zoom,
            zoom < hide_markers_below,
            if zoom < fade_non_selected_below {
                0.45
            } else {
                1.0
            },
        ),
        _ => (false, false, 1.0),
    }
}
