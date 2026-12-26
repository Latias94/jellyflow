//! Adaptive screen-space grid layers and world-aligned tick positions.

use serde::{Deserialize, Serialize};
use std::ops::Range;

/// Maximum number of world-aligned ticks in one axis of a grid layer.
pub const MAX_GRID_TICKS: usize = 4096;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum GridStyle {
    None,
    #[default]
    Dots,
    Lines,
    Cross,
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct GridOctave {
    pub step_px: f32,
    exact_step_px: f64,
    zoom: f32,
    pub alpha: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct GridTick {
    pub pos_px: f32,
    pub is_major: bool,
}

/// Fine and coarse layers, in paint order. The coarse layer becomes the fine
/// layer at the next zoom threshold, including its major tick indices.
#[must_use]
pub fn compute_grid_octaves(
    base_spacing: f32,
    zoom: f32,
    legacy_clamp: bool,
    fade_at_low_zoom: bool,
) -> Option<[GridOctave; 2]> {
    if !base_spacing.is_finite() || base_spacing <= 0.0 {
        return None;
    }
    let spacing = if legacy_clamp {
        base_spacing.max(8.0)
    } else {
        base_spacing
    };
    let mut step = f64::from(spacing) * f64::from(zoom);
    if !step.is_finite() || step <= 0.0 {
        return None;
    }
    while step < 14.0 {
        step *= 2.0;
    }
    if legacy_clamp {
        while step > 96.0 {
            step *= 0.5;
        }
    }
    let exact_step_px = step;
    let step = step as f32;
    if !(step * 2.0).is_finite() {
        return None;
    }
    let blend = if fade_at_low_zoom {
        let t = ((28.0 - step) / 14.0).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    } else {
        0.0
    };
    Some([
        GridOctave {
            step_px: step,
            exact_step_px,
            zoom,
            alpha: 1.0 - blend,
        },
        GridOctave {
            step_px: step * 2.0,
            exact_step_px: exact_step_px * 2.,
            zoom,
            alpha: blend,
        },
    ])
}

impl GridOctave {
    /// Preserve the exact projected world step even when the public pixel step
    /// cannot be converted back to its original spacing without rounding.
    /// An axis that would exceed [`MAX_GRID_TICKS`] yields no ticks.
    #[must_use]
    pub fn axis_ticks(
        self,
        pan_canvas: f32,
        origin_offset_px: f32,
        extent_px: f32,
        major_every: Option<u32>,
    ) -> GridAxisTicks {
        ticks_at_step(
            pan_canvas,
            self.zoom,
            origin_offset_px,
            extent_px,
            self.exact_step_px,
            major_every,
        )
    }
}

/// Cloneable so a renderer can reuse the same axis for every row or column.
#[derive(Debug, Clone)]
pub struct GridAxisTicks {
    indices: Range<usize>,
    first: f64,
    start: f64,
    step: f64,
    origin: f32,
    extent: f32,
    major_every: Option<f64>,
}

impl Iterator for GridAxisTicks {
    type Item = GridTick;

    fn next(&mut self) -> Option<Self::Item> {
        let i = self.indices.next()? as f64;
        let local = (self.start + self.step * i) as f32;
        let pos_px = self.origin + local;
        if local >= self.extent || !pos_px.is_finite() || pos_px >= self.origin + self.extent {
            self.indices = 0..0;
            return None;
        }
        Some(GridTick {
            pos_px,
            is_major: self
                .major_every
                .is_some_and(|n| (self.first + i).rem_euclid(n) == 0.0),
        })
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (0, Some(self.indices.len()))
    }
}

/// Ticks in the half-open local extent, translated by `origin_offset_px` for painting.
/// A zero major interval disables major ticks. An axis that would exceed
/// [`MAX_GRID_TICKS`] yields no ticks.
#[must_use]
pub fn grid_axis_ticks(
    pan_canvas: f32,
    zoom: f32,
    origin_offset_px: f32,
    extent_px: f32,
    step_px: f32,
    major_every: Option<u32>,
) -> GridAxisTicks {
    // Recover the authored f32 canvas spacing before projecting both step
    // and pan in double precision. A rounded pixel step accumulates phase drift.
    let world = step_px / zoom;
    let step = if world.is_finite() && world > 0.0 {
        f64::from(world) * f64::from(zoom)
    } else {
        f64::from(step_px)
    };
    ticks_at_step(
        pan_canvas,
        zoom,
        origin_offset_px,
        extent_px,
        step,
        major_every,
    )
}

fn ticks_at_step(
    pan_canvas: f32,
    zoom: f32,
    origin_offset_px: f32,
    extent_px: f32,
    step: f64,
    major_every: Option<u32>,
) -> GridAxisTicks {
    let offset = f64::from(pan_canvas) * f64::from(zoom);
    let valid = zoom > 0.0
        && offset.is_finite()
        && origin_offset_px.is_finite()
        && extent_px.is_finite()
        && extent_px > 0.0
        && step.is_finite()
        && step > 0.0;
    let start = offset.rem_euclid(step);
    let count = if valid {
        let count = ((f64::from(extent_px) - start) / step).ceil();
        if count > MAX_GRID_TICKS as f64 {
            0
        } else {
            count as usize
        }
    } else {
        0
    };
    GridAxisTicks {
        indices: 0..count,
        first: -(offset / step).floor(),
        start,
        step,
        origin: origin_offset_px,
        extent: extent_px,
        major_every: major_every.filter(|&n| n > 0).map(f64::from),
    }
}

/// Spacing is in canvas units. Stroke sizes are in screen points.
/// Set major_every to zero to disable the major tier.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
#[non_exhaustive]
pub enum BackgroundPattern {
    #[default]
    None,
    Dots {
        spacing: f32,
        radius: f32,
        major_every: u32,
        major_radius: f32,
    },
    Lines {
        spacing: f32,
        width: f32,
        major_every: u32,
        major_width: f32,
    },
    Cross {
        spacing: f32,
        arm_length: f32,
        width: f32,
        major_every: u32,
    },
}
impl BackgroundPattern {
    #[must_use]
    pub const fn dots(spacing: f32) -> Self {
        Self::Dots {
            spacing,
            radius: 1.0,
            major_every: 5,
            major_radius: 1.5,
        }
    }

    #[must_use]
    pub const fn lines(spacing: f32) -> Self {
        Self::Lines {
            spacing,
            width: 1.0,
            major_every: 5,
            major_width: 1.5,
        }
    }

    #[must_use]
    pub const fn cross(spacing: f32) -> Self {
        Self::Cross {
            spacing,
            arm_length: 2.0,
            width: 1.0,
            major_every: 5,
        }
    }

    /// Returns the world-space spacing and optional non-zero major interval (`None` for
    /// [`BackgroundPattern::None`]).
    #[must_use]
    pub const fn spacing_and_major(&self) -> Option<(f32, Option<u32>)> {
        match *self {
            Self::None => None,
            Self::Dots {
                spacing,
                major_every,
                ..
            }
            | Self::Lines {
                spacing,
                major_every,
                ..
            }
            | Self::Cross {
                spacing,
                major_every,
                ..
            } => Some((
                spacing,
                if major_every > 0 {
                    Some(major_every)
                } else {
                    None
                },
            )),
        }
    }

    /// Returns a sanitized copy with invalid dimensions clamped to `0.0`, collapsing degenerate
    /// patterns whose spacing or every visible stroke tier is non-positive or non-finite to
    /// [`BackgroundPattern::None`].
    #[must_use]
    pub fn sanitized(self) -> Self {
        let pos = |v: f32| if v.is_finite() && v > 0.0 { v } else { 0.0 };
        match self {
            Self::None => Self::None,
            Self::Lines {
                spacing,
                width,
                major_every,
                major_width,
            } => {
                let spacing = pos(spacing);
                if spacing == 0.0 {
                    return Self::None;
                }
                let width = pos(width);
                let major_width = if major_every > 0 {
                    pos(major_width)
                } else {
                    0.0
                };
                if width == 0.0 && major_width == 0.0 {
                    Self::None
                } else {
                    Self::Lines {
                        spacing,
                        width,
                        major_every,
                        major_width,
                    }
                }
            }
            Self::Dots {
                spacing,
                radius,
                major_every,
                major_radius,
            } => {
                let spacing = pos(spacing);
                if spacing == 0.0 {
                    return Self::None;
                }
                let radius = pos(radius);
                let major_radius = if major_every > 0 {
                    pos(major_radius)
                } else {
                    0.0
                };
                if radius == 0.0 && major_radius == 0.0 {
                    Self::None
                } else {
                    Self::Dots {
                        spacing,
                        radius,
                        major_every,
                        major_radius,
                    }
                }
            }
            Self::Cross {
                spacing,
                arm_length,
                width,
                major_every,
            } => {
                let spacing = pos(spacing);
                let arm_length = pos(arm_length);
                let width = pos(width);
                if spacing == 0.0 || arm_length == 0.0 || width == 0.0 {
                    Self::None
                } else {
                    Self::Cross {
                        spacing,
                        arm_length,
                        width,
                        major_every,
                    }
                }
            }
        }
    }

    /// Translates legacy [`GridStyle`] + spacing settings into a [`BackgroundPattern`], scaling
    /// dot radius with `zoom` while disabling the major tier.
    #[must_use]
    pub fn from_legacy(style: GridStyle, spacing: f32, zoom: f32) -> Self {
        let dot_radius = if zoom.is_finite() {
            (zoom * 0.8).clamp(0.6, 1.3)
        } else {
            1.0
        };
        match style {
            GridStyle::None => Self::None,
            GridStyle::Dots => Self::Dots {
                spacing,
                radius: dot_radius,
                major_every: 0,
                major_radius: dot_radius * 1.5,
            },
            GridStyle::Lines => Self::Lines {
                spacing,
                width: 1.0,
                major_every: 0,
                major_width: 1.5,
            },
            GridStyle::Cross => Self::Cross {
                spacing,
                arm_length: 2.0,
                width: 1.0,
                major_every: 0,
            },
        }
    }
}

/// Soft edge shading. Extent is a fraction of the corresponding viewport dimension.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct BackgroundVignette<C = [u8; 4]> {
    pub color: C,
    pub strength: f32,
    pub extent_ratio: f32,
}

impl<C> BackgroundVignette<C> {
    #[must_use]
    pub const fn new(color: C, strength: f32, extent_ratio: f32) -> Self {
        Self {
            color,
            strength,
            extent_ratio,
        }
    }

    #[must_use]
    pub fn with_color(mut self, color: C) -> Self {
        self.color = color;
        self
    }

    #[must_use]
    pub const fn with_strength(mut self, strength: f32) -> Self {
        self.strength = strength;
        self
    }

    #[must_use]
    pub const fn with_extent_ratio(mut self, extent_ratio: f32) -> Self {
        self.extent_ratio = extent_ratio;
        self
    }

    #[must_use]
    pub fn map_color<D>(self, f: impl FnOnce(C) -> D) -> BackgroundVignette<D> {
        BackgroundVignette {
            color: f(self.color),
            strength: self.strength,
            extent_ratio: self.extent_ratio,
        }
    }
}

/// Background layers painted above the theme fill and below the graph.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct CanvasBackground<C = [u8; 4]> {
    pub pattern: BackgroundPattern,
    legacy_scaling: bool,
    pub fade_at_low_zoom: bool,
    pub vignette: Option<BackgroundVignette<C>>,
}

