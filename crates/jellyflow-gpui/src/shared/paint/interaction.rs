use super::drop_preview::{circle, faded, line, paint_drop_preview, plus};
use super::{ScreenPoint, Wire, view_rect_to_window, view_to_window};
use crate::backend::{App, Bounds, Hsla, PathBuilder, Pixels, Point, Window, fill, px};
use crate::{CanvasAppearance, CanvasTheme};
use jellyflow::{
    FramePlan, HitTarget, ResolvedEdgeInk, ViewRect, ViewSize,
    paint::{InteractionOverlayScene, OverlayLayer as L, OverlayPrimitive as P},
};

pub(super) fn overlay_line_color(theme: &CanvasTheme, layer: L, opacity: f32) -> Hsla {
    let base = if layer == L::Handles {
        theme.interaction.handle_fill
    } else {
        theme.interaction.guide
    };
    faded(base, opacity)
}

pub(super) fn overlay_plus_color(
    theme: &CanvasTheme,
    filled: bool,
    hot: bool,
    opacity: f32,
) -> Hsla {
    let base = if filled || hot {
        theme.interaction.handle_fill
    } else {
        theme.interaction.handle_stroke
    };
    faded(base, opacity)
}

pub(super) fn group_resize_path(
    bounds: Bounds<Pixels>,
    dash: (f32, f32),
) -> Option<crate::backend::Path> {
    let mut path = PathBuilder::stroke(px(1.)).dash_array(&[px(dash.0), px(dash.1)]);
    path.move_to(bounds.origin);
    path.line_to(bounds.top_right());
    path.line_to(bounds.bottom_right());
    path.line_to(bounds.bottom_left());
    path.close();
    path.build().ok()
}

