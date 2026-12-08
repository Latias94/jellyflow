//! Vector painting primitives for background grids, Phase B edges, semantic overlays, and
//! interactive minimaps.

use gpui_kit::{
    BorderStyle, Bounds, Corners, Edges, Hsla, PaintQuad, PathBuilder, Pixels, Point, Size, Window,
    fill, point, px, size,
};
use jellyflow::{
    AlignmentAxis, AlignmentGuide, BranchSide, CanvasPoint, CanvasRect, CanvasView, DropIntent,
    DropPreview, EdgeFlattenOptions, EdgeId, EdgeKind, EdgeMarkerKind, EdgePaintItem,
    EdgePaintPlan, EdgePath, EdgePathAnchor, GraphSource, InteractionPresentation, MiniMapOptions,
    MiniMapProjection, NodeEmphasis, NodeId, PathCommand, RenderLayoutPlan, ViewPoint, ViewRect,
    ViewSize, ViewportTransform, build_minimap_scene, flatten_edge_path,
};
use rustc_hash::FxHashMap;

use crate::node::{EdgeStyle, MiniMapNodeStyle};
use crate::source::{CanvasAppearance, CanvasTheme, GridStyle, MiniMapPlacement};

/// Converts a canvas-space point into window-space pixels using `viewport` and `origin`.
#[inline]
pub(crate) fn canvas_to_window(
    origin: Point<Pixels>,
    viewport: ViewportTransform,
    pt: CanvasPoint,
) -> Option<Point<Pixels>> {
    let view = viewport.screen_point_for_canvas(pt)?;
    Some(point(origin.x + px(view.x), origin.y + px(view.y)))
}

/// Converts a view-local point (relative to the canvas element top-left) into window-space pixels.
#[inline]
pub(crate) fn view_to_window(origin: Point<Pixels>, pt: ViewPoint) -> Point<Pixels> {
    point(origin.x + px(pt.x), origin.y + px(pt.y))
}

/// Computes the view-local minimap panel rectangle inside a canvas of `viewport_size`.
#[must_use]
pub(crate) fn minimap_panel_rect(
    viewport_size: ViewSize,
    appearance: &CanvasAppearance,
) -> Option<ViewRect> {
    let min_w = if appearance.minimap_min_viewport.0.is_finite() {
        appearance.minimap_min_viewport.0.max(120.0)
    } else {
        120.0
    };
    let min_h = if appearance.minimap_min_viewport.1.is_finite() {
        appearance.minimap_min_viewport.1.max(90.0)
    } else {
        90.0
    };
    if appearance.minimap == MiniMapPlacement::Hidden
        || !viewport_size.is_positive_finite()
        || viewport_size.width < min_w
        || viewport_size.height < min_h
    {
        return None;
    }
    let margin = appearance.minimap_margin_px.max(4.0);
    let max_w = (viewport_size.width - margin * 2.0).max(0.0);
    let max_h = (viewport_size.height - margin * 2.0).max(0.0);
    let width = appearance.minimap_size.0.min(max_w);
    let height = appearance.minimap_size.1.min(max_h);
    if width < 48.0 || height < 36.0 {
        return None;
    }
    let origin = match appearance.minimap {
        MiniMapPlacement::BottomRight => ViewPoint::new(
            viewport_size.width - width - margin,
            viewport_size.height - height - margin,
        ),
        MiniMapPlacement::BottomLeft => {
            ViewPoint::new(margin, viewport_size.height - height - margin)
        }
        MiniMapPlacement::TopRight => ViewPoint::new(viewport_size.width - width - margin, margin),
        MiniMapPlacement::TopLeft => ViewPoint::new(margin, margin),
        MiniMapPlacement::Hidden => return None,
    };
    Some(ViewRect::new(origin, ViewSize::new(width, height)))
}

/// Paints the infinite canvas background color and zoom-adaptive grid pattern.
pub(crate) fn paint_background_and_grid(
    bounds: Bounds<Pixels>,
    viewport: ViewportTransform,
    appearance: &CanvasAppearance,
    window: &mut Window,
) {
    window.paint_quad(fill(bounds, appearance.theme.background));

    if appearance.grid == GridStyle::None || !viewport.is_valid() {
        return;
    }
    let raw_spacing = appearance.grid_spacing;
    if !raw_spacing.is_finite() || raw_spacing <= 0.0 {
        return;
    }
    let base_step = raw_spacing.max(8.0);
    let mut screen_step = base_step * viewport.zoom;
    if !screen_step.is_finite() || screen_step <= 0.0 {
        return;
    }
    let mut guard = 0_u32;
    while screen_step < 14.0 && guard < 64 {
        screen_step *= 2.0;
        guard += 1;
    }
    guard = 0;
    while screen_step > 96.0 && guard < 64 {
        screen_step *= 0.5;
        guard += 1;
    }
    if !screen_step.is_finite() || screen_step < 6.0 {
        return;
    }

    let canvas_step = screen_step / viewport.zoom;
    let width = bounds.size.width.as_f32();
    let height = bounds.size.height.as_f32();
    if width <= 0.0 || height <= 0.0 {
        return;
    }

    let ox = (viewport.pan.x * viewport.zoom).rem_euclid(screen_step);
    let oy = (viewport.pan.y * viewport.zoom).rem_euclid(screen_step);
    let origin = bounds.origin;
    let color = appearance.theme.grid;
    let _ = canvas_step;

    match appearance.grid {
        GridStyle::None => {}
        GridStyle::Dots => {
            let dot = (viewport.zoom * 1.6).clamp(1.2, 2.6);
            let half = dot * 0.5;
            let mut y = oy;
            while y < height {
                let mut x = ox;
                while x < width {
                    window.paint_quad(
                        fill(
                            Bounds::new(
                                point(origin.x + px(x - half), origin.y + px(y - half)),
                                size(px(dot), px(dot)),
                            ),
                            color,
                        )
                        .corner_radii(px(half)),
                    );
                    x += screen_step;
                }
                y += screen_step;
            }
        }
        GridStyle::Lines => {
            let mut x = ox;
            while x < width {
                window.paint_quad(fill(
                    Bounds::new(
                        point(origin.x + px(x), origin.y),
                        size(px(1.0), bounds.size.height),
                    ),
                    color,
                ));
                x += screen_step;
            }
            let mut y = oy;
            while y < height {
                window.paint_quad(fill(
                    Bounds::new(
                        point(origin.x, origin.y + px(y)),
                        size(bounds.size.width, px(1.0)),
                    ),
                    color,
                ));
                y += screen_step;
            }
        }
        GridStyle::Cross => {
            let arm = 3.5_f32;
            let mut y = oy;
            while y < height {
                let mut x = ox;
                while x < width {
                    window.paint_quad(fill(
                        Bounds::new(
                            point(origin.x + px(x - arm), origin.y + px(y - 0.5)),
                            size(px(arm * 2.0), px(1.0)),
                        ),
                        color,
                    ));
                    window.paint_quad(fill(
                        Bounds::new(
                            point(origin.x + px(x - 0.5), origin.y + px(y - arm)),
                            size(px(1.0), px(arm * 2.0)),
                        ),
                        color,
                    ));
                    x += screen_step;
                }
                y += screen_step;
            }
        }
    }
}