impl<C> Default for CanvasBackground<C> {
    fn default() -> Self {
        Self::new(BackgroundPattern::dots(28.0))
    }
}

impl<C> CanvasBackground<C> {
    #[must_use]
    pub const fn new(pattern: BackgroundPattern) -> Self {
        Self {
            pattern,
            legacy_scaling: false,
            fade_at_low_zoom: true,
            vignette: None,
        }
    }

    #[must_use]
    pub const fn none() -> Self {
        Self::new(BackgroundPattern::None)
    }

    #[must_use]
    pub fn legacy_dots(spacing: f32) -> Self {
        Self {
            legacy_scaling: true,
            ..Self::new(BackgroundPattern::from_legacy(GridStyle::Dots, spacing, 1.))
                .with_fade_at_low_zoom(false)
        }
    }

    /// Resolve both mark geometry and octave spacing at the live camera zoom.
    pub fn resolve(&self, zoom: f32) -> Option<(BackgroundPattern, [GridOctave; 2])> {
        let pattern = match self.pattern {
            BackgroundPattern::Dots {
                spacing,
                major_every,
                ..
            } if self.legacy_scaling => {
                let mut pattern = BackgroundPattern::from_legacy(GridStyle::Dots, spacing, zoom);
                if let BackgroundPattern::Dots {
                    major_every: every, ..
                } = &mut pattern
                {
                    *every = major_every;
                }
                pattern
            }
            p => p,
        }
        .sanitized();
        let (spacing, _) = pattern.spacing_and_major()?;
        Some((
            pattern,
            compute_grid_octaves(spacing, zoom, self.legacy_scaling, self.fade_at_low_zoom)?,
        ))
    }
    #[must_use]
    pub const fn dots(spacing: f32, radius: f32) -> Self {
        Self::new(BackgroundPattern::Dots {
            spacing,
            radius,
            major_every: 0,
            major_radius: radius * 1.5,
        })
    }