fn paint_layer(
    origin: ScreenPoint,
    scene: &InteractionOverlayScene,
    hints: &jellyflow::FrameHits,
    layer: L,
    theme: &CanvasTheme,
    window: &mut Window,
) {
    for &primitive in scene.layer(layer) {
        match primitive {
            P::Wash { rect, opacity, .. } => window.paint_quad(
                fill(
                    view_rect_to_window(origin, rect),
                    faded(theme.surface.background, opacity),
                )
                .corner_radii(px(primitive
                    .node_corner_radius(hints)
                    .unwrap_or_else(|| jellyflow::concentric_radius_for_rect(6., 0., rect)))),
            ),
            P::Ring {
                rect,
                width,
                opacity,
                focus,
                background,
                ..
            } => {
                let color = if background {
                    theme.surface.background
                } else if focus {
                    theme.interaction.focus
                } else {
                    theme.interaction.hover
                };
                window.paint_quad(
                    fill(view_rect_to_window(origin, rect), Hsla::transparent_black())
                        .corner_radii(px(primitive.node_corner_radius(hints).unwrap_or_else(
                            || {
                                jellyflow::concentric_radius_for_rect(
                                    if focus { 10. } else { 7. },
                                    0.,
                                    rect,
                                )
                            },
                        )))
                        .border_widths(px(width))
                        .border_color(faded(color, opacity)),
                );
            }
            P::Line {
                start,
                end,
                width,
                opacity,
            } => line(
                view_to_window(origin, start),
                view_to_window(origin, end),
                width,
                overlay_line_color(theme, layer, opacity),
                window,
            ),
            P::Marquee {
                rect,
                radius,
                width,
            } => window.paint_quad(
                fill(
                    view_rect_to_window(origin, rect),
                    theme.interaction.marquee_fill,
                )
                .corner_radii(px(radius))
                .border_widths(px(width))
                .border_color(theme.interaction.marquee_stroke),
            ),
            P::DashedRect {
                rect,
                opacity,
                dash,
            } => {
                let bounds = view_rect_to_window(origin, rect);
                if let Some(path) = group_resize_path(bounds, dash) {
                    window.paint_path(path, faded(theme.edges.selected, opacity));
                }
            }
            P::Polyline { start, len, closed } => {
                let pts = &scene.points[start..start + len];
                let mut draw = |mut builder: PathBuilder, color: Hsla| {
                    builder.move_to(view_to_window(origin, pts[0]));
                    for &p in &pts[1..] {
                        builder.line_to(view_to_window(origin, p));
                    }
                    if closed {
                        builder.close();
                    }
                    if let Ok(path) = builder.build() {
                        window.paint_path(path, color);
                    }
                };
                if layer == L::Knife {
                    draw(
                        PathBuilder::stroke(px(7.)),
                        faded(theme.interaction.cut_line, 0.24),
                    );
                    draw(
                        PathBuilder::stroke(px(2.2)).dash_array(&[px(7.), px(5.)]),
                        theme.interaction.cut_line,
                    );
                } else {
                    if closed {
                        draw(PathBuilder::fill(), theme.interaction.lasso_fill);
                    }
                    draw(
                        PathBuilder::stroke(px(1.75)),
                        theme.interaction.lasso_stroke,
                    );
                }
            }
            P::KnifeTip { center, radius } => window.paint_quad(
                fill(circle(origin, center, radius), theme.interaction.cut_line)
                    .corner_radii(px(radius)),
            ),
            P::Halo {
                center,
                radius,
                opacity,
                target,
            } => {
                let color = if matches!(target, HitTarget::Bend(_)) {
                    theme.interaction.handle_fill
                } else {
                    theme.interaction.handle_stroke
                };
                window.paint_quad(
                    fill(circle(origin, center, radius), faded(color, opacity))
                        .corner_radii(px(radius)),
                );
            }
            P::Handle {
                center,
                radius,
                corner_radius,
                width,
                hot,
                filled,
                opacity,
                ..
            } => {
                let (bg, border) = if filled || hot {
                    (
                        theme.interaction.handle_stroke,
                        theme.interaction.handle_fill,
                    )
                } else {
                    (
                        theme.interaction.handle_fill,
                        theme.interaction.handle_stroke,
                    )
                };
                window.paint_quad(
                    fill(circle(origin, center, radius), faded(bg, opacity))
                        .corner_radii(px(corner_radius))
                        .border_widths(px(width))
                        .border_color(faded(border, opacity)),
                );
            }
            P::Plus {
                center,
                arm,
                opacity,
                hot,
                filled,
            } => plus(
                view_to_window(origin, center),
                arm,
                1.5,
                overlay_plus_color(theme, filled, hot, opacity),
                window,
            ),
            _ => {}
        }
    }
}

pub(in crate::shared) fn paint_backdrop_dim(
    bounds: Bounds<Pixels>,
    scene: &InteractionOverlayScene,
    hints: &jellyflow::FrameHits,
    appearance: &CanvasAppearance,
    window: &mut Window,
) {
    paint_layer(
        bounds.origin,
        scene,
        hints,
        L::BackdropWash,
        &appearance.theme,
        window,
    );
}

pub(in crate::shared) struct OverlayPaintContext<'a> {
    pub hints: &'a jellyflow::FrameHits,
    pub bounds: Bounds<Pixels>,
    pub frame: &'a FramePlan,
    pub appearance: &'a CanvasAppearance,
    pub preview_ink: Option<&'a ResolvedEdgeInk<Hsla>>,
    pub show_drop_preview: bool,
    pub scene: &'a InteractionOverlayScene,
    pub drop_scene: &'a jellyflow::paint::DropPreviewScene,
    pub strokes: &'a mut super::StrokeBuffers,
}

