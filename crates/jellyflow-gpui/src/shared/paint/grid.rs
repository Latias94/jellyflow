use super::{ScreenPoint, opacity};
use crate::backend::{
    Background, Bounds, Hsla, PathBuilder, Pixels, Window, fill, linear_color_stop,
    linear_gradient, point, px, size,
};
use crate::{BackgroundPattern, CanvasAppearance, CanvasBackground, GridStyle};
use jellyflow::{GridOctave, ViewportTransform, compute_grid_octaves};

/// Paints the infinite canvas background color and zoom-adaptive grid pattern.
pub(crate) fn paint_background_and_grid(
    bounds: Bounds<Pixels>,
    viewport: ViewportTransform,
    appearance: &CanvasAppearance,
    window: &mut Window,
) {
    window.paint_quad(fill(bounds, appearance.theme.background));

    let background = appearance.background.unwrap_or_else(|| {
        let spacing = appearance.grid_spacing;
        match appearance.grid {
            GridStyle::Dots => {
                CanvasBackground::dots(spacing, (viewport.zoom * 0.8).clamp(0.6, 1.3))
            }
            GridStyle::Lines => CanvasBackground::lines(spacing, 1.0),
            GridStyle::Cross => CanvasBackground::cross(spacing, 2.0, 1.0),
            _ => CanvasBackground::none(),
        }
        .with_fade_at_low_zoom(false)
    });
    if viewport.is_valid() {
        paint_grid(bounds, viewport, background, appearance, window);
    }
    if let Some(v) = background.vignette {
        vignette_panels(bounds, v, |points, paint| {
            let mut builder = PathBuilder::fill();
            builder.add_polygon(&points, true);
            if let Ok(path) = builder.build() {
                window.paint_path(path, paint);
            }
        });
    }
}

pub(super) fn vignette_panels(
    bounds: Bounds<Pixels>,
    v: crate::BackgroundVignette,
    mut emit: impl FnMut([ScreenPoint; 4], Background),
) {
    if !v.extent_ratio.is_finite() || !v.strength.is_finite() {
        return;
    }
    let ratio = v.extent_ratio.clamp(0.0, 0.5);
    let color = Hsla {
        a: opacity(v.color.a) * opacity(v.strength),
        ..v.color
    };
    if ratio == 0.0 || color.a == 0.0 {
        return;
    }
    let from = linear_color_stop(color, 0.0);
    let to = linear_color_stop(Hsla { a: 0.0, ..color }, 1.0);
    let corners = |inset: f32| {
        let dx = bounds.size.width * inset;
        let dy = bounds.size.height * inset;
        let l = bounds.left() + dx;
        let r = bounds.right() - dx;
        let t = bounds.top() + dy;
        let b = bounds.bottom() - dy;
        [point(l, t), point(r, t), point(r, b), point(l, b)]
    };
    let outer = corners(0.0);
    let inner = corners(ratio);
    for (i, angle) in [180.0, 270.0, 0.0, 90.0].into_iter().enumerate() {
        let j = (i + 1) % 4;
        emit(
            [outer[i], outer[j], inner[j], inner[i]],
            linear_gradient(angle, from, to),
        );
    }
}

fn grid_axis(
    octave: GridOctave,
    pan: f32,
    extent: f32,
    major_every: Option<u32>,
) -> impl Iterator<Item = (f32, bool)> + Clone {
    octave
        .axis_ticks(pan, 0., extent, major_every)
        .map(|tick| (tick.pos_px, tick.is_major))
}

#[test]
fn grid_lines_keep_world_phase_after_extreme_pan() {
    let [fine, coarse] = compute_grid_octaves(15., 0.98, false, true).unwrap();
    for octave in [fine, coarse] {
        let mut axis = grid_axis(octave, -150_000_000., 100., Some(4));
        assert_eq!(axis.next(), Some((0., true)));
        assert_eq!(axis.next(), Some((octave.step_px, false)));
    }
}

fn paint_grid(
    bounds: Bounds<Pixels>,
    viewport: ViewportTransform,
    background: CanvasBackground,
    appearance: &CanvasAppearance,
    window: &mut Window,
) {
    let (spacing, major_every) = match background.pattern {
        BackgroundPattern::None => return,
        BackgroundPattern::Dots {
            spacing,
            major_every,
            ..
        }
        | BackgroundPattern::Lines {
            spacing,
            major_every,
            ..
        }
        | BackgroundPattern::Cross {
            spacing,
            major_every,
            ..
        } => (spacing, major_every),
    };
    let legacy = appearance.background.is_none();
    let Some(octaves) =
        compute_grid_octaves(spacing, viewport.zoom, legacy, background.fade_at_low_zoom)
    else {
        return;
    };
    let w = bounds.size.width.as_f32();
    let h = bounds.size.height.as_f32();
    for octave in octaves {
        let alpha = octave.alpha;
        if alpha <= 0. {
            continue;
        }
        let color = |major: bool| {
            let mut c = if major {
                appearance.theme.grid_major
            } else {
                appearance.theme.grid
            };
            c.a *= alpha;
            c
        };
        let mut mark = |x: f32, y: f32, width: f32, height: f32, radius: f32, major: bool| {
            if width > 0.0 && width.is_finite() && height > 0.0 && height.is_finite() {
                window.paint_quad(
                    fill(
                        Bounds::new(
                            bounds.origin + point(px(x), px(y)),
                            size(px(width), px(height)),
                        ),
                        color(major),
                    )
                    .corner_radii(px(radius)),
                );
            }
        };
        let xs = grid_axis(octave, viewport.pan.x, w, major_every);
        let ys = grid_axis(octave, viewport.pan.y, h, major_every);
        if let BackgroundPattern::Lines {
            width, major_width, ..
        } = background.pattern
        {
            for (x, major) in xs {
                let width = if major { major_width } else { width };
                mark(
                    if legacy { x } else { x - width * 0.5 },
                    0.0,
                    width,
                    h,
                    0.0,
                    major,
                );
            }
            for (y, major) in ys {
                let width = if major { major_width } else { width };
                mark(
                    0.0,
                    if legacy { y } else { y - width * 0.5 },
                    w,
                    width,
                    0.0,
                    major,
                );
            }
        } else {
            for (y, my) in ys {
                for (x, mx) in xs.clone() {
                    let major = mx && my;
                    match background.pattern {
                        BackgroundPattern::Dots {
                            radius,
                            major_radius,
                            ..
                        } => {
                            let r = if major { major_radius } else { radius };
                            mark(x - r, y - r, r * 2.0, r * 2.0, r, major);
                        }
                        BackgroundPattern::Cross {
                            arm_length: r,
                            width,
                            ..
                        } => {
                            mark(x - r, y - width * 0.5, r * 2.0, width, 0.0, major);
                            mark(x - width * 0.5, y - r, width, r * 2.0, 0.0, major);
                        }
                        _ => unreachable!(),
                    }
                }
            }
        }
    }
}