    #[must_use]
    pub const fn lines(spacing: f32, width: f32) -> Self {
        Self::new(BackgroundPattern::Lines {
            spacing,
            width,
            major_every: 0,
            major_width: width * 1.5,
        })
    }

    #[must_use]
    pub const fn cross(spacing: f32, arm_length: f32, width: f32) -> Self {
        Self::new(BackgroundPattern::Cross {
            spacing,
            arm_length,
            width,
            major_every: 0,
        })
    }

    #[must_use]
    pub const fn with_pattern(mut self, pattern: BackgroundPattern) -> Self {
        self.pattern = pattern;
        self.legacy_scaling = false;
        self
    }

    #[must_use]
    pub fn with_major_every(mut self, every: impl Into<Option<u32>>) -> Self {
        let every = every.into().unwrap_or(0);
        match &mut self.pattern {
            BackgroundPattern::None => {}
            BackgroundPattern::Dots { major_every, .. }
            | BackgroundPattern::Lines { major_every, .. }
            | BackgroundPattern::Cross { major_every, .. } => *major_every = every,
        }
        self
    }

    #[must_use]
    pub const fn with_fade_at_low_zoom(mut self, fade: bool) -> Self {
        self.fade_at_low_zoom = fade;
        self
    }

    #[must_use]
    pub fn with_vignette(mut self, vignette: impl Into<Option<BackgroundVignette<C>>>) -> Self {
        self.vignette = vignette.into();
        self
    }

