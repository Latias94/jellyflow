//! Paint-only diagnostics. These primitives never enter GPUI layout or the hit plan.
use super::{ScreenPoint, view_rect_to_window, view_to_window};
use crate::backend::{
    App, Bounds, FontWeight, Hsla, ShapedLine, TextAlign, TextRun, Window, fill, point, px, rgb,
    size,
};
use jellyflow::{CanvasEngine, DebugOverlayLayers, FramePlan, GraphSource, ViewRect};

pub(super) fn shape(text: String, font_size: f32, color: Hsla, window: &Window) -> ShapedLine {
    let mut font = window.text_style().font();
    static TABULAR: std::sync::LazyLock<crate::backend::FontFeatures> =
        std::sync::LazyLock::new(crate::backend::tabular_features);
    font.features = TABULAR.clone();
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
    pub scale: f32,
    pub layers: DebugOverlayLayers,
    pub origin: ScreenPoint,
    pub engine: &'a CanvasEngine,
    pub frame: &'a FramePlan,
    pub labels: &'a jellyflow::paint::EdgeLabelPassScratch,
    pub source: &'a dyn GraphSource,
}

fn tag(
    scale: f32,
    origin: ScreenPoint,
    lines: impl IntoIterator<Item = String>,
    window: &mut Window,
    cx: &mut App,
) {
    let lines: Vec<_> = lines
        .into_iter()
        .map(|text| shape(text, 11. * scale, rgb(0xf0f9ff).into(), window))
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
            Bounds::new(
                origin,
                size(
                    px(w + 14. * scale),
                    px((lines.len() as f32 * 16. + 6.) * scale),
                ),
            ),
            bg,
        )
        .corner_radii(px(5. * scale)),
    );
    for (i, line) in lines.iter().enumerate() {
        let pos = origin + point(px(7. * scale), px((3. + 16. * i as f32) * scale));
        let _ = line.paint(pos, px(16. * scale), TextAlign::Left, None, window, cx);
    }
}

pub(in crate::shared) fn paint_debug(context: DebugPaint<'_>, window: &mut Window, cx: &mut App) {
    let DebugPaint {
        scale,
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
    let scene = engine.build_debug_overlay_scene(
        source,
        frame,
        layers,
        frame
            .edge_plan
            .resting_edges
            .iter()
            .chain(&frame.edge_plan.elevated_edges)
            .filter_map(|item| item.authored_edge())
            .flat_map(|edge| labels.knockouts_for_edge(edge).iter().copied()),
    );
    for rect in scene.spatial_bounds {
        outline(rect, 0x16c9cb, window);
    }
    for rect in scene.label_obstacles {
        outline(rect, 0xffb338, window);
    }
    for anchor in scene.port_anchors {
        let location = view_to_window(origin, anchor) - point(px(3.), px(3.));
        window.paint_quad(
            fill(Bounds::new(location, size(px(6.), px(6.))), rgb(0xaff343))
                .corner_radii(px(3.))
                .border_widths(px(1.))
                .border_color(rgb(0x203500)),
        );
    }
    for badge in scene.lod_badges {
        tag(
            scale,
            view_to_window(origin, badge.position),
            [badge.label.into()],
            window,
            cx,
        );
    }
    for rect in scene.hit_rects {
        outline(rect, 0xff58ba, window);
    }
    for circle in scene.hit_circles {
        let r = px(circle.radius_px);
        let bounds = Bounds::new(
            view_to_window(origin, circle.center) - point(r, r),
            size(r * 2., r * 2.),
        );
        window.paint_quad(
            fill(bounds, Hsla::transparent_black())
                .corner_radii(r)
                .border_widths(px(1.))
                .border_color(rgb(0xff58ba)),
        );
    }
    if !scene.stats_lines.is_empty() {
        let safe = engine.safe_viewport_rect(frame.viewport_size);
        tag(
            scale,
            view_to_window(origin, safe.origin) + point(px(10.), px(10.)),
            scene.stats_lines,
            window,
            cx,
        );
    }
}