pub(in crate::shared) fn paint_overlays(
    context: OverlayPaintContext<'_>,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let OverlayPaintContext {
        bounds,
        frame,
        appearance,
        preview_ink,
        show_drop_preview,
        scene,
        hints,
        drop_scene,
        strokes,
    } = context;
    let viewport = frame.viewport;
    let presentation = &frame.presentation;
    if !viewport.is_valid() {
        return false;
    }
    let origin = bounds.origin;
    let theme = &appearance.theme;
    let mut preview_animated = false;
    for layer in [L::ForegroundWash, L::NodeRings, L::Guides] {
        paint_layer(origin, scene, hints, layer, theme, window);
    }
    if show_drop_preview {
        paint_drop_preview(origin, drop_scene, appearance, window, cx);
    }
    // 3. Active connection wire preview (honoring custom colors, gradients, dashes, and animation).
    if let Some(conn) = &presentation.connection_preview
        && let Some(path) = &conn.path
        && let Some(ink) = preview_ink
    {
        preview_animated =
            Wire(*ink).paint(bounds, viewport, path.into(), (&[], &[]), strokes, window)
                && ink.moving;
    }

    for layer in [L::Marquee, L::Lasso, L::Knife, L::GroupResize, L::Handles] {
        paint_layer(origin, scene, hints, layer, theme, window);
    }
    preview_animated
}

#[cfg(test)]
pub(in crate::shared) fn shell_rect(item: &jellyflow::ExitingNodeItem) -> ViewRect {
    item.scaled_screen_rect()
}

// Paint snapshots directly. Their graph rows and native element identities can be gone.
pub(in crate::shared) fn paint_exiting_nodes(
    bounds: Bounds<Pixels>,
    frame: &FramePlan,
    theme: &CanvasTheme,
    window: &mut Window,
) {
    for item in &frame.exiting_nodes {
        let rect = item.scaled_screen_rect();
        if !rect.is_positive_finite() || item.opacity <= 0. {
            continue;
        }
        let style = jellyflow::resolve_exiting_node_style(item, theme, super::scale_alpha);
        window.paint_quad(
            fill(view_rect_to_window(bounds.origin, rect), style.fill)
                .corner_radii(px(style.corner_radius_px))
                .border_widths(px(style.border_width_px))
                .border_color(style.border),
        );
    }
}

#[derive(Default)]
pub(in crate::shared) struct IndicatorBuffers {
    pub items: Vec<jellyflow::OffscreenIndicatorItem>,
    measured: Vec<ViewSize>,
    captions: Vec<Option<crate::backend::ShapedLine>>,
    obstacles: Vec<ViewRect>,
}

impl IndicatorBuffers {
    pub fn prepare(
        &mut self,
        frame: &FramePlan,
        safe: ViewRect,
        measure: impl Fn(
            &jellyflow::OffscreenIndicatorItem,
        ) -> (ViewSize, Option<crate::backend::ShapedLine>),
        hits: &mut jellyflow::FrameHits,
        chrome: &[ViewRect],
    ) {
        self.captions.clear();
        hits.use_native_indicators();
        if !safe.is_positive_finite() {
            self.items.clear();
            self.items.extend_from_slice(frame.offscreen_indicators());
            for item in &self.items {
                hits.suppress_offscreen_indicator(item.representative);
            }
            return;
        }
        self.measured.clear();
        for (size, caption) in frame.offscreen_indicators().iter().map(measure) {
            self.measured.push(size);
            self.captions.push(caption);
        }
        frame.place_offscreen_indicators_with_hits_into(
            safe,
            &self.measured,
            hits,
            chrome,
            &mut self.items,
            &mut self.obstacles,
        );
        for (item, size) in self.items.iter().zip(&self.measured) {
            if !size.is_positive_finite()
                || item.screen_rect.size.width + 0.01 < size.width
                || item.screen_rect.size.height + 0.01 < size.height
                || item.screen_rect.left() < safe.left()
                || item.screen_rect.top() < safe.top()
                || item.screen_rect.right() > safe.right()
                || item.screen_rect.bottom() > safe.bottom()
            {
                hits.suppress_offscreen_indicator(item.representative);
            } else {
                frame.publish_indicator_bounds(hits, item, chrome);
            }
        }
    }
}

