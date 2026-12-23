use super::drop_preview::{circle, faded, line, paint_drop_preview, plus};
use super::{ScreenPoint, Wire, opacity, positive, view_rect_to_window, view_to_window};
use crate::backend::{
    App, BorderStyle, Bounds, Corners, Edges, Hsla, PaintQuad, PathBuilder, Pixels, Point, Window,
    fill, point, px,
};
use crate::{CanvasAppearance, CanvasTheme, EdgeHalo, EdgeStyle};
use jellyflow::{
    EdgeMarkerKind, EdgeVisualOptions, EdgeVisualRole, FramePlan, HitTarget, MAX_STROKE_WIDTH_PX,
    ViewRect, ViewSize,
    paint::{InteractionOverlayScene, OverlayLayer as L, OverlayPrimitive as P},
    resolve_edge_visual_spec,
};

pub(super) fn overlay_line_color(theme: &CanvasTheme, layer: L, opacity: f32) -> Hsla {
    let base = if layer == L::Handles {
        theme.handle_fill
    } else {
        theme.guide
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
        theme.handle_fill
    } else {
        theme.handle_stroke
    };
    faded(base, opacity)
}

fn paint_layer(
    origin: ScreenPoint,
    scene: &InteractionOverlayScene,
    layer: L,
    theme: &CanvasTheme,
    window: &mut Window,
) {
    for &primitive in scene.layer(layer) {
        match primitive {
            P::Wash { rect, opacity, .. } => window.paint_quad(
                fill(
                    view_rect_to_window(origin, rect),
                    faded(theme.background, opacity),
                )
                .corner_radii(px(6.)),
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
                    theme.background
                } else if focus {
                    theme.edge_selected
                } else {
                    theme.edge_hover
                };
                window.paint_quad(
                    fill(view_rect_to_window(origin, rect), Hsla::transparent_black())
                        .corner_radii(px(if focus { 10. } else { 7. }))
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
                fill(view_rect_to_window(origin, rect), theme.marquee_fill)
                    .corner_radii(px(radius))
                    .border_widths(px(width))
                    .border_color(theme.marquee_stroke),
            ),
            P::DashedRect { rect, opacity, .. } => window.paint_quad(PaintQuad {
                bounds: view_rect_to_window(origin, rect),
                corner_radii: Corners::all(px(0.)),
                background: Hsla::transparent_black().into(),
                border_widths: Edges::all(px(1.)),
                border_color: faded(theme.edge_selected, opacity),
                border_style: BorderStyle::Dashed,
            }),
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
                    draw(PathBuilder::stroke(px(7.)), faded(theme.cut_line, 0.24));
                    draw(
                        PathBuilder::stroke(px(2.2)).dash_array(&[px(7.), px(5.)]),
                        theme.cut_line,
                    );
                } else {
                    if closed {
                        draw(PathBuilder::fill(), theme.lasso_fill);
                    }
                    draw(PathBuilder::stroke(px(1.75)), theme.lasso_stroke);
                }
            }
            P::KnifeTip { center, radius } => window.paint_quad(
                fill(circle(origin, center, radius), theme.cut_line).corner_radii(px(radius)),
            ),
            P::Halo {
                center,
                radius,
                opacity,
                target,
            } => {
                let color = if matches!(target, HitTarget::Bend(_)) {
                    theme.handle_fill
                } else {
                    theme.handle_stroke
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
                    (theme.handle_stroke, theme.handle_fill)
                } else {
                    (theme.handle_fill, theme.handle_stroke)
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
    appearance: &CanvasAppearance,
    window: &mut Window,
) {
    paint_layer(
        bounds.origin,
        scene,
        L::BackdropWash,
        &appearance.theme,
        window,
    );
}

pub(in crate::shared) struct OverlayPaintContext<'a> {
    pub bounds: Bounds<Pixels>,
    pub frame: &'a FramePlan,
    pub appearance: &'a CanvasAppearance,
    pub preview_style: Option<EdgeStyle>,
    pub edge_anim_phase: f32,
    pub reduce_motion: bool,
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
        preview_style,
        edge_anim_phase,
        reduce_motion,
        show_drop_preview,
        scene,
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
        paint_layer(origin, scene, layer, theme, window);
    }
    if show_drop_preview {
        paint_drop_preview(origin, drop_scene, appearance, window, cx);
    }
    // 3. Active connection wire preview (honoring custom colors, gradients, dashes, and animation).
    if let Some(conn) = &presentation.connection_preview
        && let Some(path) = &conn.path
    {
        let custom_style = preview_style.unwrap_or_default();
        let valid = conn
            .target
            .as_ref()
            .map(|(_, decision)| decision.is_allowed());
        let color = match valid {
            Some(false) => theme.connection_invalid,
            Some(true) => custom_style.color.unwrap_or(theme.connection_valid),
            None => custom_style.color.unwrap_or(theme.edge_selected),
        };
        let target_color = if valid == Some(false) {
            None
        } else {
            custom_style.target_color
        };
        let stroke_width = positive(custom_style.width)
            .unwrap_or(2.6)
            .min(MAX_STROKE_WIDTH_PX);
        let default_dash = if valid == Some(true) {
            None
        } else {
            Some((6.0, 4.0))
        };
        let mut options = EdgeVisualOptions::default();
        options.role = if valid == Some(false) {
            EdgeVisualRole::Dimmed
        } else {
            EdgeVisualRole::Default
        };
        options.animated = custom_style.animated.unwrap_or(false);
        options.speed_px_per_sec = custom_style.speed.unwrap_or(36.0);
        options.elapsed_secs = f64::from(edge_anim_phase);
        options.reduce_motion = reduce_motion;
        options.dash = custom_style.dash.or_else(|| default_dash.map(Some));
        let spec = resolve_edge_visual_spec(options).expect("valid unit zoom");
        let wire = Wire {
            style: custom_style,
            bg_fill: theme.background,
            color,
            target: target_color,
            width: stroke_width,
            end_width: positive(custom_style.end_width).map(|width| width.min(MAX_STROKE_WIDTH_PX)),
            halo: Some(
                EdgeHalo::new(Hsla {
                    a: opacity(color.a) * 0.24,
                    ..color
                })
                .with_width(5.0),
            ),
            dash: spec.dash,
            phase: 0.,
            source_marker: EdgeMarkerKind::None,
            target_marker: EdgeMarkerKind::None,
            target_marker_backoff: 0.0,
            hide_markers: false,
            simplified: false,
        };
        let (wire, animated) = wire.finalize_ink(spec.moving, spec.phase_px);
        preview_animated =
            wire.paint(bounds, viewport, path.into(), (&[], &[]), strokes, window) && animated;
    }

    for layer in [L::Marquee, L::Lasso, L::Knife, L::GroupResize, L::Handles] {
        paint_layer(origin, scene, layer, theme, window);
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
        let a = opacity(item.opacity);
        let tint = if item.is_container {
            theme.edge_proxied
        } else {
            theme.edge_structural
        };
        let bg = Hsla {
            a: a * if item.is_container { 0.06 } else { 0.17 },
            ..tint
        };
        window.paint_quad(
            fill(view_rect_to_window(bounds.origin, rect), bg)
                .corner_radii(px(7. * item.scale))
                .border_widths(px(1.5))
                .border_color(Hsla {
                    a: a * tint.a,
                    ..tint
                }),
        );
    }
}

