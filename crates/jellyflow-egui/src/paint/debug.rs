//! Optional inspection pass. Use only Painter so no widget can own a hit.
use super::*;
use jellyflow::{CanvasEngine, DebugOverlayLayers, NodeLod};

pub(crate) fn paint<S: GraphSource + ?Sized>(
    painter: &Painter,
    projection: Projection,
    engine: &CanvasEngine,
    source: &S,
    frame: &FramePlan,
    labels: impl Iterator<Item = ViewRect>,
    layers: DebugOverlayLayers,
) {
    let wire =
        |rect, color| painter.rect_stroke(rect, 0, Stroke::new(1., color), StrokeKind::Inside);
    let obstacle = |rect, color: Color32| {
        painter.rect_filled(rect, 1, color.gamma_multiply(0.10));
        wire(rect, color);
    };
    let anchor = |point| {
        if let Some(p) = projection.canvas(point) {
            painter.circle_filled(p, 3., Color32::BLACK);
            for axis in [Vec2::X, Vec2::Y] {
                painter.line_segment(
                    [p - axis * 5., p + axis * 5.],
                    Stroke::new(1.5, Color32::YELLOW),
                );
            }
        }
    };
    let spatial = Color32::from_rgba_unmultiplied(0, 191, 255, 190);
    if layers.spatial_bounds
        && let Some(rect) = engine
            .extra_content_bounds()
            .and_then(|r| project_rect(projection, r))
    {
        wire(rect, spatial);
    }
    if layers.spatial_bounds || layers.label_obstacles || layers.port_anchors || layers.lod_badges {
        for node in frame.backdrop_nodes.iter().chain(&frame.foreground_nodes) {
            let rect = projection.screen_rect(node.screen_rect());
            if layers.spatial_bounds {
                wire(rect.expand(2.), spatial);
            }
            if layers.label_obstacles && (!node.is_container || node.container_collapsed) {
                obstacle(rect, Color32::from_rgb(255, 150, 47));
            }
            if layers.port_anchors {
                source.for_each_node_port(node.id, &mut |port| {
                    if let Some(resolved) = engine.view().port_anchor(source, port.id) {
                        anchor(resolved.point + (node.pos - node.canonical_pos));
                    }
                });
            }
            if layers.lod_badges {
                let tag = match node.lod {
                    _ if node.zoom_measurement_frozen => "FROZEN",
                    NodeLod::Overview => "OVERVIEW",
                    NodeLod::Compact => "COMPACT",
                    _ => "FULL",
                };
                badge(painter, rect.min + vec2(3., 3.), tag.to_owned(), 10.);
            }
        }
    }
    if layers.label_obstacles {
        for bounds in labels {
            obstacle(projection.screen_rect(bounds), Color32::LIGHT_GREEN);
        }
    }
    if layers.port_anchors {
        for edge in frame
            .edge_plan
            .resting_edges
            .iter()
            .chain(&frame.edge_plan.elevated_edges)
        {
            if let Some(path) = edge.path.path(engine.view()) {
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
        let hit = |rect: Rect| {
            interaction::dashed_line(
                painter,
                &[
                    rect.left_top(),
                    rect.right_top(),
                    rect.right_bottom(),
                    rect.left_bottom(),
                    rect.left_top(),
                ],
                Stroke::new(1.5, Color32::from_rgb(255, 73, 164)),
                (4., 3.),
            )
        };
        let plan = engine.hit_plan().unwrap_or(&frame.hit_plan);
        for r in plan
            .adornment_debug_rects()
            .chain(plan.label_debug_rects())
            .chain(plan.host_part_debug_rects())
            .chain(plan.overlay_debug_rects())
        {
            hit(projection.screen_rect(r));
        }
        let handle = |p, radius| {
            hit(Rect::from_center_size(
                projection.screen(p),
                Vec2::splat(2. * radius),
            ))
        };
        for h in frame
            .connect_handles
            .iter()
            .chain(&frame.active_connect_handle)
        {
            handle(h.screen_pos, h.hit_radius_px);
        }
        let radius = engine.profile().scene.handle_hit_radius_px;
        for p in frame
            .resize_handles
            .iter()
            .chain(&frame.group_resize_handles)
            .map(|h| h.screen_pos)
            .chain(frame.bend_handles.iter().map(|h| h.screen_pos))
            .chain(frame.reconnect_knobs.iter().map(|h| h.screen_pos))
            .chain(frame.branch_reconnect_knobs.iter().map(|(_, p)| *p))
        {
            handle(p, radius);
        }
    }
    if layers.stats_hud {
        let d = engine.diagnostics();
        let stats = frame.stats;
        let text = format!(
            "Nodes {} mounted / {} culled / {} total\nEdges {} painted / {} dirty   Cache {}\nZoom {:.0}%  {:?}  Sync {:?}\nTick {}  Visual {}",
            stats.mounted_nodes,
            stats.culled_nodes,
            d.total_nodes,
            stats.routed_edges,
            d.dirty_edges,
            d.cached_routes,
            frame.viewport.zoom * 100.,
            stats.lod,
            d.last_sync_kind,
            engine.needs_tick(),
            engine.needs_visual_frame()
        );
        badge(painter, painter.clip_rect().min + vec2(10., 10.), text, 12.);
    }
}

fn badge(painter: &Painter, pos: Pos2, text: String, size: f32) {
    let galley = painter.layout_no_wrap(text, FontId::monospace(size), Color32::WHITE);
    let padding = if size > 10. {
        vec2(10., 7.)
    } else {
        vec2(5., 2.)
    };
    painter.rect(
        Rect::from_min_size(pos, galley.size() + 2. * padding),
        5,
        Color32::from_black_alpha(218),
        Stroke::new(1., Color32::from_white_alpha(78)),
        StrokeKind::Inside,
    );
    painter.galley(pos + padding, galley, Color32::WHITE);
}