fn caption_size(
    line: &crate::backend::ShapedLine,
    style: &jellyflow::OffscreenIndicatorStyle,
    scale: f32,
) -> ViewSize {
    ViewSize::new(
        line.width.as_f32(),
        style.font_size_px.max(1.) * 4. / 3. * scale,
    )
}

fn indicator_caption(
    count: usize,
    style: &jellyflow::OffscreenIndicatorStyle,
    scale: f32,
    color: Hsla,
    window: &Window,
) -> Option<crate::backend::ShapedLine> {
    (count > 1 || style.show_single_count).then(|| {
        super::debug::shape(
            count.to_string(),
            style.font_size_px.max(1.) * scale,
            color,
            window,
        )
    })
}

pub(in crate::shared) fn measure_indicator(
    item: &jellyflow::OffscreenIndicatorItem,
    frame: &FramePlan,
    appearance: &CanvasAppearance,
    window: &Window,
) -> (ViewSize, Option<crate::backend::ShapedLine>) {
    let style = &appearance.indicator_style;
    let scale = appearance.resolved_ui_scale(window);
    let (_, fg, _) = indicator_colors(item, frame, appearance);
    let line = indicator_caption(item.count, style, scale, fg, window);
    let size = line.as_ref().map(|line| caption_size(line, style, scale));
    let geometry = jellyflow::resolve_indicator_geometry(item, size, style, scale);
    (geometry.pill_rect.size, line)
}

fn indicator_colors(
    item: &jellyflow::OffscreenIndicatorItem,
    frame: &FramePlan,
    appearance: &CanvasAppearance,
) -> (Hsla, Hsla, bool) {
    let theme = &appearance.theme;
    let hovered =
        frame.presentation.hovered_target == HitTarget::OffscreenIndicator(item.representative);
    if item.includes_selected || hovered {
        (theme.edges.selected, theme.surface.background, hovered)
    } else {
        (theme.labels.background, theme.labels.text, hovered)
    }
}

pub(in crate::shared) fn paint_indicators(
    origin: Point<Pixels>,
    frame: &FramePlan,
    placed: &IndicatorBuffers,
    appearance: &CanvasAppearance,
    window: &mut Window,
    cx: &mut App,
) {
    let theme = &appearance.theme;
    let scale = appearance.resolved_ui_scale(window);
    let style = &appearance.indicator_style;
    for (item, count) in placed.items.iter().zip(&placed.captions) {
        let (bg, fg, hovered) = indicator_colors(item, frame, appearance);
        if frame.hit_plan.indicator_bounds(item).is_none() {
            continue;
        }
        let size = count.as_ref().map(|line| caption_size(line, style, scale));
        let geometry = jellyflow::resolve_indicator_geometry(item, size, style, scale);
        let rect = geometry.pill_rect;
        let ViewSize { width, height } = rect.size;
        let pill = view_rect_to_window(origin, rect);
        window.paint_quad(
            fill(pill, bg)
                .corner_radii(px(
                    (style.corner_radius_px.max(0.) * scale).min(height.min(width) * 0.5)
                ))
                .border_color(if item.includes_selected || hovered {
                    theme.edges.selected
                } else {
                    theme.labels.border
                })
                .border_widths(px(if hovered { 2. } else { 1. } * scale)),
        );
        let [a, b, c] = geometry.arrow.map(|p| view_to_window(origin, p));
        let mut arrow = super::stroke::stroke_builder(2. * scale, crate::StrokeCap::Round);
        arrow.move_to(a);
        arrow.line_to(b);
        arrow.line_to(c);
        if let Ok(path) = arrow.build() {
            window.paint_path(path, fg);
        }
        if let (Some(count), Some(pos), Some(size)) = (count, geometry.caption_origin, size) {
            let _ = count.paint(
                view_to_window(origin, pos),
                px(size.height),
                crate::backend::TextAlign::Left,
                None,
                window,
                cx,
            );
        }
    }
}