#[derive(Default)]
pub(in crate::shared) struct IndicatorBuffers {
    pub items: Vec<jellyflow::OffscreenIndicatorItem>,
    measured: Vec<ViewSize>,
    obstacles: Vec<ViewRect>,
}

impl IndicatorBuffers {
    pub fn prepare(&mut self, frame: &FramePlan, safe: ViewRect, scale: f32) {
        self.measured.clear();
        self.measured
            .extend(frame.offscreen_indicators().iter().map(|item| {
                let size = item.screen_rect.size;
                ViewSize::new(size.width * scale, size.height * scale)
            }));
        frame.place_offscreen_indicators_into(
            safe,
            &self.measured,
            &mut self.items,
            &mut self.obstacles,
        );
    }
}

pub(in crate::shared) fn paint_indicators(
    origin: Point<Pixels>,
    frame: &FramePlan,
    placed: &IndicatorBuffers,
    appearance: &CanvasAppearance,
    hits: &mut jellyflow::FrameHits,
    window: &mut Window,
    cx: &mut App,
) {
    let theme = &appearance.theme;
    let scale = appearance.resolved_ui_scale(window);
    for (item, original) in placed.items.iter().zip(frame.offscreen_indicators()) {
        let hovered =
            frame.presentation.hovered_target == HitTarget::OffscreenIndicator(item.representative);
        let (bg, fg) = if item.includes_selected || hovered {
            (theme.edge_selected, theme.background)
        } else {
            (theme.edge_label_bg, theme.edge_label_text)
        };
        let rect = item.screen_rect;
        if !rect.is_positive_finite() {
            continue;
        }
        let width = rect.size.width;
        let height = rect.size.height;
        let scale = scale
            .min(width / original.screen_rect.size.width)
            .min(height / original.screen_rect.size.height);
        hits.push_offscreen_indicator(item.representative, rect);
        let count = super::debug::shape(item.count.to_string(), 12. * scale, fg, window);
        let pill = view_rect_to_window(origin, rect);
        window.paint_quad(
            fill(pill, bg)
                .corner_radii(px(height * 0.5))
                .border_color(if item.includes_selected || hovered {
                    theme.edge_selected
                } else {
                    theme.edge_label_border
                })
                .border_widths(px(if hovered { 2. } else { 1. } * scale)),
        );
        let d = item.direction;
        let arrow_right = d.x > 0.;
        let center = pill.origin
            + point(
                px(if arrow_right {
                    width - 11. * scale
                } else {
                    11. * scale
                }),
                px(height * 0.5),
            );
        let at = |along: f32, side: f32| {
            let (along, side) = (along * scale, side * scale);
            center + point(px(d.x * along - d.y * side), px(d.y * along + d.x * side))
        };
        let mut arrow = super::stroke::stroke_builder(2. * scale, crate::StrokeCap::Round);
        arrow.move_to(at(-2.5, -4.));
        arrow.line_to(at(2.5, 0.));
        arrow.line_to(at(-2.5, 4.));
        if let Ok(path) = arrow.build() {
            window.paint_path(path, fg);
        }
        let pos = pill.origin
            + point(
                px((width - count.width.as_f32()) * 0.5
                    + if arrow_right { -7. } else { 7. } * scale),
                px(height * 0.5 - 8. * scale),
            );
        let _ = count.paint(
            pos,
            px(16. * scale),
            crate::backend::TextAlign::Left,
            None,
            window,
            cx,
        );
    }
}