    #[must_use]
    pub fn map_color<D>(self, f: impl FnOnce(C) -> D) -> CanvasBackground<D> {
        CanvasBackground {
            pattern: self.pattern,
            legacy_scaling: self.legacy_scaling,
            fade_at_low_zoom: self.fade_at_low_zoom,
            vignette: self.vignette.map(|v| v.map_color(f)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smoothstep_crossfades_at_the_octave_boundary() {
        for (spacing, blend) in [(14., 1.), (17.5, 0.84375), (21., 0.5), (28., 0.)] {
            let [fine, coarse] = compute_grid_octaves(spacing, 1., false, true).unwrap();
            assert_eq!((fine.step_px, coarse.step_px), (spacing, spacing * 2.));
            assert_eq!((fine.alpha, coarse.alpha), (1. - blend, blend));
        }
        let [layer, _] = compute_grid_octaves(20., 1.1, false, false).unwrap();
        assert_eq!(
            layer.axis_ticks(-2e8, 0., 48., None).next().unwrap().pos_px,
            0.
        );
        let [fine, _] = compute_grid_octaves(13.999, 1., false, true).unwrap();
        assert!((fine.step_px - 28.).abs() < 0.003 && fine.alpha > 0.999);
    }

    #[test]
    fn legacy_dots_follow_zoom_after_color_conversion() {
        let bg = CanvasBackground::<u8>::legacy_dots(28.).map_color(u32::from);
        let (pattern, [fine, _]) = bg.resolve(4.).unwrap();
        assert!(matches!(
            pattern,
            BackgroundPattern::Dots { radius: 1.3, .. }
        ));
        assert_eq!(fine.step_px, 56.);
    }
    #[test]
    fn legacy_clamps_before_and_after_zoom() {
        for (spacing, zoom, legacy, expected) in [
            (3., 2., true, 16.),
            (3., 2., false, 24.),
            (96., 4., true, 96.),
            (96., 4., false, 384.),
        ] {
            let [fine, coarse] = compute_grid_octaves(spacing, zoom, legacy, false).unwrap();
            assert_eq!((fine.step_px, fine.alpha, coarse.alpha), (expected, 1., 0.));
        }
    }

    #[test]
    fn signed_indices_survive_translation_and_negative_pan() {
        for (pan, expected) in [
            (-12.5, [true, false, false, true]),
            (12.5, [false, false, true, false]),
        ] {
            let ticks = grid_axis_ticks(pan, 2., 7., 45., 10., Some(3));
            assert_eq!(
                ticks.clone().map(|t| t.pos_px).collect::<Vec<_>>(),
                [12., 22., 32., 42.]
            );
            assert_eq!(ticks.map(|t| t.is_major).collect::<Vec<_>>(), expected);
        }
        assert!(
            !grid_axis_ticks(0., 1., 0., 1., 1., Some(0))
                .next()
                .unwrap()
                .is_major
        );
        assert!(grid_axis_ticks(7., 1., 0., 5., 10., None).next().is_none());
    }

    #[test]
    fn invalid_grid_inputs_yield_no_marks() {
        for value in [f32::NAN, f32::INFINITY, -1., 0.] {
            assert!(compute_grid_octaves(value, 1., true, true).is_none());
            assert!(compute_grid_octaves(8., value, true, true).is_none());
            assert_eq!(grid_axis_ticks(0., 1., 0., 10., value, None).next(), None);
            assert_eq!(grid_axis_ticks(0., 1., 0., value, 10., None).next(), None);
        }
    }

    #[test]
    fn background_pattern_sanitized_collapses_invalid_and_preserves_valid_tiers() {
        assert_eq!(BackgroundPattern::None.sanitized(), BackgroundPattern::None);
        let invalid_values = [0.0, -1.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY];
        for bad in invalid_values {
            // Invalid spacing collapses every variant to None.
            assert_eq!(
                BackgroundPattern::Lines {
                    spacing: bad,
                    width: 1.0,
                    major_every: 5,
                    major_width: 2.0,
                }
                .sanitized(),
                BackgroundPattern::None
            );
            assert_eq!(
                BackgroundPattern::Dots {
                    spacing: bad,
                    radius: 1.0,
                    major_every: 5,
                    major_radius: 2.0,
                }
                .sanitized(),
                BackgroundPattern::None
            );
            assert_eq!(
                BackgroundPattern::Cross {
                    spacing: bad,
                    arm_length: 2.0,
                    width: 1.0,
                    major_every: 5,
                }
                .sanitized(),
                BackgroundPattern::None
            );

            // Both minor and major invalid -> None.
            assert_eq!(
                BackgroundPattern::Lines {
                    spacing: 20.0,
                    width: bad,
                    major_every: 5,
                    major_width: bad,
                }
                .sanitized(),
                BackgroundPattern::None
            );
            assert_eq!(
                BackgroundPattern::Dots {
                    spacing: 20.0,
                    radius: bad,
                    major_every: 5,
                    major_radius: bad,
                }
                .sanitized(),
                BackgroundPattern::None
            );
            // Invalid minor with major_every == 0 collapses even when major_width/radius is positive.
            assert_eq!(
                BackgroundPattern::Lines {
                    spacing: 20.0,
                    width: bad,
                    major_every: 0,
                    major_width: 2.0,
                }
                .sanitized(),
                BackgroundPattern::None
            );
            assert_eq!(
                BackgroundPattern::Dots {
                    spacing: 20.0,
                    radius: bad,
                    major_every: 0,
                    major_radius: 2.0,
                }
                .sanitized(),
                BackgroundPattern::None
            );

            // Partial valid minor tier with invalid major tier zeroes only major tier.
            assert_eq!(
                BackgroundPattern::Lines {
                    spacing: 20.0,
                    width: 1.5,
                    major_every: 5,
                    major_width: bad,
                }
                .sanitized(),
                BackgroundPattern::Lines {
                    spacing: 20.0,
                    width: 1.5,
                    major_every: 5,
                    major_width: 0.0,
                }
            );
            assert_eq!(
                BackgroundPattern::Dots {
                    spacing: 20.0,
                    radius: 1.25,
                    major_every: 4,
                    major_radius: bad,
                }
                .sanitized(),
                BackgroundPattern::Dots {
                    spacing: 20.0,
                    radius: 1.25,
                    major_every: 4,
                    major_radius: 0.0,
                }
            );

            // Partial valid major tier with invalid minor tier zeroes only minor tier.
            assert_eq!(
                BackgroundPattern::Lines {
                    spacing: 20.0,
                    width: bad,
                    major_every: 5,
                    major_width: 2.0,
                }
                .sanitized(),
                BackgroundPattern::Lines {
                    spacing: 20.0,
                    width: 0.0,
                    major_every: 5,
                    major_width: 2.0,
                }
            );
            assert_eq!(
                BackgroundPattern::Dots {
                    spacing: 20.0,
                    radius: bad,
                    major_every: 5,
                    major_radius: 2.5,
                }
                .sanitized(),
                BackgroundPattern::Dots {
                    spacing: 20.0,
                    radius: 0.0,
                    major_every: 5,
                    major_radius: 2.5,
                }
            );

            // Cross requires both arm_length and width positive finite.
            assert_eq!(
                BackgroundPattern::Cross {
                    spacing: 20.0,
                    arm_length: bad,
                    width: 1.0,
                    major_every: 5,
                }
                .sanitized(),
                BackgroundPattern::None
            );
            assert_eq!(
                BackgroundPattern::Cross {
                    spacing: 20.0,
                    arm_length: 2.0,
                    width: bad,
                    major_every: 5,
                }
                .sanitized(),
                BackgroundPattern::None
            );
        }

        // Valid Cross survives intact.
        let cross = BackgroundPattern::Cross {
            spacing: 24.0,
            arm_length: 3.0,
            width: 1.0,
            major_every: 4,
        };
        assert_eq!(cross.sanitized(), cross);
    }
}
