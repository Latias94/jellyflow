use rustc_hash::FxHashSet;

use crate::model::{NodeSizing, normalized_origin};
use crate::view::{NodeEmphasis, has_visual_override, visual_node_ids, visual_position_size};
use crate::{CanvasView, GraphPolicy, GraphSource, InteractionPresentation, NodeId, ViewSize};

use super::chrome::{fill_group_resize_chrome, push_resize_handles, shows_resize_handles};
use super::{
    NodeLayer, NodeLayoutItem, NodeLod, RenderLayoutOptions, RenderLayoutPlan, viewport_rect,
};

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct NodeScratch {
    ids: Vec<NodeId>,
    seen: FxHashSet<NodeId>,
    overrides: crate::view::LiveNodeRects,
    hulls: crate::view::FrameHulls,
    dragged_foreground: Vec<NodeLayoutItem>,
}
impl CanvasView {
    /// Plans node mounting and element-level chrome from the latest known geometry.
    pub fn build_render_layout_plan<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        presentation: &InteractionPresentation,
        policy: &GraphPolicy,
        options: RenderLayoutOptions,
    ) -> RenderLayoutPlan {
        let mut plan = self.build_node_layout(source, presentation, policy, options);
        self.fill_node_chrome(source, presentation, policy, options, &mut plan);
        let (edges, offscreen_labels, live) = self.scene_edges(
            source,
            viewport_rect(options.viewport_size),
            presentation,
            options.include_unlabeled_edge_labels,
            options.edge_paint_margin_px,
        );
        plan.visible_edges = edges;
        self.fill_edge_chrome(
            source,
            presentation,
            policy,
            options,
            &mut plan,
            crate::SceneSettings::default().handle_hit_radius_px,
            true,
            Some(&live.edges),
            &offscreen_labels,
        );
        plan
    }

    pub(super) fn build_node_layout<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        presentation: &InteractionPresentation,
        policy: &GraphPolicy,
        options: RenderLayoutOptions,
    ) -> RenderLayoutPlan {
        let mut plan = RenderLayoutPlan::default();
        self.build_node_layout_into(
            source,
            presentation,
            policy,
            options,
            &mut plan,
            &mut NodeScratch::default(),
        );
        plan
    }
    pub(super) fn build_node_layout_into<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        presentation: &InteractionPresentation,
        policy: &GraphPolicy,
        options: RenderLayoutOptions,
        plan: &mut RenderLayoutPlan,
        scratch: &mut NodeScratch,
    ) {
        plan.foreground_nodes.clear();
        plan.backdrop_nodes.clear();
        plan.measure_only_nodes.clear();
        let viewport = self.viewport;
        let view_rect = viewport_rect(options.viewport_size);
        let lod = options.resolve_lod(viewport.zoom);
        let overview_mode = lod == NodeLod::Overview;
        plan.viewport = viewport;
        plan.viewport_size = options.viewport_size;
        plan.lod = lod;
        plan.overview_mode = overview_mode;
        let NodeScratch {
            ids,
            seen,
            overrides,
            hulls,
            dragged_foreground,
        } = scratch;
        ids.clear();
        seen.clear();
        dragged_foreground.clear();
        if let Some(bounds) = view_rect.to_canvas_rect(viewport) {
            let margin = options.cull_margin_px.max(0.0);
            self.visible_nodes_into(view_rect, margin, ids);
            let expanded = bounds.expand(margin / viewport.zoom).unwrap_or(bounds);
            ids.retain(|&id| !has_visual_override(presentation, id));

            let visible_count = ids.len();
            if self.has_container_hulls() {
                seen.extend(ids.iter().copied());
                overrides.clear();
                overrides.extend(
                    visual_node_ids(presentation)
                        .map(|id| (id, self.effective_node_rect(id, presentation))),
                );
                self.frame_hulls_into(overrides, hulls);
                self.visit_hull_candidates(expanded, Some(hulls), |id| {
                    if seen.insert(id) {
                        ids.push(id)
                    }
                });
            }
            for id in visual_node_ids(presentation) {
                if self
                    .effective_node_rect(id, presentation)
                    .is_some_and(|rect| rect.intersects(expanded))
                    && seen.insert(id)
                {
                    ids.push(id);
                }
            }
            if ids.len() != visible_count {
                self.sort_nodes_for_paint(ids);
            }
        } else {
            ids.extend(
                self.draw_order
                    .iter()
                    .copied()
                    .filter(|&id| self.is_node_effectively_visible(id)),
            );
            self.sort_nodes_for_paint(ids);
        };

        let visible_count = ids.len();
        if options.include_unmeasured_offscreen && view_rect.is_positive_finite() {
            seen.clear();
            seen.extend(ids.iter().copied());
            ids.extend(self.draw_order.iter().copied().filter(|id| {
                !seen.contains(id)
                    && self.is_node_effectively_visible(*id)
                    && !self.is_container_collapsed(*id)
                    && self.node_size(*id).is_none()
            }));
        }

        let emphasis_reach = self.cached_emphasis(source);
        for (index, id) in ids.iter().copied().enumerate() {
            let measure_only = index >= visible_count;
            if !self.is_node_effectively_visible(id) {
                continue;
            }
            let Some(node) = source
                .node(id)
                .filter(|n| !measure_only || n.sizing.explicit_size().is_none())
            else {
                continue;
            };
            let resize = presentation.resizing_node.filter(|r| r.node == id);
            let group_rect = presentation
                .group_resize
                .as_ref()
                .and_then(|resize| resize.nodes.get(&id));
            let canonical_pos =
                resize.map_or(self.view_resting_pos(id).unwrap_or(node.pos), |r| r.pos);
            let animated_size = if resize.is_none() {
                presentation.node_size_overrides.get(&id).copied()
            } else {
                None
            };
            let Some(rect) = self.effective_node_rect(id, presentation) else {
                continue;
            };
            let container_collapsed = self.is_container_collapsed(id);
            let effective_sizing = if self.view_container_rect_overrides().contains_key(&id)
                || container_collapsed
                || group_rect.is_some()
            {
                NodeSizing::fixed_size(rect.size)
            } else if let Some(sz) = animated_size {
                NodeSizing::fixed_size(sz)
            } else {
                resize.map_or(node.sizing, |r| r.sizing)
            };
            let explicit_size = resize
                .map(|r| r.rect.size)
                .or(animated_size)
                .or_else(|| effective_sizing.explicit_size());
            let known_size = rect.size;
            let origin = normalized_origin(node.origin);
            let pos = if container_collapsed
                || group_rect.is_some()
                || presentation.folding_containers.contains(&id)
            {
                crate::CanvasPoint::new(
                    rect.left() + known_size.width * origin.0,
                    rect.top() + known_size.height * origin.1,
                )
            } else {
                resize.map_or_else(
                    || visual_position_size(presentation, id, canonical_pos, rect.size).0,
                    |resize| resize.pos,
                )
            };
            let layer = if measure_only {
                NodeLayer::MeasureOnly
            } else if node.z_index < 0 {
                NodeLayer::Backdrop
            } else {
                NodeLayer::Foreground
            };
            let selected = self.selection.nodes.contains(&id);
            let item_lod = if measure_only {
                NodeLod::Full
            } else {
                options.item_lod(self, id, lod, selected, Some(known_size))
            };
            let screen_size = ViewSize::new(
                known_size.width * viewport.zoom,
                known_size.height * viewport.zoom,
            );
            let emphasis = emphasis_reach
                .as_ref()
                .map_or(NodeEmphasis::Normal, |r| r.node_emphasis(id));
            let can_drag = self.can_drag_node(policy, &node);
            let can_resize = self.can_resize_node(policy, &node);
            let dragged = presentation.dragging_nodes.contains(&id);
            let has_branch_children = self.has_branch_children(id);
            let is_focus_root = self.focus_root() == Some(id);
            let (hierarchy_depth, is_summary, root_branch) = self.hierarchy_metadata(id);
            let branch_depth = if is_summary { Some(0) } else { hierarchy_depth };
            let item = NodeLayoutItem {
                is_summary,
                hierarchy_depth,
                measured: self.node_size(id).is_some() || node.sizing.explicit_size().is_some(),
                branch_depth,
                root_branch,
                hover_progress: f32::from(presentation.hovered_node == Some(id)),
                drag_elevation: f32::from(dragged),
                emphasis_dim: f32::from(emphasis == NodeEmphasis::Dimmed),
                hover_handle_progress: 0.0,
                id,
                layer,
                lod: item_lod,
                pos,
                canonical_pos,
                origin,
                sizing: effective_sizing,
                explicit_size,
                known_size,
                screen_top_left: viewport
                    .screen_point_for_canvas(rect.origin)
                    .unwrap_or_default(),
                screen_size,
                z_index: node.z_index,
                selected,
                hovered: presentation.hovered_node == Some(id),
                resizable: !container_collapsed && can_resize,
                resizing: resize.is_some() || group_rect.is_some(),
                animating_size: animated_size.is_some(),
                zoom_measurement_frozen: options.zoom_measurement_policy
                    == super::ZoomMeasurementPolicy::FreezeMeasuredDuringZoom
                    && presentation.is_zooming()
                    && self.node_size(id).is_some(),
                moving: dragged || presentation.node_visual_overrides.contains_key(&id),
                is_container: node.is_container,
                collapsed: self.is_collapsed(id),
                collapsed_descendant_count: self.collapsed_descendant_count(id),
                container_collapsed,
                collapsed_member_count: self.collapsed_member_count(id),
                has_branch_children,
                has_structural_underline: self.has_structural_underline(id),
                can_drag,
                can_resize,
                locked: node.locked,
                muted: node.muted,
                is_focus_root,
                emphasis,
            };
            match layer {
                NodeLayer::Backdrop => plan.backdrop_nodes.push(item),
                NodeLayer::Foreground if dragged => dragged_foreground.push(item),
                NodeLayer::Foreground => plan.foreground_nodes.push(item),
                NodeLayer::MeasureOnly => plan.measure_only_nodes.push(item),
            }
        }

        if !dragged_foreground.is_empty() {
            plan.foreground_nodes.append(dragged_foreground);
        }
    }

    pub(super) fn fill_node_chrome<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        presentation: &InteractionPresentation,
        policy: &GraphPolicy,
        options: RenderLayoutOptions,
        plan: &mut RenderLayoutPlan,
    ) {
        let viewport = self.viewport;
        let view_rect = viewport_rect(options.viewport_size);
        let show_chrome = viewport.is_valid()
            && view_rect.is_positive_finite()
            && !presentation.has_active_gesture();

        fill_group_resize_chrome(self, source, presentation, policy, options, plan);
        for item in plan.backdrop_nodes.iter().chain(&plan.foreground_nodes) {
            if show_chrome && item.selected {
                let rect = item.screen_rect();
                if rect.intersects(view_rect) {
                    plan.selection_screen_bounds = Some(
                        plan.selection_screen_bounds
                            .map_or(rect, |bounds| bounds.union(rect).unwrap_or(bounds)),
                    );
                }
            }
            if plan.group_resize_bounds.is_none()
                && item.lod == NodeLod::Full
                && item.selected
                && item.resizable
                && shows_resize_handles(item.screen_rect(), options)
            {
                push_resize_handles(
                    &mut plan.resize_handles,
                    &mut plan.resize_bands,
                    item.id,
                    item.screen_rect(),
                    item.is_container,
                    false,
                    options,
                );
            }
        }
    }
}
