//! View-space inspection geometry. Hosts supply styling and paint without hit targets.
use crate::{
    CanvasEngine, DebugOverlayLayers, FramePlan, GraphSource, NodeLod, PathCommand, ViewPoint,
    ViewRect,
};

#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct DebugOverlayScene {
    pub spatial_bounds: Vec<ViewRect>,
    pub label_obstacles: Vec<ViewRect>,
    pub port_anchors: Vec<ViewPoint>,
    pub lod_badges: Vec<DebugLodBadge>,
    pub hit_rects: Vec<ViewRect>,
    pub hit_circles: Vec<DebugHitCircle>,
    pub diagnostics: Option<crate::CanvasDiagnostics>,
    pub frame_stats: Option<crate::FrameStats>,
    pub stats_lines: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct DebugLodBadge {
    pub position: ViewPoint,
    pub label: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct DebugHitCircle {
    pub center: ViewPoint,
    pub radius_px: f32,
}

impl CanvasEngine {
    /// Gather only requested layers after host hit registration for this frame.
    #[must_use]
    pub fn build_debug_overlay_scene<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        frame: &FramePlan,
        layers: DebugOverlayLayers,
        extra_label_rects: impl IntoIterator<Item = ViewRect>,
    ) -> DebugOverlayScene {
        let mut scene = DebugOverlayScene::default();
        self.build_debug_overlay_scene_into(source, frame, layers, extra_label_rects, &mut scene);
        scene
    }
    pub fn build_debug_overlay_scene_into<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        frame: &FramePlan,
        layers: DebugOverlayLayers,
        extra_label_rects: impl IntoIterator<Item = ViewRect>,
        scene: &mut DebugOverlayScene,
    ) {
        scene.spatial_bounds.clear();
        scene.label_obstacles.clear();
        scene.port_anchors.clear();
        scene.lod_badges.clear();
        scene.hit_rects.clear();
        scene.hit_circles.clear();
        scene.diagnostics = None;
        scene.frame_stats = None;
        if !layers.stats_hud {
            scene.stats_lines.clear()
        }
        if layers.spatial_bounds {
            scene.spatial_bounds.extend(
                self.extra_content_bounds()
                    .and_then(|r| r.to_view_rect(frame.viewport)),
            );
        }
        let mut anchor = |p| {
            scene
                .port_anchors
                .extend(frame.viewport.screen_point_for_canvas(p))
        };
        if layers.spatial_bounds
            || layers.label_obstacles
            || layers.port_anchors
            || layers.lod_badges
        {
            for node in frame.backdrop_nodes.iter().chain(&frame.foreground_nodes) {
                let rect = node.screen_rect();
                if layers.spatial_bounds {
                    scene.spatial_bounds.push(rect);
                }
                if layers.label_obstacles && (!node.is_container || node.container_collapsed) {
                    scene.label_obstacles.push(rect);
                }
                if layers.port_anchors {
                    source.visit_node_ports(node.id, &mut |port| {
                        if let Some(resolved) = self.view().port_anchor(source, port.id) {
                            anchor(resolved.point + (node.pos - node.canonical_pos));
                        }
                    });
                }
                if layers.lod_badges {
                    let label = match node.lod {
                        _ if node.zoom_measurement_frozen => "FROZEN",
                        NodeLod::Overview => "OVERVIEW",
                        NodeLod::Compact => "COMPACT",
                        _ => "FULL",
                    };
                    scene.lod_badges.push(DebugLodBadge {
                        position: rect.origin,
                        label,
                    });
                }
            }
        }
        if layers.label_obstacles {
            scene.label_obstacles.extend(extra_label_rects);
        }
        if layers.port_anchors {
            for edge in frame
                .edge_plan
                .resting_edges
                .iter()
                .chain(&frame.edge_plan.elevated_edges)
            {
                if let Some(path) = frame.edge_plan.path(edge, self.view()) {
                    for command in [path.commands.first(), path.commands.last()]
                        .into_iter()
                        .flatten()
                    {
                        match *command {
                            PathCommand::MoveTo(p)
                            | PathCommand::LineTo(p)
                            | PathCommand::CubicTo { to: p, .. } => anchor(p),
                        }
                    }
                }
            }
        }
        if layers.hit_rects {
            let plan = self.hit_plan().unwrap_or(&frame.hit_plan);
            scene.hit_rects.extend(
                frame
                    .hit_plan
                    .resize_band_rects()
                    .chain(plan.adornment_debug_rects())
                    .chain(plan.label_debug_rects())
                    .chain(plan.host_part_debug_rects())
                    .chain(plan.overlay_debug_rects()),
            );
            scene.hit_circles.extend(
                frame
                    .connect_handles()
                    .iter()
                    .chain(&frame.active_connect_handle)
                    .map(|h| DebugHitCircle {
                        center: h.screen_pos,
                        radius_px: h.hit_radius_px,
                    }),
            );
            let radius_px = self.profile().scene.handle_hit_radius_px;
            scene.hit_circles.extend(
                frame
                    .resize_handles()
                    .iter()
                    .chain(frame.group_resize_handles())
                    .map(|h| h.screen_pos)
                    .chain(frame.bend_handles().iter().map(|h| h.screen_pos))
                    .chain(frame.reconnect_knobs().iter().map(|h| h.screen_pos))
                    .chain(frame.branch_reconnect_knobs().iter().map(|(_, p)| *p))
                    .map(|center| DebugHitCircle { center, radius_px }),
            );
        }
        if layers.stats_hud {
            let d = self.diagnostics();
            let stats = frame.stats;
            scene.diagnostics = Some(d);
            scene.frame_stats = Some(stats);
            use std::fmt::Write;
            scene.stats_lines.resize_with(4, String::new);
            for line in &mut scene.stats_lines {
                line.clear()
            }
            let _ = write!(
                scene.stats_lines[0],
                "Nodes {} mounted / {} culled / {} total",
                stats.mounted_nodes, stats.culled_nodes, d.total_nodes
            );
            let _ = write!(
                scene.stats_lines[1],
                "Edges {} painted / {} dirty   Cache {}",
                stats.routed_edges, d.dirty_edges, d.cached_routes
            );
            let _ = write!(
                scene.stats_lines[2],
                "Zoom {:.0}%  {:?}  Sync {:?}",
                frame.viewport.zoom * 100.,
                stats.lod,
                d.last_sync_kind
            );
            let _ = write!(
                scene.stats_lines[3],
                "Tick {}  Visual {}",
                self.needs_tick(),
                self.needs_visual_frame()
            );
        }
    }
}