/// Paints Phase B resting and elevated edges from post-flush geometry using pre-resolved styles.
///
/// Returns `true` strictly when at least one edge that actually intersects the painted viewport
/// bounds requests flow animation with a finite non-zero speed.
#[allow(clippy::too_many_arguments)]
pub(crate) fn paint_edges(
    bounds: Bounds<Pixels>,
    view: &CanvasView,
    plan: &EdgePaintPlan,
    presentation: &InteractionPresentation,
    appearance: &CanvasAppearance,
    resolved_styles: &FxHashMap<EdgeId, EdgeStyle>,
    edge_anim_phase: f32,
    window: &mut Window,
) -> bool {
    let viewport = view.viewport;
    if !viewport.is_valid() {
        return false;
    }
    let base_width = (appearance.edge_stroke_width * viewport.zoom.sqrt()).clamp(1.25, 4.5);
    let mut any_animated = false;

    for item in plan.resting_edges.iter().chain(plan.elevated_edges.iter()) {
        let Some(path) = item.path.path(view) else {
            continue;
        };
        let marked_for_cut = presentation.cut_edges.contains(&item.edge);
        let splice_target = presentation
            .drop_preview
            .is_some_and(|p| p.target_edge == Some(item.edge));
        let custom_style = resolved_styles.get(&item.edge).copied().unwrap_or_default();
        if paint_single_edge(
            bounds,
            viewport,
            item,
            path,
            base_width,
            &appearance.theme,
            custom_style,
            marked_for_cut,
            splice_target,
            edge_anim_phase,
            window,
        ) {
            any_animated = true;
        }
    }
    any_animated
}

#[allow(clippy::too_many_arguments)]
fn paint_single_edge(
    bounds: Bounds<Pixels>,
    viewport: ViewportTransform,
    item: &EdgePaintItem,
    path: &EdgePath,
    base_width: f32,
    theme: &CanvasTheme,
    custom_style: EdgeStyle,
    marked_for_cut: bool,
    splice_target: bool,
    edge_anim_phase: f32,
    window: &mut Window,
) -> bool {
    let origin = bounds.origin;
    let default_color = if item.selected {
        theme.edge_selected
    } else if item.hovered {
        theme.edge_hover
    } else if item.proxied {
        theme.edge_proxied
    } else {
        match item.kind {
            EdgeKind::Structural => theme.edge_structural,
            EdgeKind::Flow => theme.edge_flow,
            EdgeKind::Reference => theme.edge_reference,
        }
    };
    let dimmed = item.emphasis == NodeEmphasis::Dimmed
        && !item.selected
        && !item.hovered
        && !marked_for_cut
        && !splice_target;
    let highlighted = item.emphasis == NodeEmphasis::Highlighted;

    let mut color = if marked_for_cut {
        theme.cut_edge
    } else if splice_target {
        theme.drop_splice
    } else {
        custom_style.stroke_color.unwrap_or(default_color)
    };
    let mut target_color = if marked_for_cut || splice_target {
        None
    } else {
        custom_style.target_color
    };
    if dimmed {
        color.a *= 0.20;
        if let Some(dst) = &mut target_color {
            dst.a *= 0.20;
        }
    }

    let edge_base_width = custom_style
        .stroke_width
        .filter(|w| w.is_finite() && *w > 0.0)
        .map_or(base_width, |w| (w * viewport.zoom.sqrt()).clamp(1.25, 6.0));
    let stroke_width = if marked_for_cut || splice_target {
        edge_base_width * 1.55
    } else if item.selected {
        edge_base_width * 1.45
    } else if item.hovered {
        edge_base_width * 1.25
    } else if dimmed {
        (edge_base_width * 0.85).max(1.0)
    } else if highlighted || item.kind == EdgeKind::Structural {
        edge_base_width * 1.15
    } else {
        edge_base_width
    };

    // Subtle selection/hover/cut/splice/emphasis halo for crisp readability over busy graphs.
    if item.selected || item.hovered || marked_for_cut || splice_target || highlighted {
        let halo_alpha = if marked_for_cut || splice_target {
            0.28
        } else if item.selected || item.hovered {
            0.22
        } else {
            0.14
        };
        let halo_color = Hsla {
            a: color.a * halo_alpha,
            ..color
        };
        paint_edge_stroke(
            bounds,
            viewport,
            path,
            stroke_width + 5.5,
            halo_color,
            None,
            0.0,
            window,
        );
    }

    let default_dash = if item.proxied {
        Some((4.0_f32, 4.0_f32))
    } else if item.kind == EdgeKind::Reference {
        Some((7.0_f32, 5.0_f32))
    } else {
        None
    };
    let mut dash = match custom_style.dash {
        Some(explicit) => explicit,
        None => default_dash,
    };
    let speed = custom_style.animation_speed_px_per_sec;
    let animated = custom_style.animated
        && !marked_for_cut
        && !dimmed
        && speed.is_finite()
        && speed.abs() > 1e-3;
    if animated && dash.is_none() {
        dash = Some((8.0_f32, 6.0_f32));
    }
    let dash_phase = if animated {
        -f64::from(edge_anim_phase) * f64::from(speed)
    } else {
        0.0
    };
    let visible_animated = animated && edge_intersects_bounds(bounds, viewport, path, stroke_width);

    if let Some(dst_color) = target_color {
        paint_gradient_edge_stroke(
            bounds,
            viewport,
            path,
            stroke_width,
            color,
            dst_color,
            dash,
            dash_phase,
            window,
        );
    } else {
        paint_edge_stroke(
            bounds,
            viewport,
            path,
            stroke_width,
            color,
            dash,
            dash_phase,
            window,
        );
    }

    let marker_scale = (viewport.zoom.sqrt() * 1.0).clamp(0.75, 1.35);
    if item.source_marker != EdgeMarkerKind::None
        && let Ok(sample) = path.sample(EdgePathAnchor::Source)
        && let Some(pt) = canvas_to_window(origin, viewport, sample.point)
    {
        // Source marker points backwards from the source-to-target tangent.
        let dir = (-sample.tangent.x, -sample.tangent.y);
        paint_marker(
            pt,
            dir,
            item.source_marker,
            color,
            stroke_width,
            marker_scale,
            window,
        );
    }

    if item.target_marker != EdgeMarkerKind::None
        && let Ok(sample) = path.sample(EdgePathAnchor::Target)
        && let Some(mut pt) = canvas_to_window(origin, viewport, sample.point)
    {
        let dir = (sample.tangent.x, sample.tangent.y);
        if item.target_marker_backoff_px > 0.0 {
            pt.x -= px(dir.0 * item.target_marker_backoff_px);
            pt.y -= px(dir.1 * item.target_marker_backoff_px);
        }
        paint_marker(
            pt,
            dir,
            item.target_marker,
            target_color.unwrap_or(color),
            stroke_width,
            marker_scale,
            window,
        );
    }

    visible_animated
}

