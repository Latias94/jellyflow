//! Paint-only diagnostics. These primitives never enter GPUI layout or the hit plan.
use super::{ScreenPoint, view_rect_to_window, view_to_window};
use crate::backend::{
    App, Bounds, FontWeight, Hsla, ShapedLine, TextAlign, TextRun, Window, fill, point, px, rgb,
    size,
};
use jellyflow::{
    CanvasEngine, DebugOverlayLayers, EdgeId, FramePlan, GraphSource, NodeLod, ViewRect,
};
use rustc_hash::FxHashMap;

pub(super) fn shape(text: String, font_size: f32, color: Hsla, window: &Window) -> ShapedLine {
    let mut font = window.text_style().font();
    font.weight = FontWeight::SEMIBOLD;
    let run = TextRun {
        len: text.len(),
        font,
        color,
        ..Default::default()
    };
    window
        .text_system()
        .shape_line(text.into(), px(font_size), &[run], None)
}

pub(in crate::shared) struct DebugPaint<'a> {
    pub layers: DebugOverlayLayers,
    pub origin: ScreenPoint,
    pub engine: &'a CanvasEngine,
    pub frame: &'a FramePlan,
    pub labels: &'a FxHashMap<EdgeId, Vec<ViewRect>>,
    pub source: &'a dyn GraphSource,
}

fn tag(
    origin: ScreenPoint,
    lines: impl IntoIterator<Item = String>,
    window: &mut Window,
    cx: &mut App,
) {
    let lines: Vec<_> = lines
        .into_iter()
        .map(|text| shape(text, 11., rgb(0xf0f9ff).into(), window))
        .collect();
    let w = lines
        .iter()
        .map(|line| line.width.as_f32())
        .fold(0., f32::max);
    let bg = Hsla {
        a: 0.91,
        ..rgb(0x0c1728).into()
    };
    window.paint_quad(
        fill(
            Bounds::new(origin, size(px(w + 14.), px(lines.len() as f32 * 16. + 6.))),
            bg,
        )
        .corner_radii(px(5.)),
    );
    for (i, line) in lines.iter().enumerate() {
        let pos = origin + point(px(7.), px(3. + 16. * i as f32));
        let _ = line.paint(pos, px(16.), TextAlign::Left, None, window, cx);
    }
}

pub(in crate::shared) fn paint_debug(context: DebugPaint<'_>, window: &mut Window, cx: &mut App) {
    let DebugPaint {
        layers,
        origin,
        engine,
        frame,
        labels,
        source,
    } = context;
    let outline = |rect: ViewRect, color, window: &mut Window| {
        if rect.is_positive_finite() {
            window.paint_quad(
                fill(view_rect_to_window(origin, rect), Hsla::transparent_black())
                    .border_widths(px(1.))
                    .border_color(rgb(color)),
            );
        }
    };
    let view = engine.view();
    if layers.spatial_bounds || layers.port_anchors || layers.lod_badges || layers.label_obstacles {
        for node in frame.backdrop_nodes.iter().chain(&frame.foreground_nodes) {
            let world = view.node_rect(source, node.id);
            if layers.spatial_bounds
                && let Some(rect) = world.and_then(|r| r.to_view_rect(frame.viewport))
            {
                outline(rect, 0x16c9cb, window);
            }
            if layers.label_obstacles && (!node.is_container || node.container_collapsed) {
                let b = view_rect_to_window(origin, node.screen_rect()).dilate(px(2.));
                window.paint_quad(
                    fill(b, Hsla::transparent_black())
                        .border_widths(px(1.))
                        .border_color(rgb(0xffb338)),
                );
            }
            if layers.port_anchors
                && let Some(rect) = world
            {
                source.for_each_node_port(node.id, &mut |port| {
                    if let Some(anchor) = view.port_anchor(source, port.id) {
                        let x = (anchor.point.x - rect.origin.x) * frame.viewport.zoom
                            + node.screen_top_left.x;
                        let y = (anchor.point.y - rect.origin.y) * frame.viewport.zoom
                            + node.screen_top_left.y;
                        let location = origin + point(px(x - 3.), px(y - 3.));
                        window.paint_quad(
                            fill(Bounds::new(location, size(px(6.), px(6.))), rgb(0xaff343))
                                .corner_radii(px(3.))
                                .border_widths(px(1.))
                                .border_color(rgb(0x203500)),
                        );
                    }
                });
            }
            if layers.lod_badges {
                let name = match node.lod {
                    NodeLod::Full => "Full",
                    NodeLod::Compact => "Compact",
                    NodeLod::Overview => "Overview",
                };
                tag(
                    view_to_window(origin, node.screen_top_left) + point(px(3.), px(3.)),
                    [name.into()],
                    window,
                    cx,
                );
            }
        }
    }
    if layers.hit_rects {
        let hits = &frame.hit_plan;
        for rect in hits
            .label_debug_rects()
            .chain(hits.adornment_debug_rects())
            .chain(hits.host_part_debug_rects())
            .chain(hits.overlay_debug_rects())
        {
            outline(rect, 0xff58ba, window);
        }
        for node in frame.backdrop_nodes.iter().chain(&frame.foreground_nodes) {
            outline(node.screen_rect(), 0xff58ba, window);
        }
        for h in &frame.connect_handles {
            let r = px(h.hit_radius_px);
            let b = Bounds::new(
                view_to_window(origin, h.screen_pos) - point(r, r),
                size(r * 2., r * 2.),
            );
            window.paint_quad(
                fill(b, Hsla::transparent_black())
                    .corner_radii(r)
                    .border_widths(px(1.))
                    .border_color(rgb(0xff58ba)),
            );
        }
    }
    if layers.label_obstacles {
        for &rect in labels.values().flatten() {
            outline(rect, 0xffb338, window);
        }
    }
    if layers.stats_hud {
        let d = engine.diagnostics();
        let stats = frame.stats();
        let safe = engine.safe_viewport_rect(frame.viewport_size);
        let lines = [
            format!(
                "Nodes  {} mounted   {} culled   {} total",
                stats.mounted_nodes, stats.culled_nodes, d.total_nodes
            ),
            format!(
                "Edges  {} painted   {} dirty   {} routes",
                stats.routed_edges, d.dirty_edges, d.cached_routes
            ),
            format!(
                "{:.0}%   {:?}   Sync {:?}",
                frame.viewport.zoom * 100.,
                frame.lod,
                d.last_sync_kind
            ),
            format!(
                "Tick {}   Visual {}   Cache {} nodes / {} ports",
                d.needs_tick.needs_tick(),
                d.needs_tick.needs_visual_frame(),
                d.measured_nodes,
                d.measured_ports
            ),
        ];
        tag(
            view_to_window(origin, safe.origin) + point(px(10.), px(10.)),
            lines,
            window,
            cx,
        );
    }
}