fn edge_intersects_bounds(
    bounds: Bounds<Pixels>,
    viewport: ViewportTransform,
    path: &EdgePath,
    stroke_width: f32,
) -> bool {
    let Some(canvas_bounds) = path.conservative_bounds() else {
        return false;
    };
    let Some(tl) = canvas_to_window(bounds.origin, viewport, canvas_bounds.origin) else {
        return false;
    };
    let pad = px(stroke_width.max(2.0));
    let w = (canvas_bounds.size.width * viewport.zoom).max(0.0);
    let h = (canvas_bounds.size.height * viewport.zoom).max(0.0);
    let screen_bounds = Bounds::new(
        point(tl.x - pad, tl.y - pad),
        size(px(w) + pad * 2.0, px(h) + pad * 2.0),
    );
    screen_bounds.intersects(&bounds)
}

#[allow(clippy::too_many_arguments)]
fn paint_edge_stroke(
    bounds: Bounds<Pixels>,
    viewport: ViewportTransform,
    path: &EdgePath,
    stroke_width: f32,
    color: Hsla,
    dash: Option<(f32, f32)>,
    dash_phase: f64,
    window: &mut Window,
) {
    let origin = bounds.origin;
    if let Some((dash_len, gap_len)) = dash {
        let dash_len = dash_len.max(1.0);
        let gap_len = gap_len.max(1.0);
        // Fast path: when static (zero phase) and every command point stays within a generous
        // finite margin of the viewport, use GPUI's native `PathBuilder::dash_array` directly on
        // Bezier curves.
        let safe_bounds = bounds.dilate(px(4096.0));
        let all_within_safe = dash_phase == 0.0
            && path.commands.iter().all(|cmd| match *cmd {
                PathCommand::MoveTo(p) | PathCommand::LineTo(p) => {
                    canvas_to_window(origin, viewport, p)
                        .is_some_and(|pt| safe_bounds.contains(&pt))
                }
                PathCommand::CubicTo {
                    control1,
                    control2,
                    to,
                } => [control1, control2, to].into_iter().all(|p| {
                    canvas_to_window(origin, viewport, p)
                        .is_some_and(|pt| safe_bounds.contains(&pt))
                }),
            });
        if all_within_safe {
            let mut builder =
                PathBuilder::stroke(px(stroke_width)).dash_array(&[px(dash_len), px(gap_len)]);
            let mut started = false;
            for cmd in &path.commands {
                match *cmd {
                    PathCommand::MoveTo(p) => {
                        if let Some(pt) = canvas_to_window(origin, viewport, p) {
                            builder.move_to(pt);
                            started = true;
                        }
                    }
                    PathCommand::LineTo(p) => {
                        if started && let Some(pt) = canvas_to_window(origin, viewport, p) {
                            builder.line_to(pt);
                        }
                    }
                    PathCommand::CubicTo {
                        control1,
                        control2,
                        to,
                    } => {
                        if started
                            && let (Some(c1), Some(c2), Some(dst)) = (
                                canvas_to_window(origin, viewport, control1),
                                canvas_to_window(origin, viewport, control2),
                                canvas_to_window(origin, viewport, to),
                            )
                        {
                            builder.cubic_bezier_to(dst, c1, c2);
                        }
                    }
                }
            }
            if started && let Ok(built) = builder.build() {
                window.paint_path(built, color);
            }
            return;
        }

        // Animated or far-extending path fallback: flatten, Liang-Barsky clip to viewport + margin
        // while preserving exact f64 path phase, and dash only visible segments safely.
        let Ok(flat) = flatten_edge_path(path, EdgeFlattenOptions::default()) else {
            return;
        };
        let screen_segments: Vec<(Point<Pixels>, Point<Pixels>)> = flat
            .segments
            .iter()
            .filter_map(|seg| {
                Some((
                    canvas_to_window(origin, viewport, seg.from)?,
                    canvas_to_window(origin, viewport, seg.to)?,
                ))
            })
            .collect();
        paint_clipped_dashed_segments(
            bounds.dilate(px(64.0)),
            &screen_segments,
            stroke_width,
            color,
            dash_len,
            gap_len,
            dash_phase,
            window,
        );
        return;
    }

    let mut builder = PathBuilder::stroke(px(stroke_width));
    let mut started = false;
    for cmd in &path.commands {
        match *cmd {
            PathCommand::MoveTo(p) => {
                if let Some(pt) = canvas_to_window(origin, viewport, p) {
                    builder.move_to(pt);
                    started = true;
                }
            }
            PathCommand::LineTo(p) => {
                if started && let Some(pt) = canvas_to_window(origin, viewport, p) {
                    builder.line_to(pt);
                }
            }
            PathCommand::CubicTo {
                control1,
                control2,
                to,
            } => {
                if started
                    && let (Some(c1), Some(c2), Some(dst)) = (
                        canvas_to_window(origin, viewport, control1),
                        canvas_to_window(origin, viewport, control2),
                        canvas_to_window(origin, viewport, to),
                    )
                {
                    builder.cubic_bezier_to(dst, c1, c2);
                }
            }
        }
    }
    if started && let Ok(built) = builder.build() {
        window.paint_path(built, color);
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_gradient_edge_stroke(
    bounds: Bounds<Pixels>,
    viewport: ViewportTransform,
    path: &EdgePath,
    stroke_width: f32,
    source_color: Hsla,
    target_color: Hsla,
    dash: Option<(f32, f32)>,
    dash_phase: f64,
    window: &mut Window,
) {
    type DistSegment = (Point<Pixels>, Point<Pixels>, f64);
    const BANDS: usize = 14;
    let origin = bounds.origin;
    let Ok(flat) = flatten_edge_path(path, EdgeFlattenOptions::default()) else {
        paint_edge_stroke(
            bounds,
            viewport,
            path,
            stroke_width,
            source_color,
            dash,
            dash_phase,
            window,
        );
        return;
    };

    let mut screen_segs: Vec<DistSegment> = Vec::with_capacity(flat.segments.len());
    let mut total_len = 0.0_f64;
    for seg in &flat.segments {
        let (Some(a), Some(b)) = (
            canvas_to_window(origin, viewport, seg.from),
            canvas_to_window(origin, viewport, seg.to),
        ) else {
            continue;
        };
        let dx = f64::from((b.x - a.x).as_f32());
        let dy = f64::from((b.y - a.y).as_f32());
        let len = dx.hypot(dy);
        if len.is_finite() && len > 1e-4 {
            screen_segs.push((a, b, len));
            total_len += len;
        }
    }
    if total_len <= 1e-3 || screen_segs.is_empty() {
        paint_edge_stroke(
            bounds,
            viewport,
            path,
            stroke_width,
            source_color,
            dash,
            dash_phase,
            window,
        );
        return;
    }

    let clip = bounds.dilate(px(64.0));
    let mut band_chunks: Vec<Vec<DistSegment>> = vec![Vec::new(); BANDS];
    let band_len = total_len / BANDS as f64;
    let mut dist = 0.0_f64;
    let mut band = 0_usize;

    for (a, b, seg_len) in screen_segs {
        let dx = f64::from((b.x - a.x).as_f32());
        let dy = f64::from((b.y - a.y).as_f32());
        let mut local_start = 0.0_f64;
        while local_start < seg_len - 1e-6 && band < BANDS {
            let global_d = dist + local_start;
            let band_end_global = if band + 1 >= BANDS {
                total_len + 1.0
            } else {
                (band + 1) as f64 * band_len
            };
            if band_end_global <= global_d + 1e-7 && band + 1 < BANDS {
                band += 1;
                continue;
            }
            let local_end = (band_end_global - dist).min(seg_len);
            if local_end <= local_start + 1e-7 {
                if band + 1 < BANDS {
                    band += 1;
                    continue;
                }
                break;
            }
            let t0 = local_start / seg_len;
            let t1 = local_end / seg_len;
            let p0 = point(a.x + px((dx * t0) as f32), a.y + px((dy * t0) as f32));
            let p1 = point(a.x + px((dx * t1) as f32), a.y + px((dy * t1) as f32));
            band_chunks[band].push((p0, p1, global_d));
            local_start = local_end;
            if local_end < seg_len - 1e-6 && band + 1 < BANDS {
                band += 1;
            }
        }
        dist += seg_len;
    }

    for (band_idx, chunks) in band_chunks.into_iter().enumerate() {
        if chunks.is_empty() {
            continue;
        }
        let t = (band_idx as f32 + 0.5) / BANDS as f32;
        let band_color = lerp_hsla(source_color, target_color, t);
        if let Some((dash_len, gap_len)) = dash {
            let d_len = f64::from(dash_len.max(1.0));
            let pattern = d_len + f64::from(gap_len.max(1.0));
            let mut builder = PathBuilder::stroke(px(stroke_width));
            let mut any = false;
            for (a, b, start_dist) in chunks {
                let dx = f64::from((b.x - a.x).as_f32());
                let dy = f64::from((b.y - a.y).as_f32());
                let seg_len = dx.hypot(dy);
                if !seg_len.is_finite() || seg_len <= 1e-4 {
                    continue;
                }
                if let Some((t0, t1)) = clip_segment_to_bounds(a, b, clip) {
                    let ux = dx / seg_len;
                    let uy = dy / seg_len;
                    let start = t0 * seg_len;
                    let end = t1 * seg_len;
                    let mut cursor = start;
                    let mut steps = 0_u32;
                    while cursor < end && steps < 1024 {
                        steps += 1;
                        let phase = (start_dist + cursor + dash_phase).rem_euclid(pattern);
                        if phase < d_len {
                            let run = (d_len - phase).min(end - cursor);
                            let next = cursor + run;
                            if !next.is_finite() || next <= cursor {
                                break;
                            }
                            let p0 = point(
                                a.x + px((ux * cursor) as f32),
                                a.y + px((uy * cursor) as f32),
                            );
                            let p1 =
                                point(a.x + px((ux * next) as f32), a.y + px((uy * next) as f32));
                            builder.move_to(p0);
                            builder.line_to(p1);
                            any = true;
                            cursor = next;
                        } else {
                            let skip = (pattern - phase).min(end - cursor);
                            let next = cursor + skip;
                            if !next.is_finite() || next <= cursor {
                                break;
                            }
                            cursor = next;
                        }
                    }
                }
            }
            if any && let Ok(built) = builder.build() {
                window.paint_path(built, band_color);
            }
        } else {
            let mut builder = PathBuilder::stroke(px(stroke_width));
            let mut any = false;
            for (a, b, _) in chunks {
                if clip_segment_to_bounds(a, b, clip).is_some() {
                    builder.move_to(a);
                    builder.line_to(b);
                    any = true;
                }
            }
            if any && let Ok(built) = builder.build() {
                window.paint_path(built, band_color);
            }
        }
    }
}

fn lerp_hsla(a: Hsla, b: Hsla, t: f32) -> Hsla {
    let t = t.clamp(0.0, 1.0);
    let mut dh = b.h - a.h;
    if dh > 0.5 {
        dh -= 1.0;
    } else if dh < -0.5 {
        dh += 1.0;
    }
    Hsla {
        h: (a.h + dh * t).rem_euclid(1.0),
        s: a.s + (b.s - a.s) * t,
        l: a.l + (b.l - a.l) * t,
        a: a.a + (b.a - a.a) * t,
    }
}

fn clip_segment_to_bounds(
    a: Point<Pixels>,
    b: Point<Pixels>,
    clip: Bounds<Pixels>,
) -> Option<(f64, f64)> {
    let x0 = f64::from(a.x.as_f32());
    let y0 = f64::from(a.y.as_f32());
    let dx = f64::from(b.x.as_f32()) - x0;
    let dy = f64::from(b.y.as_f32()) - y0;
    if !x0.is_finite() || !y0.is_finite() || !dx.is_finite() || !dy.is_finite() {
        return None;
    }
    let min_x = f64::from(clip.origin.x.as_f32());
    let min_y = f64::from(clip.origin.y.as_f32());
    let max_x = min_x + f64::from(clip.size.width.as_f32());
    let max_y = min_y + f64::from(clip.size.height.as_f32());

    let mut t0 = 0.0_f64;
    let mut t1 = 1.0_f64;
    for (p, q) in [
        (-dx, x0 - min_x),
        (dx, max_x - x0),
        (-dy, y0 - min_y),
        (dy, max_y - y0),
    ] {
        if p == 0.0 {
            if q < 0.0 {
                return None;
            }
        } else {
            let r = q / p;
            if p < 0.0 {
                if r > t1 {
                    return None;
                }
                if r > t0 {
                    t0 = r;
                }
            } else {
                if r < t0 {
                    return None;
                }
                if r < t1 {
                    t1 = r;
                }
            }
        }
    }
    (t1 > t0).then_some((t0, t1))
}

#[allow(clippy::too_many_arguments)]
fn paint_clipped_dashed_segments(
    clip: Bounds<Pixels>,
    segments: &[(Point<Pixels>, Point<Pixels>)],
    stroke_width: f32,
    color: Hsla,
    dash_len: f32,
    gap_len: f32,
    dash_phase: f64,
    window: &mut Window,
) {
    if segments.is_empty() || !dash_len.is_finite() || dash_len <= 0.0 {
        return;
    }
    let dash = f64::from(dash_len);
    let pattern = dash + f64::from(gap_len.max(1.0));
    if !pattern.is_finite() || pattern <= 0.0 {
        return;
    }
    let mut builder = PathBuilder::stroke(px(stroke_width));
    let mut dist = 0.0_f64;
    let mut has_segments = false;

    for &(a, b) in segments {
        let dx = f64::from((b.x - a.x).as_f32());
        let dy = f64::from((b.y - a.y).as_f32());
        let seg_len = dx.hypot(dy);
        if !seg_len.is_finite() || seg_len <= 1e-4 {
            continue;
        }
        if let Some((t0, t1)) = clip_segment_to_bounds(a, b, clip) {
            let ux = dx / seg_len;
            let uy = dy / seg_len;
            let start = t0 * seg_len;
            let end = t1 * seg_len;
            let mut cursor = start;
            let mut steps = 0_u32;
            while cursor < end && steps < 4096 {
                steps += 1;
                let phase = (dist + cursor + dash_phase).rem_euclid(pattern);
                if phase < dash {
                    let run = (dash - phase).min(end - cursor);
                    let next = cursor + run;
                    if !next.is_finite() || next <= cursor {
                        break;
                    }
                    let p0 = point(
                        a.x + px((ux * cursor) as f32),
                        a.y + px((uy * cursor) as f32),
                    );
                    let p1 = point(a.x + px((ux * next) as f32), a.y + px((uy * next) as f32));
                    builder.move_to(p0);
                    builder.line_to(p1);
                    has_segments = true;
                    cursor = next;
                } else {
                    let skip = (pattern - phase).min(end - cursor);
                    let next = cursor + skip;
                    if !next.is_finite() || next <= cursor {
                        break;
                    }
                    cursor = next;
                }
            }
        }
        dist += seg_len;
    }

    if has_segments && let Ok(built) = builder.build() {
        window.paint_path(built, color);
    }
}

fn paint_marker(
    tip: Point<Pixels>,
    dir: (f32, f32),
    kind: EdgeMarkerKind,
    color: Hsla,
    stroke_width: f32,
    scale: f32,
    window: &mut Window,
) {
    let len = dir.0.hypot(dir.1);
    if len <= 1e-4 {
        return;
    }
    let ux = dir.0 / len;
    let uy = dir.1 / len;
    let nx = -uy;
    let ny = ux;

    match kind {
        EdgeMarkerKind::None => {}
        EdgeMarkerKind::Circle => {
            let radius = 3.8 * scale;
            window.paint_quad(
                fill(
                    Bounds::new(
                        point(tip.x - px(radius), tip.y - px(radius)),
                        size(px(radius * 2.0), px(radius * 2.0)),
                    ),
                    color,
                )
                .corner_radii(px(radius)),
            );
        }
        EdgeMarkerKind::Diamond => {
            let half_l = 5.5 * scale;
            let half_w = 3.8 * scale;
            let back = point(tip.x - px(ux * half_l * 2.0), tip.y - px(uy * half_l * 2.0));
            let mid_x = tip.x - px(ux * half_l);
            let mid_y = tip.y - px(uy * half_l);
            let left = point(mid_x - px(nx * half_w), mid_y - px(ny * half_w));
            let right = point(mid_x + px(nx * half_w), mid_y + px(ny * half_w));
            let mut builder = PathBuilder::fill();
            builder.move_to(tip);
            builder.line_to(left);
            builder.line_to(back);
            builder.line_to(right);
            builder.close();
            if let Ok(path) = builder.build() {
                window.paint_path(path, color);
            }
        }
        EdgeMarkerKind::Arrow => {
            let length = 9.5 * scale;
            let wing = 4.8 * scale;
            let left = point(
                tip.x - px(ux * length - nx * wing),
                tip.y - px(uy * length - ny * wing),
            );
            let right = point(
                tip.x - px(ux * length + nx * wing),
                tip.y - px(uy * length + ny * wing),
            );
            let mut builder = PathBuilder::stroke(px(stroke_width));
            builder.move_to(left);
            builder.line_to(tip);
            builder.line_to(right);
            if let Ok(path) = builder.build() {
                window.paint_path(path, color);
            }
        }
        EdgeMarkerKind::ArrowClosed => {
            let length = 10.5 * scale;
            let wing = 5.0 * scale;
            let left = point(
                tip.x - px(ux * length - nx * wing),
                tip.y - px(uy * length - ny * wing),
            );
            let right = point(
                tip.x - px(ux * length + nx * wing),
                tip.y - px(uy * length + ny * wing),
            );
            let mut builder = PathBuilder::fill();
            builder.move_to(tip);
            builder.line_to(left);
            builder.line_to(right);
            builder.close();
            if let Ok(path) = builder.build() {
                window.paint_path(path, color);
            }
        }
    }
}

/// Paints interactive overlays on top of cards: handles, connection wire, guides, marquee, lasso,
/// knife cut stroke, semantic drop preview, and the minimap.
///
/// Returns `true` when an active visible connection preview wire requested flow animation.
#[allow(clippy::too_many_arguments)]
pub(crate) fn paint_overlays<S: GraphSource + ?Sized>(
    bounds: Bounds<Pixels>,
    source: &S,
    view: &CanvasView,
    layout_plan: &RenderLayoutPlan,
    presentation: &InteractionPresentation,
    appearance: &CanvasAppearance,
    preview_style: Option<EdgeStyle>,
    minimap_styles: &FxHashMap<NodeId, MiniMapNodeStyle>,
    edge_anim_phase: f32,
    minimap_projection_override: Option<MiniMapProjection>,
    window: &mut Window,
) -> bool {
    let viewport = view.viewport;
    if !viewport.is_valid() {
        return false;
    }
    let origin = bounds.origin;
    let theme = &appearance.theme;
    let mut preview_animated = false;

    // 1. Alignment snap guides.
    for guide in &presentation.alignment_guides {
        paint_guide(bounds, viewport, *guide, theme.guide, window);
    }

    // 2. Semantic DropZone preview (InsertSibling / AsChild / MergeInto / SpliceEdge / InsideContainer).
    if let Some(preview) = presentation.drop_preview {
        paint_drop_preview(origin, viewport, preview, theme, window);
    }

    // 3. Active connection wire preview (honoring custom colors, gradients, dashes, and animation).
    if let Some(conn) = &presentation.connection_preview
        && let Some(path) = &conn.path
    {
        let custom_style = preview_style.unwrap_or_default();
        let color = match conn.valid {
            Some(false) => theme.connection_invalid,
            Some(true) => custom_style.stroke_color.unwrap_or(theme.connection_valid),
            None => custom_style.stroke_color.unwrap_or(theme.edge_selected),
        };
        let target_color = if conn.valid == Some(false) {
            None
        } else {
            custom_style.target_color
        };
        let stroke_width = custom_style
            .stroke_width
            .filter(|w| w.is_finite() && *w > 0.0)
            .unwrap_or(2.6);
        let default_dash = if conn.valid == Some(true) {
            None
        } else {
            Some((6.0, 4.0))
        };
        let mut dash = match custom_style.dash {
            Some(explicit) => explicit,
            None => default_dash,
        };
        let speed = custom_style.animation_speed_px_per_sec;
        let animated = custom_style.animated
            && conn.valid != Some(false)
            && speed.is_finite()
            && speed.abs() > 1e-3;
        if animated && dash.is_none() {
            dash = Some((8.0, 6.0));
        }
        let dash_phase = if animated {
            -f64::from(edge_anim_phase) * f64::from(speed)
        } else {
            0.0
        };
        if animated && edge_intersects_bounds(bounds, viewport, path, stroke_width) {
            preview_animated = true;
        }
        let halo_color = Hsla {
            a: color.a * 0.24,
            ..color
        };
        paint_edge_stroke(
            bounds,
            viewport,
            path,
            stroke_width + 5.0,
            halo_color,
            None,
            0.0,
            window,
        );
        if let Some(dst_color) = target_color {
            paint_gradient_edge_stroke(
                bounds,
                viewport,
                path,
                stroke_width,
                color,
                dst_color,
                dash,
                dash_phase,
                window,
            );
        } else {
            paint_edge_stroke(
                bounds,
                viewport,
                path,
                stroke_width,
                color,
                dash,
                dash_phase,
                window,
            );
        }
    }

    // 3b. Active knife-cut polyline stroke (Blender Ctrl+RightDrag / ToolMode::Cut).
    if presentation.cut_polyline.len() >= 2 {
        let pts: Vec<Point<Pixels>> = presentation
            .cut_polyline
            .iter()
            .filter_map(|&p| canvas_to_window(origin, viewport, p))
            .collect();
        if pts.len() >= 2 {
            let mut glow_builder = PathBuilder::stroke(px(7.0));
            glow_builder.move_to(pts[0]);
            for &p in &pts[1..] {
                glow_builder.line_to(p);
            }
            if let Ok(path) = glow_builder.build() {
                window.paint_path(
                    path,
                    Hsla {
                        a: theme.cut_line.a * 0.24,
                        ..theme.cut_line
                    },
                );
            }
            let mut stroke_builder = PathBuilder::stroke(px(2.2)).dash_array(&[px(7.0), px(5.0)]);
            stroke_builder.move_to(pts[0]);
            for &p in &pts[1..] {
                stroke_builder.line_to(p);
            }
            if let Ok(path) = stroke_builder.build() {
                window.paint_path(path, theme.cut_line);
            }
            if let Some(&tip) = pts.last() {
                let r = 4.0_f32;
                window.paint_quad(
                    fill(
                        Bounds::new(
                            point(tip.x - px(r), tip.y - px(r)),
                            size(px(r * 2.0), px(r * 2.0)),
                        ),
                        theme.cut_line,
                    )
                    .corner_radii(px(r)),
                );
            }
        }
    }

    // 4. Marquee rectangle.
    if let Some(rect) = presentation.marquee_rect {
        paint_canvas_box(
            origin,
            viewport,
            rect,
            theme.marquee_fill,
            theme.marquee_stroke,
            1.5,
            3.0,
            BorderStyle::Solid,
            window,
        );
    }

    // 5. Freehand Lasso polygon.
    if presentation.lasso_polygon.len() >= 2 {
        let pts: Vec<Point<Pixels>> = presentation
            .lasso_polygon
            .iter()
            .filter_map(|&p| canvas_to_window(origin, viewport, p))
            .collect();
        if pts.len() >= 3 {
            let mut fill_builder = PathBuilder::fill();
            fill_builder.move_to(pts[0]);
            for &p in &pts[1..] {
                fill_builder.line_to(p);
            }
            fill_builder.close();
            if let Ok(path) = fill_builder.build() {
                window.paint_path(path, theme.lasso_fill);
            }
        }
        let mut stroke_builder = PathBuilder::stroke(px(1.75));
        stroke_builder.move_to(pts[0]);
        for &p in &pts[1..] {
            stroke_builder.line_to(p);
        }
        if pts.len() >= 3 {
            stroke_builder.line_to(pts[0]);
        }
        if let Ok(path) = stroke_builder.build() {
            window.paint_path(path, theme.lasso_stroke);
        }
    }

    // 6. Selected node 8-way resize handles.
    if appearance.show_resize_handles {
        for handle in &layout_plan.resize_handles {
            let center = view_to_window(origin, handle.screen_pos);
            let r = 4.0_f32;
            window.paint_quad(PaintQuad {
                bounds: Bounds::new(
                    point(center.x - px(r), center.y - px(r)),
                    size(px(r * 2.0), px(r * 2.0)),
                ),
                corner_radii: Corners::all(px(2.0)),
                background: theme.handle_fill.into(),
                border_widths: Edges::all(px(1.5)),
                border_color: theme.handle_stroke,
                border_style: BorderStyle::Solid,
            });
        }
    }

    // 7. Selected edge bend handles and reconnect knobs.
    if appearance.show_bend_handles {
        for bend in &layout_plan.bend_handles {
            let center = view_to_window(origin, bend.screen_pos);
            let r = 5.0_f32;
            window.paint_quad(PaintQuad {
                bounds: Bounds::new(
                    point(center.x - px(r), center.y - px(r)),
                    size(px(r * 2.0), px(r * 2.0)),
                ),
                corner_radii: Corners::all(px(r)),
                background: if bend.has_custom_center {
                    theme.edge_selected.into()
                } else {
                    theme.handle_fill.into()
                },
                border_widths: Edges::all(px(1.5)),
                border_color: theme.handle_stroke,
                border_style: BorderStyle::Solid,
            });
        }
    }

    if appearance.show_reconnect_knobs {
        for knob in &layout_plan.reconnect_knobs {
            let center = view_to_window(origin, knob.screen_pos);
            let r = 4.5_f32;
            window.paint_quad(PaintQuad {
                bounds: Bounds::new(
                    point(center.x - px(r), center.y - px(r)),
                    size(px(r * 2.0), px(r * 2.0)),
                ),
                corner_radii: Corners::all(px(r)),
                background: theme.handle_fill.into(),
                border_widths: Edges::all(px(1.75)),
                border_color: theme.edge_selected,
                border_style: BorderStyle::Solid,
            });
        }
    }

    // 8. Interactive MiniMap panel (reusing frozen projection during active minimap drag).
    let viewport_size = ViewSize::new(bounds.size.width.as_f32(), bounds.size.height.as_f32());
    if let Some(panel_rect) = minimap_panel_rect(viewport_size, appearance)
        && let Some(proj) = minimap_projection_override.or_else(|| {
            MiniMapProjection::world_bounds(source, view, presentation, viewport_size)
                .and_then(|world| MiniMapProjection::build(world, panel_rect, 8.0))
        })
    {
        paint_minimap(
            origin,
            source,
            view,
            presentation,
            viewport_size,
            proj.panel_rect,
            proj,
            appearance,
            minimap_styles,
            window,
        );
    }
    preview_animated
}

fn paint_guide(
    bounds: Bounds<Pixels>,
    viewport: ViewportTransform,
    guide: AlignmentGuide,
    color: Hsla,
    window: &mut Window,
) {
    match guide.axis {
        AlignmentAxis::Vertical => {
            if let Some(pt) = canvas_to_window(
                bounds.origin,
                viewport,
                CanvasPoint::new(guide.coordinate, 0.0),
            ) {
                window.paint_quad(fill(
                    Bounds::new(
                        point(pt.x, bounds.origin.y),
                        size(px(1.0), bounds.size.height),
                    ),
                    color,
                ));
            }
        }
        AlignmentAxis::Horizontal => {
            if let Some(pt) = canvas_to_window(
                bounds.origin,
                viewport,
                CanvasPoint::new(0.0, guide.coordinate),
            ) {
                window.paint_quad(fill(
                    Bounds::new(
                        point(bounds.origin.x, pt.y),
                        size(bounds.size.width, px(1.0)),
                    ),
                    color,
                ));
            }
        }
    }
}

fn paint_drop_preview(
    origin: Point<Pixels>,
    viewport: ViewportTransform,
    preview: DropPreview,
    theme: &CanvasTheme,
    window: &mut Window,
) {
    match preview.intent {
        DropIntent::InsertSibling {
            indicator_start,
            indicator_end,
            ..
        } => {
            if let (Some(a), Some(b)) = (
                canvas_to_window(origin, viewport, indicator_start),
                canvas_to_window(origin, viewport, indicator_end),
            ) {
                let mut builder = PathBuilder::stroke(px(3.0));
                builder.move_to(a);
                builder.line_to(b);
                if let Ok(path) = builder.build() {
                    window.paint_path(path, theme.drop_insert);
                }
                for cap in [a, b] {
                    window.paint_quad(
                        fill(
                            Bounds::new(
                                point(cap.x - px(4.0), cap.y - px(4.0)),
                                size(px(8.0), px(8.0)),
                            ),
                            theme.drop_insert,
                        )
                        .corner_radii(px(4.0)),
                    );
                }
            }
        }
        DropIntent::AsChild { side, .. } => {
            if let Some(rect) = preview.target_rect {
                paint_canvas_box(
                    origin,
                    viewport,
                    rect,
                    Hsla {
                        a: 0.08,
                        ..theme.drop_attach
                    },
                    theme.drop_attach,
                    2.0,
                    8.0,
                    BorderStyle::Solid,
                    window,
                );
                let anchor_x = match side {
                    BranchSide::Left => rect.left(),
                    BranchSide::Right | BranchSide::Auto => rect.right(),
                };
                let stub_x = match side {
                    BranchSide::Left => rect.left() - 28.0,
                    BranchSide::Right | BranchSide::Auto => rect.right() + 28.0,
                };
                let mid_y = rect.top() + rect.size.height * 0.5;
                if let (Some(start), Some(end)) = (
                    canvas_to_window(origin, viewport, CanvasPoint::new(anchor_x, mid_y)),
                    canvas_to_window(origin, viewport, CanvasPoint::new(stub_x, mid_y)),
                ) {
                    let mut builder = PathBuilder::stroke(px(3.0));
                    builder.move_to(start);
                    builder.line_to(end);
                    if let Ok(path) = builder.build() {
                        window.paint_path(path, theme.drop_attach);
                    }
                    window.paint_quad(
                        fill(
                            Bounds::new(
                                point(end.x - px(5.0), end.y - px(5.0)),
                                size(px(10.0), px(10.0)),
                            ),
                            theme.drop_attach,
                        )
                        .corner_radii(px(5.0)),
                    );
                }
            }
        }
        DropIntent::MergeInto { .. } => {
            if let Some(rect) = preview.target_rect {
                paint_canvas_box(
                    origin,
                    viewport,
                    rect,
                    theme.drop_merge_fill,
                    theme.drop_merge_stroke,
                    2.5,
                    10.0,
                    BorderStyle::Solid,
                    window,
                );
            }
        }
        DropIntent::InsideContainer { .. } => {
            if let Some(rect) = preview.target_rect {
                paint_canvas_box(
                    origin,
                    viewport,
                    rect,
                    theme.drop_container_fill,
                    theme.drop_container_stroke,
                    2.0,
                    12.0,
                    BorderStyle::Dashed,
                    window,
                );
            }
        }
        DropIntent::SpliceEdge { canvas_pos, .. } => {
            if let Some(pt) = canvas_to_window(origin, viewport, canvas_pos) {
                let r = 12.0_f32;
                window.paint_quad(PaintQuad {
                    bounds: Bounds::new(
                        point(pt.x - px(r), pt.y - px(r)),
                        size(px(r * 2.0), px(r * 2.0)),
                    ),
                    corner_radii: Corners::all(px(r)),
                    background: Hsla {
                        a: 0.24,
                        ..theme.drop_splice
                    }
                    .into(),
                    border_widths: Edges::all(px(2.2)),
                    border_color: theme.drop_splice,
                    border_style: BorderStyle::Solid,
                });
                let arm = 5.0_f32;
                window.paint_quad(fill(
                    Bounds::new(
                        point(pt.x - px(arm), pt.y - px(1.0)),
                        size(px(arm * 2.0), px(2.0)),
                    ),
                    theme.drop_splice,
                ));
                window.paint_quad(fill(
                    Bounds::new(
                        point(pt.x - px(1.0), pt.y - px(arm)),
                        size(px(2.0), px(arm * 2.0)),
                    ),
                    theme.drop_splice,
                ));
            }
        }
        DropIntent::Canvas { pos } => {
            if let Some(pt) = canvas_to_window(origin, viewport, pos) {
                let r = 6.0_f32;
                window.paint_quad(PaintQuad {
                    bounds: Bounds::new(
                        point(pt.x - px(r), pt.y - px(r)),
                        size(px(r * 2.0), px(r * 2.0)),
                    ),
                    corner_radii: Corners::all(px(r)),
                    background: Hsla {
                        a: 0.16,
                        ..theme.drop_insert
                    }
                    .into(),
                    border_widths: Edges::all(px(1.5)),
                    border_color: theme.drop_insert,
                    border_style: BorderStyle::Solid,
                });
            }
        }
        _ => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_canvas_box(
    origin: Point<Pixels>,
    viewport: ViewportTransform,
    rect: CanvasRect,
    bg: Hsla,
    border: Hsla,
    border_width: f32,
    radius: f32,
    border_style: BorderStyle,
    window: &mut Window,
) {
    let Some(tl) = canvas_to_window(origin, viewport, rect.origin) else {
        return;
    };
    let w = rect.size.width * viewport.zoom;
    let h = rect.size.height * viewport.zoom;
    if !w.is_finite() || !h.is_finite() || w <= 0.0 || h <= 0.0 {
        return;
    }
    window.paint_quad(PaintQuad {
        bounds: Bounds::new(tl, Size::new(px(w), px(h))),
        corner_radii: Corners::all(px(radius)),
        background: bg.into(),
        border_widths: Edges::all(px(border_width)),
        border_color: border,
        border_style,
    });
}

#[allow(clippy::too_many_arguments)]
fn paint_minimap<S: GraphSource + ?Sized>(
    origin: Point<Pixels>,
    source: &S,
    view: &CanvasView,
    presentation: &InteractionPresentation,
    canvas_viewport_size: ViewSize,
    panel_rect: ViewRect,
    projection: MiniMapProjection,
    appearance: &CanvasAppearance,
    minimap_styles: &FxHashMap<NodeId, MiniMapNodeStyle>,
    window: &mut Window,
) {
    let theme = &appearance.theme;
    let panel_bounds = Bounds::new(
        view_to_window(origin, panel_rect.origin),
        size(px(panel_rect.size.width), px(panel_rect.size.height)),
    );
    window.paint_quad(PaintQuad {
        bounds: panel_bounds,
        corner_radii: Corners::all(px(10.0)),
        background: theme.minimap_bg.into(),
        border_widths: Edges::all(px(1.0)),
        border_color: theme.minimap_border,
        border_style: BorderStyle::Solid,
    });

    let mut opts = MiniMapOptions::default();
    opts.max_edges = appearance.minimap_max_edges;
    let scene = build_minimap_scene(
        source,
        view,
        presentation,
        canvas_viewport_size,
        projection,
        opts,
    );

    for container in &scene.containers {
        let b = Bounds::new(
            view_to_window(origin, container.rect.origin),
            size(
                px(container.rect.size.width.max(2.0)),
                px(container.rect.size.height.max(2.0)),
            ),
        );
        let style = minimap_styles
            .get(&container.node)
            .copied()
            .unwrap_or_default();
        let mut bg = style.fill.unwrap_or(theme.minimap_container);
        if container.emphasis == NodeEmphasis::Dimmed && !container.selected {
            bg.a *= 0.28;
        }
        if let Some(mut border) = style.border {
            if container.emphasis == NodeEmphasis::Dimmed && !container.selected {
                border.a *= 0.30;
            }
            window.paint_quad(PaintQuad {
                bounds: b,
                corner_radii: Corners::all(px(2.0)),
                background: bg.into(),
                border_widths: Edges::all(px(1.0)),
                border_color: border,
                border_style: BorderStyle::Solid,
            });
        } else {
            window.paint_quad(fill(b, bg).corner_radii(px(2.0)));
        }
    }

    if !scene.edges.is_empty() {
        let mut builder = PathBuilder::stroke(px(1.0));
        for &(a, b) in &scene.edges {
            builder.move_to(view_to_window(origin, a));
            builder.line_to(view_to_window(origin, b));
        }
        if let Ok(path) = builder.build() {
            window.paint_path(path, theme.minimap_edge);
        }
    }

    for node in &scene.nodes {
        let b = Bounds::new(
            view_to_window(origin, node.rect.origin),
            size(
                px(node.rect.size.width.max(3.0)),
                px(node.rect.size.height.max(2.5)),
            ),
        );
        let style = minimap_styles.get(&node.node).copied().unwrap_or_default();
        let mut color = if node.selected {
            style.fill.unwrap_or(theme.minimap_node_selected)
        } else {
            style.fill.unwrap_or(theme.minimap_node)
        };
        if node.emphasis == NodeEmphasis::Dimmed && !node.selected {
            color.a *= 0.22;
        }
        let border = if node.selected {
            Some(style.border.unwrap_or(theme.minimap_node_selected))
        } else if node.emphasis == NodeEmphasis::Highlighted {
            Some(style.border.unwrap_or(theme.minimap_viewport_stroke))
        } else {
            style.border.map(|mut c| {
                if node.emphasis == NodeEmphasis::Dimmed {
                    c.a *= 0.25;
                }
                c
            })
        };
        if let Some(border_color) = border {
            window.paint_quad(PaintQuad {
                bounds: b,
                corner_radii: Corners::all(px(2.0)),
                background: color.into(),
                border_widths: Edges::all(px(1.0)),
                border_color,
                border_style: BorderStyle::Solid,
            });
        } else {
            window.paint_quad(fill(b, color).corner_radii(px(2.0)));
        }
    }

    // Clamp viewport lens strictly inside panel bounds.
    let panel_left = panel_rect.origin.x + 2.0;
    let panel_top = panel_rect.origin.y + 2.0;
    let panel_right = panel_rect.origin.x + panel_rect.size.width - 2.0;
    let panel_bottom = panel_rect.origin.y + panel_rect.size.height - 2.0;

    let vl = scene.viewport_rect.origin.x.clamp(panel_left, panel_right);
    let vt = scene.viewport_rect.origin.y.clamp(panel_top, panel_bottom);
    let vr = (scene.viewport_rect.origin.x + scene.viewport_rect.size.width)
        .clamp(panel_left, panel_right);
    let vb = (scene.viewport_rect.origin.y + scene.viewport_rect.size.height)
        .clamp(panel_top, panel_bottom);
    if vr > vl + 2.0 && vb > vt + 2.0 {
        window.paint_quad(PaintQuad {
            bounds: Bounds::new(
                view_to_window(origin, ViewPoint::new(vl, vt)),
                size(px(vr - vl), px(vb - vt)),
            ),
            corner_radii: Corners::all(px(3.0)),
            background: theme.minimap_viewport_fill.into(),
            border_widths: Edges::all(px(1.5)),
            border_color: theme.minimap_viewport_stroke,
            border_style: BorderStyle::Solid,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minimap_panel_rect_respects_min_viewport_threshold() {
        let default_app = CanvasAppearance::default().with_minimap(MiniMapPlacement::BottomRight);
        assert_eq!(default_app.minimap_min_viewport, (420.0, 260.0));
        assert!(minimap_panel_rect(ViewSize::new(419.0, 300.0), &default_app).is_none());
        assert!(minimap_panel_rect(ViewSize::new(500.0, 259.0), &default_app).is_none());
        assert!(minimap_panel_rect(ViewSize::new(420.0, 260.0), &default_app).is_some());

        let custom_app = default_app.with_minimap_min_viewport(560.0, 300.0);
        assert!(minimap_panel_rect(ViewSize::new(550.0, 400.0), &custom_app).is_none());
        assert!(minimap_panel_rect(ViewSize::new(600.0, 290.0), &custom_app).is_none());
        assert!(minimap_panel_rect(ViewSize::new(560.0, 300.0), &custom_app).is_some());
    }
}
