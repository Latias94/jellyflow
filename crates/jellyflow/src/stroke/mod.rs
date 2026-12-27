//! Screen-space stroke geometry. All distances use the original, untrimmed path.

pub mod cubic;
pub mod ribbon;
mod scratch;
pub use cubic::{MeasuredScreenCubic, ScreenCubic};
pub use scratch::*;

use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};
use std::ops::Range;

pub use crate::knockout::visible_segment_intervals_outside_rects_f64;
use crate::{
    CanvasPoint, EdgeCrossingGap, EdgeInkInput, EdgeKind, EdgeMarkerKind, EdgePaintItem, EdgeStyle,
    MarkerMetrics, NodeEmphasis, PathCommand, SharedTrunkPaintItem, SummaryBracketPaintItem,
    TrunkGroupKey, ViewPoint, ViewRect, ViewSize, ViewportTransform,
};
pub use ribbon::{
    RibbonJoin, RibbonJoinGroup, RibbonScratch, RibbonSection, ribbon_outer_arc_steps,
    ribbon_outline_polygon, ribbon_outline_polygon_into, solve_ribbon_inner_joins,
    solve_ribbon_inner_joins_with_scratch, solve_ribbon_joins_with_fringe,
    solve_ribbon_joins_with_scratch, solve_ribbon_sections, solve_ribbon_sections_with_caps,
    solve_ribbon_sections_with_scratch, solve_ribbon_sections_with_stops, solve_strip_with_caps,
    solve_strip_with_scratch, tapered_stroke_outlines, walk_tapered_stroke_outlines_into,
};

const STROKE_TOLERANCE_PX: f32 = 0.1;
pub const MAX_STROKE_WIDTH_PX: f32 = 256.0;
/// Maximum halo width expressed as **total extra stroke diameter** in logical pixels
/// (half is added to each side via [`halo_per_side_spread_px`]).
pub const MAX_HALO_WIDTH_PX: f32 = 64.0;
pub const MAX_VISIBLE_DASHES: usize = 8192;
pub const DEFAULT_ANIMATED_DASH_PATTERN: (f32, f32) = (8.0, 6.0);
pub const DEFAULT_AS_CHILD_STUB_PX: f32 = 28.0;

/// Sanitizes a halo width (expressed as **total extra stroke diameter** in logical pixels,
/// matching [`EdgeVisualSpec::halo_width_px`]) into `[0.0, MAX_HALO_WIDTH_PX]`.
/// Non-finite or non-positive inputs resolve to `0.0`.
#[must_use]
pub fn halo_total_extra_width_px(width_px: f32) -> f32 {
    if width_px.is_finite() && width_px > 0.0 {
        width_px.min(MAX_HALO_WIDTH_PX)
    } else {
        0.0
    }
}

/// Per-side radial halo spread (`halo_total_extra_width_px(width_px) * 0.5`) added to a stroke's
/// half-width. Matches GPUI's tuned `2.75 px`/side visual look for the default `5.5 px` halo.
#[must_use]
pub fn halo_per_side_spread_px(width_px: f32) -> f32 {
    halo_total_extra_width_px(width_px) * 0.5
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum StrokeCap {
    #[default]
    Round,
    Butt,
    Square,
}

/// Interaction and emphasis in decreasing paint priority, independent of theme colors.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum EdgeVisualRole {
    KnifeCut,
    SpliceTarget,
    AttachTarget {
        label_slot: Option<usize>,
    },
    Selected,
    Hovered,
    Emphasized,
    Dimmed,
    #[default]
    Default,
}

impl EdgeVisualRole {
    /// Hosts also check stroke visibility and motion preferences.
    #[must_use]
    pub const fn allows_dash_animation(self) -> bool {
        !matches!(self, Self::KnifeCut | Self::Dimmed)
    }

    #[must_use]
    pub fn highlights_label(self, slot: usize) -> bool {
        matches!(self, Self::AttachTarget {label_slot: Some(target)} if target == slot)
    }
}

/// Resolve one authored or structural wire. A label drop highlights its wire and exact slot.
#[must_use]
pub fn resolve_edge_visual_state(
    item: &EdgePaintItem,
    presentation: &crate::InteractionPresentation,
) -> EdgeVisualRole {
    if presentation.is_edge_marked_for_cut(item.view_edge) {
        EdgeVisualRole::KnifeCut
    } else if presentation.is_edge_splice_target(item.view_edge) {
        EdgeVisualRole::SpliceTarget
    } else if let Some((id, label_slot)) = presentation.edge_attach_target()
        && item.authored_edge() == Some(id)
    {
        EdgeVisualRole::AttachTarget { label_slot }
    } else {
        interaction_visual_role(item.selected, item.hovered, item.emphasis)
    }
}

/// Summary brackets share edge selection, hover and emphasis without wire drop targets.
#[must_use]
pub fn resolve_summary_bracket_visual_state(item: &SummaryBracketPaintItem) -> EdgeVisualRole {
    interaction_visual_role(item.selected, item.hovered, item.emphasis)
}

fn interaction_visual_role(
    selected: bool,
    hovered: bool,
    emphasis: NodeEmphasis,
) -> EdgeVisualRole {
    if selected {
        EdgeVisualRole::Selected
    } else if hovered {
        EdgeVisualRole::Hovered
    } else {
        match emphasis {
            NodeEmphasis::Highlighted | NodeEmphasis::Primary => EdgeVisualRole::Emphasized,
            NodeEmphasis::Dimmed => EdgeVisualRole::Dimmed,
            NodeEmphasis::Normal => EdgeVisualRole::Default,
        }
    }
}

/// Absolute width multipliers, before zoom and stroke limits.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdgeEmphasisScale {
    pub selected: f32,
    pub hovered: f32,
    pub attach_target: f32,
    pub dimmed: f32,
    pub emphasized: f32,
    pub cut_or_splice: f32,
    pub structural: f32,
}
impl Default for EdgeEmphasisScale {
    fn default() -> Self {
        Self {
            selected: 1.45,
            hovered: 1.25,
            attach_target: 1.65,
            dimmed: 0.9,
            emphasized: 1.15,
            cut_or_splice: 1.55,
            structural: 1.12,
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[non_exhaustive]
pub enum EdgeEmphasisMode {
    #[default]
    Default,
    Custom(EdgeEmphasisScale),
    None,
}

/// Renderer-neutral inputs. Widths are logical pixels at zoom one. Dash lengths
/// and animation speed remain screen-space values at every zoom.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct EdgeVisualOptions {
    pub emphasis_mode: EdgeEmphasisMode,
    pub kind: EdgeKind,
    pub proxied: bool,
    pub role: EdgeVisualRole,
    pub zoom: f32,
    pub width_px: f32,
    pub end_width_px: Option<f32>,
    /// `None` inherits, `Some(None)` forces solid, and `Some(Some(_))` forces dashes.
    pub dash: Option<Option<(f32, f32)>>,
    pub animated: bool,
    pub speed_px_per_sec: f32,
    pub elapsed_secs: f64,
    pub reduce_motion: bool,
    pub hover_progress: Option<f32>,
    pub emphasis_dim: Option<f32>,
}

impl Default for EdgeVisualOptions {
    fn default() -> Self {
        Self::new(EdgeKind::Flow, 1.0, 2.0)
    }
}

impl EdgeVisualOptions {
    #[must_use]
    pub const fn new(kind: EdgeKind, zoom: f32, width_px: f32) -> Self {
        Self {
            kind,
            proxied: false,
            role: EdgeVisualRole::Default,
            emphasis_mode: EdgeEmphasisMode::Default,
            zoom,
            width_px,
            end_width_px: None,
            dash: None,
            animated: false,
            speed_px_per_sec: 36.0,
            elapsed_secs: 0.0,
            reduce_motion: false,
            hover_progress: None,
            emphasis_dim: None,
        }
    }

    #[must_use]
    pub const fn with_hover_progress(mut self, progress: f32) -> Self {
        self.hover_progress = Some(progress);
        self
    }
    #[must_use]
    pub const fn with_emphasis_dim(mut self, progress: f32) -> Self {
        self.emphasis_dim = Some(progress);
        self
    }
    #[must_use]
    pub const fn with_role(mut self, role: EdgeVisualRole) -> Self {
        self.role = role;
        self
    }

    #[must_use]
    pub const fn with_proxied(mut self, proxied: bool) -> Self {
        self.proxied = proxied;
        self
    }

    #[must_use]
    pub const fn with_end_width(mut self, end_width_px: f32) -> Self {
        self.end_width_px = Some(end_width_px);
        self
    }

    #[must_use]
    pub const fn with_dash(mut self, on_px: f32, off_px: f32) -> Self {
        self.dash = Some(Some((on_px, off_px)));
        self
    }

    #[must_use]
    pub const fn without_dash(mut self) -> Self {
        self.dash = Some(None);
        self
    }

    #[must_use]
    pub const fn with_animation(mut self, speed_px_per_sec: f32, elapsed_secs: f64) -> Self {
        self.animated = true;
        self.speed_px_per_sec = speed_px_per_sec;
        self.elapsed_secs = elapsed_secs;
        self
    }

    #[must_use]
    pub const fn with_reduce_motion(mut self, reduce_motion: bool) -> Self {
        self.reduce_motion = reduce_motion;
        self
    }
}

/// Canonical screen-space geometry and motion policy, independent of theme colors.
/// Hosts apply `halo_alpha` to their resolved color unless a custom halo overrides it,
/// and request animation ticks only when `moving` ink is actually visible.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct EdgeVisualSpec {
    pub width_px: f32,
    pub end_width_px: f32,
    /// Width before interaction feedback, for shared fork trunks.
    pub resting_width_px: f32,
    pub resting_end_width_px: f32,
    pub role_multiplier: f32,
    /// Total extra stroke diameter in logical pixels (capped at [`MAX_HALO_WIDTH_PX`]).
    /// Per-side radial spread is [`halo_per_side_spread_px`] (`2.75 px` per side for `5.5`).
    pub halo_width_px: f32,
    pub halo_alpha: f32,
    pub dash: Option<(f32, f32)>,
    pub phase_px: f64,
    pub moving: bool,
}

/// Resolve shared adapter width, halo and dash policy. Invalid zoom returns `None`.
/// Invalid widths fall back to two pixels (or the source width for a taper endpoint).
/// Resting structural strokes use 1.12x width and dimmed strokes use 0.9x width.
/// Reduced motion and every other non-moving state reset phase and never add implicit dashes.
#[must_use]
pub fn resolve_edge_visual_spec(options: EdgeVisualOptions) -> Option<EdgeVisualSpec> {
    if !options.zoom.is_finite() || options.zoom <= 0.0 {
        return None;
    }
    let valid_width = |width: f32| width.is_finite() && width > 0.0;
    let width = if valid_width(options.width_px) {
        options.width_px
    } else {
        2.0
    };
    let zoom_scale = options.zoom.sqrt();
    let scaled = |width: f32| (width * zoom_scale).clamp(1.0, MAX_STROKE_WIDTH_PX);
    let end_width = options.end_width_px.filter(|width| valid_width(*width));
    let end_width = scaled(end_width.unwrap_or(width));
    let width = scaled(width);
    let scale = match options.emphasis_mode {
        EdgeEmphasisMode::Default => EdgeEmphasisScale::default(),
        EdgeEmphasisMode::Custom(s) => s,
        EdgeEmphasisMode::None => EdgeEmphasisScale {
            selected: 1.,
            hovered: 1.,
            attach_target: 1.,
            dimmed: 1.,
            emphasized: 1.,
            cut_or_splice: 1.,
            structural: 1.,
        },
    };
    let valid = |v: f32| if v.is_finite() && v > 0. { v } else { 1. };
    let resting_factor = if options.kind == EdgeKind::Structural {
        valid(scale.structural)
    } else {
        1.0
    };
    let (factor, halo_alpha) = match options.role {
        EdgeVisualRole::KnifeCut | EdgeVisualRole::SpliceTarget => {
            (valid(scale.cut_or_splice), 0.28)
        }
        EdgeVisualRole::AttachTarget { .. } => (valid(scale.attach_target), 0.32),
        EdgeVisualRole::Selected => (valid(scale.selected), 0.22),
        EdgeVisualRole::Emphasized => (valid(scale.emphasized), 0.14),
        EdgeVisualRole::Dimmed | EdgeVisualRole::Default | EdgeVisualRole::Hovered => {
            let progress = |value: Option<f32>, active| {
                value
                    .filter(|v| v.is_finite())
                    .unwrap_or(f32::from(active))
                    .clamp(0.0, 1.0)
            };
            let hover = progress(
                options.hover_progress,
                options.role == EdgeVisualRole::Hovered,
            );
            let dim = progress(options.emphasis_dim, options.role == EdgeVisualRole::Dimmed);
            let base = resting_factor * (1.0 - dim) + valid(scale.dimmed) * dim;
            (
                base * (1.0 - hover) + valid(scale.hovered) * hover,
                0.22 * hover,
            )
        }
    };
    let phase = options.elapsed_secs * f64::from(options.speed_px_per_sec);
    let moving = options.animated
        && !options.reduce_motion
        && options.role.allows_dash_animation()
        && options.speed_px_per_sec.is_finite()
        && options.speed_px_per_sec.abs() > 1e-3
        && phase.is_finite();
    let default_dash = if options.proxied {
        Some((4.0, 4.0))
    } else if options.kind == EdgeKind::Reference {
        Some((7.0, 5.0))
    } else {
        None
    };
    let dash = options
        .dash
        .unwrap_or(default_dash.or(moving.then_some(DEFAULT_ANIMATED_DASH_PATTERN)))
        .and_then(sanitize_dash_pattern);
    let moving = moving && dash.is_some();
    Some(EdgeVisualSpec {
        width_px: (width * factor).clamp(1.0, MAX_STROKE_WIDTH_PX),
        end_width_px: (end_width * factor).clamp(1.0, MAX_STROKE_WIDTH_PX),
        resting_width_px: (width * resting_factor).clamp(1., MAX_STROKE_WIDTH_PX),
        resting_end_width_px: (end_width * resting_factor).clamp(1., MAX_STROKE_WIDTH_PX),
        role_multiplier: factor / resting_factor,
        halo_width_px: if halo_alpha > 0.0 { 5.5 } else { 0.0 },
        halo_alpha,
        dash,
        phase_px: if moving { phase } else { 0.0 },
        moving,
    })
}

/// Maximum outline width for a marker. Filled markers and invalid metrics have no outline.
/// The bar cap reserves antialias clearance at the attachment border, subject to its minimum width.
#[must_use]
pub fn marker_stroke_width_cap(kind: EdgeMarkerKind, metrics: MarkerMetrics) -> f32 {
    if !metrics.is_visible() {
        return 0.0;
    }
    let maximum = match kind {
        EdgeMarkerKind::Arrow | EdgeMarkerKind::DiamondOpen | EdgeMarkerKind::CrowFoot => {
            2.4 * metrics.scale
        }
        EdgeMarkerKind::CircleOpen => (metrics.radius_px * 0.6).max(1.4 * metrics.scale),
        EdgeMarkerKind::Bar => {
            (2.0 * metrics.center_inset_px - metrics.scale).max(1.8 * metrics.scale)
        }
        _ => return 0.0,
    };
    if maximum.is_finite() { maximum } else { 0.0 }
}

/// Uniformly clamp marker outlines independently of a thick or tapered shaft.
/// Non-finite requested widths resolve to the nearest bound, with NaN using the minimum.
#[must_use]
pub fn resolve_marker_stroke_width(
    kind: EdgeMarkerKind,
    metrics: MarkerMetrics,
    width_px: f32,
) -> f32 {
    let maximum = marker_stroke_width_cap(kind, metrics);
    if maximum <= 0.0 {
        return 0.0;
    }
    let minimum_scale = if kind == EdgeMarkerKind::Bar {
        1.8
    } else {
        1.4
    };
    width_px.max(minimum_scale * metrics.scale).min(maximum)
}

/// Screen-space distances from the untrimmed path origin. Gradient, taper and dash
/// phase use the entire path, including backoffs, marker trims and label gaps.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct EdgeStrokeInterval {
    pub path: Range<f64>,
    pub shaft: Range<f64>,
    pub source_tip_px: f64,
    pub target_tip_px: f64,
    pub source_metrics: MarkerMetrics,
    pub target_metrics: MarkerMetrics,
}

impl EdgeStrokeInterval {
    #[must_use]
    pub fn progress(&self, distance_px: f64) -> f64 {
        ((distance_px - self.path.start) / (self.path.end - self.path.start)).clamp(0., 1.)
    }
}

/// Resolve both endpoint backoffs and marker chords before clipping. An empty
/// shaft still permits marker painting. Include host and scene backoffs once.
#[must_use]
pub fn resolve_edge_stroke_interval(
    total_len: f64,
    start_trim: f64,
    end_trim: f64,
    zoom: f32,
    marker_scale: f32,
    source: EdgeMarkerKind,
    target: EdgeMarkerKind,
) -> Option<EdgeStrokeInterval> {
    if !total_len.is_finite() || !start_trim.is_finite() || !end_trim.is_finite() {
        return None;
    }
    let source_tip_px = start_trim.max(0.0);
    let target_tip_px = total_len - end_trim.max(0.0);
    if source_tip_px >= target_tip_px {
        return None;
    }
    let source_metrics = crate::marker_metrics(source, zoom, marker_scale);
    let target_metrics = crate::marker_metrics(target, zoom, marker_scale);
    let start = (source_tip_px + f64::from(source_metrics.shaft_trim_px)).min(target_tip_px);
    let end = (target_tip_px - f64::from(target_metrics.shaft_trim_px)).max(start);
    Some(EdgeStrokeInterval {
        path: 0.0..total_len,
        shaft: start..end,
        source_tip_px,
        target_tip_px,
        source_metrics,
        target_metrics,
    })
}

/// Resolve marker trims and projecting caps using finalized screen-space widths.
/// Pass the host trims separately from the scene backoff, which applies only when the target
/// marker kind is present. Backoffs are clamped to zero individually.
/// For open arrows, bars, and crow's feet, solve `cap_trim = radius / (1 - inward_slope)` at the
/// original shaft endpoint so tapering caps meet the marker without protruding.
#[allow(clippy::too_many_arguments)]
#[must_use]
pub fn resolve_edge_stroke_interval_with_cap(
    total_len: f64,
    start_trim: f64,
    end_trim: f64,
    zoom: f32,
    marker_scale: f32,
    source: EdgeMarkerKind,
    target: EdgeMarkerKind,
    start_width_px: f32,
    end_width_px: f32,
    cap: StrokeCap,
    target_marker_backoff_px: f32,
) -> Option<EdgeStrokeInterval> {
    if !start_width_px.is_finite()
        || !end_width_px.is_finite()
        || !start_trim.is_finite()
        || !end_trim.is_finite()
        || (target != EdgeMarkerKind::None && !target_marker_backoff_px.is_finite())
        || start_width_px < 0.0
        || end_width_px < 0.0
    {
        return None;
    }
    let target_backoff = if target == EdgeMarkerKind::None {
        0.0
    } else {
        f64::from(target_marker_backoff_px.max(0.0))
    };
    let mut interval = resolve_edge_stroke_interval(
        total_len,
        start_trim.max(0.0),
        end_trim.max(0.0) + target_backoff,
        zoom,
        marker_scale,
        source,
        target,
    )?;
    if cap != StrokeCap::Butt {
        let start_radius = f64::from(start_width_px) * 0.5;
        let radius_delta = f64::from(end_width_px - start_width_px) * 0.5;
        let slope = radius_delta / total_len;
        let cap_trim = |distance: f64, inward_slope: f64| {
            let radius = start_radius + radius_delta * interval.progress(distance);
            radius / (1.0_f64 - inward_slope).max(f64::EPSILON)
        };
        let mut shaft = interval.shaft.clone();
        if matches!(
            source,
            EdgeMarkerKind::Bar | EdgeMarkerKind::Arrow | EdgeMarkerKind::CrowFoot
        ) && interval.source_metrics.is_visible()
        {
            shaft.start = (shaft.start + cap_trim(shaft.start, slope)).min(shaft.end);
        }
        if matches!(
            target,
            EdgeMarkerKind::Bar | EdgeMarkerKind::Arrow | EdgeMarkerKind::CrowFoot
        ) && interval.target_metrics.is_visible()
        {
            shaft.end = (shaft.end - cap_trim(shaft.end, -slope)).max(shaft.start);
        }
        interval.shaft = shaft;
    }
    Some(interval)
}

/// A vertex and its absolute arc length, including clipped and hidden portions.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StrokeSample {
    pub point: ViewPoint,
    pub distance_px: f64,
}

/// Liang-Barsky parameter interval inside a positive finite rectangle.
/// A corner touch has zero extent. A stationary point inside covers [0, 1].
#[must_use]
pub fn clip_segment_to_rect_f64(a: ViewPoint, b: ViewPoint, clip: ViewRect) -> Option<(f64, f64)> {
    if !a.is_finite() || !b.is_finite() || !clip.is_positive_finite() {
        return None;
    }
    clip_axes([
        (a.x, b.x, clip.origin.x, clip.size.width),
        (a.y, b.y, clip.origin.y, clip.size.height),
    ])
    .filter(|(enter, exit)| enter < exit)
}

/// Inclusive Liang-Barsky interval. The caller decides whether point contact counts.
pub(crate) fn clip_axes(axes: [(f32, f32, f32, f32); 2]) -> Option<(f64, f64)> {
    let mut enter = 0.0_f64;
    let mut exit = 1.0_f64;
    for (start, end, origin, size) in axes {
        let delta = f64::from(end) - f64::from(start);
        let lo = f64::from(origin) - f64::from(start);
        let hi = lo + f64::from(size);
        if delta == 0.0 {
            if lo > 0.0 || hi < 0.0 {
                return None;
            }
        } else {
            let (t0, t1) = (lo / delta, hi / delta);
            enter = enter.max(t0.min(t1));
            exit = exit.min(t0.max(t1));
            if enter > exit {
                return None;
            }
        }
    }
    Some((enter, exit))
}

/// Label clearance including the stroke, per-side halo spread (from total extra diameter
/// `halo_width_px`), projecting cap and one AA pixel.
#[must_use]
pub fn knockout_margin_px(
    padding_px: f32,
    half_width_px: f32,
    halo_width_px: f32,
    cap: StrokeCap,
) -> f32 {
    let allowance = if cap == StrokeCap::Butt {
        0.0
    } else {
        half_width_px
    };
    let margin =
        padding_px + half_width_px + halo_per_side_spread_px(halo_width_px) + allowance + 1.0;
    if margin.is_finite() { margin } else { 0.0 }
}

#[must_use]
pub fn expand_knockout_rects(rects: &[ViewRect], margin_px: f32) -> Vec<ViewRect> {
    let mut out = Vec::new();
    expand_knockout_rects_into(rects, margin_px, &mut out);
    out
}

pub fn expand_knockout_rects_into(rects: &[ViewRect], margin_px: f32, out: &mut Vec<ViewRect>) {
    out.clear();
    let margin = margin_px.max(0.0);
    out.extend(
        rects
            .iter()
            .copied()
            .filter(|r| r.is_positive_finite())
            .map(|r| {
                ViewRect::new(
                    ViewPoint::new(r.origin.x - margin, r.origin.y - margin),
                    ViewSize::new(r.size.width + 2.0 * margin, r.size.height + 2.0 * margin),
                )
            })
            .filter(|r| r.is_positive_finite()),
    );
}

#[must_use]
pub fn sanitize_dash_pattern(dash: (f32, f32)) -> Option<(f32, f32)> {
    sanitize_dash_pattern_min(dash, 1.0)
}

/// Allow callers drawing fine paths to choose a subpixel lower bound.
#[must_use]
pub fn sanitize_dash_pattern_min((on, off): (f32, f32), min_px: f32) -> Option<(f32, f32)> {
    const MAX: f32 = 4096.0;
    if !min_px.is_finite()
        || min_px <= 0.0
        || min_px > MAX
        || !on.is_finite()
        || on <= 0.0
        || !off.is_finite()
        || off <= 0.0
    {
        return None;
    }
    Some((on.clamp(min_px, MAX), off.clamp(min_px, MAX)))
}

type Segment = (ViewPoint, ViewPoint, f64);

pub(crate) fn sample((a, b, length): Segment, base: f64, offset: f64) -> StrokeSample {
    let t = offset / length;
    let lerp = |x, y| (f64::from(x) * (1.0 - t) + f64::from(y) * t) as f32;
    StrokeSample {
        point: ViewPoint::new(lerp(a.x, b.x), lerp(a.y, b.y)),
        distance_px: base + offset,
    }
}

// Work in segment-local pixels. The visitor can stop as soon as it finds ink
// or exhausts its budget, even on a path with a very long hidden suffix.
pub(crate) fn visit_intervals(
    segments: &[Segment],
    extent: Range<f64>,
    clip: ViewRect,
    knockouts: &[ViewRect],
    gaps: &[Range<f64>],
    intervals: &mut Vec<(f64, f64)>,
    mut visit: impl FnMut(Segment, f64, Range<f64>) -> bool,
) -> bool {
    if extent.is_empty() || !clip.is_positive_finite() {
        return false;
    }
    let mut distance = 0.0;

    for &segment @ (a, b, length) in segments {
        if distance >= extent.end {
            break;
        }
        if !length.is_finite() || length < 0.0 {
            break;
        }
        let base = distance;
        distance += length;
        if length == 0.0 || a == b || distance <= extent.start {
            continue;
        }
        let Some((lo, hi)) = clip_segment_to_rect_f64(a, b, clip) else {
            continue;
        };
        let start = (lo * length).max(extent.start - base);
        let end = (hi * length).min(extent.end - base);
        if start >= end {
            continue;
        }
        let mut visible_ink = |span: Range<f64>| {
            let mut cursor = span.start;
            for gap in &gaps[gaps.partition_point(|g| g.end <= base)..] {
                let left = gap.start - base;
                if left >= span.end {
                    break;
                }
                if cursor < left && visit(segment, base, cursor..left) {
                    return true;
                }
                cursor = cursor.max(gap.end - base);
                if cursor >= span.end {
                    return false;
                }
            }
            cursor < span.end && visit(segment, base, cursor..span.end)
        };
        if knockouts.is_empty() {
            if visible_ink(start..end) {
                return true;
            }
            continue;
        }
        visible_segment_intervals_outside_rects_f64(a, b, knockouts, intervals);
        for &(from, to) in intervals.iter() {
            let visible = start.max(from * length)..end.min(to * length);
            if !visible.is_empty() && visible_ink(visible) {
                return true;
            }
        }
    }
    false
}

/// Test the solid shaft, including trims and label holes, regardless of dash phase.
#[must_use]
pub fn segments_intersect_rect(
    segments: &[Segment],
    extent_px: Range<f64>,
    clip: ViewRect,
    knockouts: &[ViewRect],
) -> bool {
    segments_intersect_rect_with_gaps_scratch(
        segments,
        extent_px,
        clip,
        knockouts,
        &[],
        &mut Vec::new(),
    )
}

/// Walk already flattened `(from, to, length_px)` segments in order. Returns
/// true exactly when a non-degenerate run was emitted. A positive phase shifts
/// ink forward: a sample at distance `d` is on when
/// `(d - phase_px).rem_euclid(on + off) < on`.
///
/// Pass a pattern from [`sanitize_dash_pattern`] or [`sanitize_dash_pattern_min`].
/// Invalid patterns give a solid stroke. The budget counts visible dashed runs
/// across the whole path, including runs split by holes, and ignores solid ink.
#[allow(clippy::too_many_arguments)]
pub fn walk_visible_stroke_runs(
    segments: &[Segment],
    extent_px: Range<f64>,
    clip: ViewRect,
    knockouts: &[ViewRect],
    dash: Option<(f32, f32)>,
    phase_px: f64,
    max_dashes: usize,
    emit: impl FnMut(&[StrokeSample]),
) -> bool {
    walk_visible_stroke_runs_with_gaps(
        segments,
        extent_px,
        clip,
        knockouts,
        &[],
        dash,
        phase_px,
        max_dashes,
        emit,
    )
}

/// Convert normalized crossing centers to sorted, disjoint ranges in path pixels.
#[must_use]
pub fn resolve_crossing_arc_gaps(
    total_len_px: f64,
    gaps: &[crate::EdgeCrossingGap],
) -> Vec<Range<f64>> {
    let mut ranges = Vec::new();
    resolve_crossing_arc_gaps_into(total_len_px, gaps, &mut ranges);
    ranges
}

pub fn resolve_crossing_arc_gaps_into(
    total_len_px: f64,
    gaps: &[crate::EdgeCrossingGap],
    ranges: &mut Vec<Range<f64>>,
) {
    resolve_path_crossing_gaps_into(&[], total_len_px, gaps, ranges);
}

/// Keep the middle 55% open, with linear coverage along either shoulder.
pub fn halo_fade_boundaries(span: &Range<f64>) -> Range<f64> {
    let feather = (span.end - span.start) * 0.225;
    span.start + feather..span.end - feather
}

/// For soft crossings, narrow each cut to its clear center and retain the original
/// spans for [crossing_coverage]. Hard crossings leave the cuts unchanged.
pub fn prepare_crossing_fades_into(
    soft: bool,
    cuts: &mut [Range<f64>],
    fades: &mut Vec<Range<f64>>,
    stops: &mut Vec<f64>,
) {
    fades.clear();
    stops.clear();
    if soft {
        for cut in cuts {
            let fade = cut.clone();
            *cut = halo_fade_boundaries(&fade);
            stops.extend([fade.start, cut.start, cut.end, fade.end]);
            fades.push(fade);
        }
    }
}

pub fn crossing_coverage(fades: &[Range<f64>], d: f64) -> f32 {
    let i = fades.partition_point(|span| span.end <= d);
    let Some(span) = fades.get(i).filter(|s| d > s.start) else {
        return 1.;
    };
    let cut = halo_fade_boundaries(span);
    if d < cut.start {
        ((cut.start - d) / (cut.start - span.start)) as f32
    } else if d > cut.end {
        ((d - cut.end) / (span.end - cut.end)) as f32
    } else {
        0.
    }
}

/// Arc distances are global. Each interruption is confined to the continuous
/// subpath containing its center, including when the width exceeds that leg.
/// Pass the sorted moves from [StrokeWalkScratch::subpath_starts].
pub fn resolve_path_crossing_gaps_into(
    moves: &[(usize, f64)],
    total_len_px: f64,
    gaps: &[crate::EdgeCrossingGap],
    ranges: &mut Vec<Range<f64>>,
) {
    ranges.clear();
    if !total_len_px.is_finite() || total_len_px <= 0.0 {
        return;
    }
    ranges.extend(gaps.iter().filter_map(|g| {
        if !(0.0..=1.0).contains(&g.arc_fraction)
            || !g.width_px.is_finite()
            || g.width_px <= 0.0
            || !g.center_canvas.is_finite()
        {
            return None;
        }
        let center = g.fraction() * total_len_px;
        let half = 0.5 * f64::from(g.width_px);
        let i = moves.partition_point(|m| m.1 <= center);
        let lo = if i == 0 { 0. } else { moves[i - 1].1 };
        let hi = moves.get(i).map_or(total_len_px, |m| m.1);
        let range = (center - half).max(lo)..(center + half).min(hi);
        (!range.is_empty()).then_some(range)
    }));
    ranges.sort_unstable_by(|a, b| a.start.total_cmp(&b.start));
    ranges.dedup_by(|next, prev| {
        if next.start > prev.end
            || (next.start == prev.end
                && moves
                    .binary_search_by(|m| m.1.total_cmp(&next.start))
                    .is_ok())
        {
            return false;
        }
        prev.end = prev.end.max(next.end);
        true
    });
}

/// Replace interior crossing gaps with raised cubics in canvas space. On failure
/// or when no bridge is needed, leave `out` empty and return `false` so the caller
/// can reuse the original commands.
pub fn build_bridge_path_into(
    commands: &[PathCommand],
    viewport: ViewportTransform,
    crossing_gaps: &[EdgeCrossingGap],
    walk: &mut StrokeWalkScratch,
    out: &mut Vec<PathCommand>,
) -> bool {
    out.clear();
    let Some(total) =
        flatten_edge_path_to_screen_into(commands, viewport, STROKE_TOLERANCE_PX, walk)
    else {
        return false;
    };
    resolve_path_crossing_gaps_into(&walk.subpath_starts, total, crossing_gaps, &mut walk.gaps);
    if append_bridges(walk, viewport, total, out).is_none() {
        out.clear();
    }
    !out.is_empty()
}

fn append_bridges(
    walk: &StrokeWalkScratch,
    viewport: ViewportTransform,
    total: f64,
    out: &mut Vec<PathCommand>,
) -> Option<()> {
    let mut cuts = walk
        .gaps
        .iter()
        .filter(|gap| gap.start > 0.0 && gap.end < total)
        .peekable();
    cuts.peek()?;

    let mut moves = walk.subpath_starts.iter().peekable();
    let mut base = 0.0;
    let mut start: Option<CanvasPoint> = None;
    for (index, &segment @ (a, b, len)) in walk.screen_segments.iter().enumerate() {
        if index == 0 || moves.next_if(|m| m.0 == index).is_some() {
            if start.take().is_some() {
                cuts.next();
            }
            out.push(PathCommand::MoveTo(a.to_canvas_point(viewport)?));
        }
        let end = base + len;
        while let Some(gap) = cuts.peek() {
            let d = if start.is_some() { gap.end } else { gap.start };
            // At a MoveTo, finish the old arm's cut but defer the new arm's start.
            if d > end
                || (d == end && start.is_none() && moves.peek().is_some_and(|m| m.0 == index + 1))
            {
                break;
            }
            let p = sample(segment, base, (d - base).clamp(0.0, len))
                .point
                .to_canvas_point(viewport)?;
            if let Some(first) = start.take() {
                let (dx, dy) = (p.x - first.x, p.y - first.y);
                let sign = if dx < 0.0 || (dx == 0.0 && dy < 0.0) {
                    -1.0
                } else {
                    1.0
                };
                let raise = |q: CanvasPoint| {
                    CanvasPoint::new(q.x + sign * dy * 0.66, q.y - sign * dx * 0.66)
                };
                let (control1, control2) = (raise(first), raise(p));
                if !control1.is_finite() || !control2.is_finite() {
                    return None;
                }
                out.push(PathCommand::CubicTo {
                    control1,
                    control2,
                    to: p,
                });
                cuts.next();
            } else {
                out.push(PathCommand::LineTo(p));
                start = Some(p);
            }
        }
        if start.is_none() {
            out.push(PathCommand::LineTo(b.to_canvas_point(viewport)?));
        }
        base = end;
    }
    Some(())
}

/// Walk stroke runs with sorted, merged arc gaps from [`resolve_crossing_arc_gaps`].
/// Distances and dash phase stay relative to the full, uncut path.
#[allow(clippy::too_many_arguments)]
pub fn walk_visible_stroke_runs_with_gaps(
    segments: &[Segment],
    extent_px: Range<f64>,
    clip: ViewRect,
    knockouts: &[ViewRect],
    crossing_arc_gaps: &[Range<f64>],
    dash: Option<(f32, f32)>,
    phase_px: f64,
    max_dashes: usize,
    emit: impl FnMut(&[StrokeSample]),
) -> bool {
    walk_visible_stroke_runs_with_scratch(
        segments,
        extent_px,
        clip,
        knockouts,
        crossing_arc_gaps,
        dash,
        phase_px,
        max_dashes,
        &mut Vec::new(),
        &mut Vec::new(),
        emit,
    )
}

/// Like the gap-aware walker, borrowing disjoint fields of [StrokeWalkScratch].
#[allow(clippy::too_many_arguments)]
pub fn walk_visible_stroke_runs_with_scratch(
    segments: &[Segment],
    extent_px: Range<f64>,
    clip: ViewRect,
    knockouts: &[ViewRect],
    crossing_arc_gaps: &[Range<f64>],
    dash: Option<(f32, f32)>,
    phase_px: f64,
    max_dashes: usize,
    intervals: &mut Vec<(f64, f64)>,
    run: &mut Vec<StrokeSample>,
    mut emit: impl FnMut(&[StrokeSample]),
) -> bool {
    run.clear();
    let pattern = dash.and_then(|(on, off)| {
        let (on, off) = (f64::from(on), f64::from(off));
        let period = on + off;
        if on <= 0.0 || off <= 0.0 || !period.is_finite() {
            return None;
        }
        let phase = if phase_px.is_finite() {
            phase_px.rem_euclid(period)
        } else {
            0.0
        };
        Some((on, period, phase))
    });
    if pattern.is_some() && max_dashes == 0 {
        return false;
    }
    let mut remaining = max_dashes;
    // Bound search across the entire path, independently of the output budget.
    let mut work = max_dashes.saturating_mul(8).saturating_add(256);

    let mut emitted = false;
    visit_intervals(
        segments,
        extent_px,
        clip,
        knockouts,
        crossing_arc_gaps,
        intervals,
        |segment, base, span| {
            let mut append = |from, to| {
                let start = sample(segment, base, from);
                let end = sample(segment, base, to);
                if start.point == end.point {
                    return false;
                }
                // Both coordinates and absolute distance must match across a join.
                if from != 0.0 || run.last() != Some(&start) {
                    if !run.is_empty() {
                        emit(run);
                        emitted = true;
                        run.clear();
                    }
                    if pattern.is_some() {
                        if remaining == 0 {
                            return true;
                        }
                        remaining -= 1;
                    }
                    run.push(start);
                }
                run.push(end);
                false
            };
            let Some((on, period, phase)) = pattern else {
                return append(span.start, span.end);
            };
            // Jump directly to the first potentially visible dash. Step locally
            // so the offscreen prefix never consumes the budget or the step.
            let mut cursor = -(base + span.start - phase).rem_euclid(period);
            let visible = span.end - span.start;
            // Also bound work when tiny dashes round to identical f32 points.
            // The first period can start in a gap or continue an existing run.
            while cursor < visible {
                if work == 0 {
                    return true;
                }
                work -= 1;
                let from = cursor.max(0.0);
                let to = (cursor + on).min(visible);
                let end = if to == visible {
                    span.end
                } else {
                    span.start + to
                };
                if from < to && append(span.start + from, end) {
                    return true;
                }
                // Skip cycles wholly inside the current f32 rounding cell. Keep
                // the cycle straddling its boundary, including ties-to-even.
                let mut next = cursor + period;
                if from < to
                    && sample(segment, base, span.start + from).point
                        == sample(segment, base, end).point
                {
                    let (a, b, len) = segment;
                    let p = sample(segment, base, end).point;
                    let boundary = |a: f32, b: f32, p: f32| {
                        if a == b {
                            return f64::INFINITY;
                        }
                        let adjacent = if b > a { p.next_up() } else { p.next_down() };
                        let mid = (f64::from(p) + f64::from(adjacent)) * 0.5;
                        len * ((mid - f64::from(a)) / (f64::from(b) - f64::from(a))) - span.start
                    };
                    let stop = boundary(a.x, b.x, p.x).min(boundary(a.y, b.y, p.y));
                    next = next.max(cursor + (((stop - cursor) / period).floor() - 1.0) * period);
                }
                if next <= cursor {
                    break;
                }
                cursor = next;
            }
            false
        },
    );
    if !run.is_empty() {
        emit(run);
        emitted = true;
    }
    emitted
}

impl SharedTrunkPaintItem {
    /// If the marker cannot fit between the requested inset and the junction,
    /// pin its tip to the source. Carry only the excess clearance onto each leg.
    pub(crate) fn split_backoff(
        &self,
        zoom: f32,
        marker: EdgeMarkerKind,
        scale: f32,
        backoff: f32,
    ) -> (f32, f32) {
        if self.group.family != crate::TrunkFamily::OrganicTrunk {
            return (backoff, 0.);
        }
        let metrics = crate::marker_metrics(marker, zoom, scale);
        let extent = metrics
            .length_px
            .max(metrics.shaft_trim_px)
            .max(metrics.center_inset_px + metrics.radius_px);
        let excess = backoff.max(0.) + extent - self.stem_length * zoom;
        if excess >= 0. {
            (0., excess)
        } else {
            (backoff, 0.)
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Junction<C> {
    width: f32,
    backoff: f32,
    color: C,
    plain: bool,
}

#[derive(Debug, Clone, Copy)]
struct RetainedLegJunction {
    width_px: f32,
    backoff_px: f32,
}

impl RetainedLegJunction {
    fn apply<C>(self, ink: &mut crate::ResolvedEdgeInk<C>) {
        ink.width_px = self.width_px;
        ink.shared_leg = true;
        ink.end_width_px = ink.width_at(1.);
        ink.tapered = true;
        ink.source_marker = EdgeMarkerKind::None;
        ink.source_backoff_px = self.backoff_px;
    }
}

/// Resting style consensus is independent of LOD, feedback and paint order.
#[derive(Debug, Clone)]
pub struct TrunkStyleAccumulator<C> {
    groups: FxHashMap<TrunkGroupKey, EdgeStyle<C>>,
    junctions: FxHashMap<TrunkGroupKey, Junction<C>>,
    retained: FxHashMap<TrunkGroupKey, EdgeStyle<C>>,
    edges: FxHashMap<crate::ViewEdgeId, EdgeStyle<C>>,
    edge_groups: FxHashMap<crate::ViewEdgeId, TrunkGroupKey>,
    exiting_edges: FxHashMap<crate::ViewEdgeId, EdgeStyle<C>>,
    exiting_leg_junctions: FxHashMap<crate::ViewEdgeId, RetainedLegJunction>,
}
impl<C> Default for TrunkStyleAccumulator<C> {
    fn default() -> Self {
        Self {
            groups: FxHashMap::default(),
            junctions: FxHashMap::default(),
            retained: FxHashMap::default(),
            edges: FxHashMap::default(),
            edge_groups: FxHashMap::default(),
            exiting_edges: FxHashMap::default(),
            exiting_leg_junctions: FxHashMap::default(),
        }
    }
}
impl<C: Copy + PartialEq> TrunkStyleAccumulator<C> {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn clear(&mut self) {
        self.edges.clear();
        self.edge_groups.clear();
        self.groups.clear();
        self.junctions.clear();
    }
    /// Call once before clearing the previous live batch. Native colors stay in
    /// the pane-local accumulator, keyed by the same identities as ExitingScene.
    pub fn retain_frame_exits(&mut self, frame: &crate::FramePlan) {
        self.retain_exits(&frame.exiting_trunks);
        let exiting =
            |key: &crate::ViewEdgeId| frame.exiting_edges.iter().any(|e| e.view_edge == *key);
        self.exiting_edges.retain(|key, _| exiting(key));
        self.exiting_leg_junctions.retain(|key, _| exiting(key));
        for ghost in &frame.exiting_edges {
            if let Some(style) = self.edges.get(&ghost.view_edge) {
                self.exiting_edges.insert(ghost.view_edge, *style);
                self.exiting_leg_junctions.remove(&ghost.view_edge);
            }
            if let Some(group) = self.edge_groups.get(&ghost.view_edge)
                && let Some(joint) = self.junctions.get(group)
            {
                self.exiting_leg_junctions.insert(
                    ghost.view_edge,
                    RetainedLegJunction {
                        width_px: joint.width,
                        backoff_px: joint.backoff,
                    },
                );
            }
        }
    }
    pub fn exiting_edge_input(
        &self,
        ghost: &crate::ExitingEdgeItem,
        overrides: EdgeStyle<C>,
        zoom: f32,
        width: f32,
    ) -> EdgeInkInput<C> {
        let base = self
            .exiting_edges
            .get(&ghost.view_edge)
            .copied()
            .unwrap_or_default();
        let mut style = EdgeStyle::merge_over_retained(&base, &overrides);
        if ghost.trunk_group.is_some() || self.exiting_leg_junctions.contains_key(&ghost.view_edge)
        {
            style.source_marker = None;
            style.source_backoff_px = 0.;
        }
        EdgeInkInput::from_styled_exiting_edge(ghost, style, zoom, width)
    }
    /// Restore the last live junction even if siblings still own the stem.
    pub fn join_exiting_leg(
        &self,
        ghost: &crate::ExitingEdgeItem,
        ink: &mut crate::ResolvedEdgeInk<C>,
    ) {
        if let Some(joint) = self.exiting_leg_junctions.get(&ghost.view_edge) {
            joint.apply(ink);
        }
    }
    pub fn exiting_trunk_input(
        &self,
        ghost: &crate::ExitingTrunkItem,
        overrides: EdgeStyle<C>,
        zoom: f32,
        width: f32,
    ) -> EdgeInkInput<C> {
        let mut input = self.exiting_input(ghost, zoom, width);
        input.style = EdgeStyle::merge_over_retained(&input.style, &overrides);
        input
    }
    /// Keep native host styles across the fade without re-querying removed graph rows.
    pub fn retain_exits(&mut self, ghosts: &[crate::ExitingTrunkItem]) {
        self.retained
            .retain(|key, _| ghosts.iter().any(|g| g.trunk.group == *key));
        for ghost in ghosts {
            let key = ghost.trunk.group;
            if let Some(style) = self.groups.get(&key) {
                self.retained.insert(key, *style);
            }
        }
    }
    pub fn exiting_input(
        &self,
        ghost: &crate::ExitingTrunkItem,
        zoom: f32,
        width: f32,
    ) -> EdgeInkInput<C> {
        let t = &ghost.trunk;
        let style = self.retained.get(&t.group).copied().unwrap_or_default();
        let mut input = Self::trunk_input(t, style, zoom, width);
        input.lod_opacity *= ghost.opacity;
        input.reduce_motion = true;
        input
    }
    pub fn record_edge_item(
        &mut self,
        item: &EdgePaintItem,
        style: EdgeStyle<C>,
        fallback: C,
        width: f32,
    ) {
        let mut retained = style;
        retained.color.get_or_insert(fallback);
        retained.width.get_or_insert(width);
        self.edges.insert(item.view_edge, retained);
        if let Some(key) = item.trunk_group {
            self.edge_groups.insert(item.view_edge, key);
            self.record(key, style, fallback, width);
        }
    }
    pub fn record(&mut self, key: TrunkGroupKey, style: EdgeStyle<C>, fallback: C, width: f32) {
        let start = style
            .width
            .filter(|v| v.is_finite() && *v > 0.)
            .unwrap_or(width);
        let end = style
            .end_width
            .filter(|v| v.is_finite() && *v > 0.)
            .unwrap_or(start);
        let mut base = EdgeStyle::new().with_taper(start, end);
        base.color = Some(style.color.unwrap_or(fallback));
        base.opacity = Some(
            style
                .opacity
                .filter(|v| v.is_finite())
                .unwrap_or(1.)
                .clamp(0., 1.),
        );
        base.cap = Some(style.cap.unwrap_or_default());
        base.dash = style.dash;
        base.marker_scale = style.marker_scale;
        base.animated = style.animated;
        base.speed = style.speed;
        base.source_marker = style.source_marker;
        base.marker_color = style.marker_color;
        base.source_marker_color = style.source_marker_color.or(style.marker_color);
        base.source_backoff_px = style.source_backoff_px;
        self.groups
            .entry(key)
            .and_modify(|g| {
                if g.color != base.color {
                    g.color = None;
                }
                if g.dash != base.dash {
                    g.dash = None;
                }
                if g.marker_scale != base.marker_scale {
                    g.marker_scale = None;
                }
                if g.animated != base.animated {
                    g.animated = None;
                }
                if g.speed != base.speed {
                    g.speed = None;
                }
                if g.cap != base.cap {
                    g.cap = None;
                }
                if g.source_marker != base.source_marker {
                    g.source_marker = None;
                }
                if g.marker_color != base.marker_color {
                    g.marker_color = None;
                }
                if g.source_marker_color != base.source_marker_color {
                    g.source_marker_color = None;
                }
                g.source_backoff_px = g.source_backoff_px.max(base.source_backoff_px);
                g.width = Some(g.width.unwrap().min(start));
                g.end_width = Some(g.end_width.unwrap().min(end));
                g.opacity = Some(g.opacity.unwrap().min(base.opacity.unwrap()));
            })
            .or_insert(base);
    }
    pub fn base(&self, key: TrunkGroupKey) -> EdgeStyle<C> {
        self.groups.get(&key).copied().unwrap_or_default()
    }
    /// Apply explicit host overrides before computing either side of the junction.
    pub fn resolve(
        &mut self,
        t: &SharedTrunkPaintItem,
        mut style: EdgeStyle<C>,
        zoom: f32,
        width: f32,
    ) -> EdgeInkInput<C> {
        let g = self.base(t.group);
        style = EdgeStyle::merge_over_retained(&g, &style);
        self.groups.insert(t.group, style);
        Self::trunk_input(t, style, zoom, width)
    }
    fn trunk_input(
        t: &SharedTrunkPaintItem,
        style: EdgeStyle<C>,
        zoom: f32,
        width: f32,
    ) -> EdgeInkInput<C> {
        let mut input = EdgeInkInput::new(t.kind, style, zoom, width);
        input.lod_opacity = t.lod_opacity;
        input.hide_markers = t.hide_markers;
        input.simplified_lod = t.all_simplified;
        input.source_marker = t.source_marker;
        input.source_marker_backoff_px = t.source_marker_backoff_px;
        input.role = crate::EdgeStyleTarget::from_trunk(t).role();
        input.emphasis_dim = Some(f32::from(t.all_dimmed));
        input
    }
    /// Store the authoritative screen-space cross section after zoom and clamping.
    pub fn finish_stem(&mut self, t: &SharedTrunkPaintItem, ink: &mut crate::ResolvedEdgeInk<C>) {
        let w = ink.resting_width_px;
        let joint = w + (ink.resting_end_width_px - w) * t.stem_taper_ratio;
        ink.width_px = w;
        ink.end_width_px = joint;
        ink.tapered = w != joint;
        let (backoff, excess) = t.split_backoff(
            ink.zoom,
            ink.source_marker,
            ink.marker_scale,
            ink.source_backoff_px,
        );
        ink.source_backoff_px = backoff;
        self.junctions.insert(
            t.group,
            Junction {
                width: joint,
                backoff: excess,
                color: ink.start_color,
                plain: !ink.has_gradient && ink.halo.is_none() && ink.dash.is_none(),
            },
        );
    }
    pub fn join_leg(&self, item: &EdgePaintItem, ink: &mut crate::ResolvedEdgeInk<C>) {
        if let Some(joint) = item
            .trunk_group
            .and_then(|g| self.junctions.get(&g).copied())
        {
            ink.matching_junction = joint.plain && joint.color == ink.start_color;
            let retained = RetainedLegJunction {
                width_px: joint.width,
                backoff_px: joint.backoff,
            };
            retained.apply(ink);
        }
    }
}

#[cfg(test)]
use crate::{HandlePosition, NodeId};
#[cfg(test)]
mod tests {
    use super::*;

    fn p(x: f32) -> ViewPoint {
        ViewPoint::new(x, 0.)
    }

    fn rect(x: f32, width: f32) -> ViewRect {
        ViewRect::new(ViewPoint::new(x, -1.), ViewSize::new(width, 2.))
    }

    #[test]
    fn clipping_excludes_tangencies_and_keeps_stationary_points() {
        let clip = rect(0., 2.);
        assert_eq!(
            clip_segment_to_rect_f64(p(3.), p(-1.), clip),
            Some((0.25, 0.75))
        );
        assert_eq!(clip_segment_to_rect_f64(p(1.), p(1.), clip), Some((0., 1.)));
        for (a, b) in [
            (p(-1.), p(0.)),
            (p(-1.), p(-1.)),
            (p(f32::NAN), p(1.)),
            (ViewPoint::new(-1., 0.), ViewPoint::new(1., 2.)),
        ] {
            assert_eq!(clip_segment_to_rect_f64(a, b, clip), None);
        }
        let mut intervals = vec![(0., 1.)];
        visible_segment_intervals_outside_rects_f64(
            p(0.),
            p(8.),
            &[rect(4., 2.), rect(1., 4.), rect(0., -1.)],
            &mut intervals,
        );
        assert_eq!(intervals, [(0., 0.125), (0.75, 1.)]);
        visible_segment_intervals_outside_rects_f64(p(0.), p(0.), &[clip], &mut intervals);
        assert!(intervals.is_empty());
    }

    #[test]
    fn label_clearance_and_pattern_bounds() {
        // `halo_width_px` is total extra stroke diameter (`2.0` -> `1.0` per-side spread):
        // Round/Square = 2 (pad) + 3 (half_w) + 1 (halo/2) + 3 (cap) + 1 (AA) = 10.
        // Butt = 2 (pad) + 3 (half_w) + 1 (halo/2) + 0 (cap) + 1 (AA) = 7.
        for (cap, margin) in [
            (StrokeCap::Round, 10.),
            (StrokeCap::Square, 10.),
            (StrokeCap::Butt, 7.),
        ] {
            assert_eq!(knockout_margin_px(2., 3., 2., cap), margin);
            assert_eq!(knockout_margin_px(0., f32::INFINITY, 2., cap), 0.);
        }
        // Canonical halo diameter clamping and per-side spread.
        assert_eq!(halo_total_extra_width_px(5.5), 5.5);
        assert_eq!(halo_per_side_spread_px(5.5), 2.75);
        assert_eq!(halo_total_extra_width_px(1000.0), MAX_HALO_WIDTH_PX);
        assert_eq!(halo_per_side_spread_px(1000.0), MAX_HALO_WIDTH_PX * 0.5);
        for bad in [0.0, -3.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(halo_total_extra_width_px(bad), 0.0);
            assert_eq!(halo_per_side_spread_px(bad), 0.0);
        }
        let rects = [rect(1., 3.), rect(0., 0.), rect(f32::NAN, 2.)];
        assert_eq!(expand_knockout_rects(&rects, -1.), [rects[0]]);
        assert_eq!(
            expand_knockout_rects(&rects, 2.),
            [ViewRect::new(
                ViewPoint::new(-1., -3.),
                ViewSize::new(7., 6.)
            )]
        );
        assert_eq!(sanitize_dash_pattern((0.01, f32::MAX)), Some((1., 4096.)));
        assert_eq!(
            sanitize_dash_pattern_min((0.01, 0.5), 0.25),
            Some((0.25, 0.5))
        );
        for bad in [0., -1., f32::NAN, f32::INFINITY] {
            assert_eq!(sanitize_dash_pattern((bad, 1.)), None);
            assert_eq!(sanitize_dash_pattern((1., bad)), None);
            assert_eq!(sanitize_dash_pattern_min((1., 1.), bad), None);
        }
    }

    #[test]
    fn long_prefix_keeps_subpixel_holes_and_forward_phase() {
        let prefix = 33_554_432.0;
        let segments = [(p(-prefix), p(0.), f64::from(prefix)), (p(0.), p(20.), 20.)];
        let prefix = f64::from(prefix);
        let mut runs = Vec::new();
        assert!(walk_visible_stroke_runs(
            &segments,
            prefix + 0.125..prefix + 13.,
            rect(0., 16.),
            &[rect(0.25, 0.5)],
            Some((6., 4.)),
            2.,
            3,
            |run| runs.push(run.to_vec()),
        ));
        assert_eq!(runs.len(), 3);
        for (run, expected) in runs.iter().zip([[0.125, 0.25], [0.75, 6.], [10., 13.]]) {
            assert_eq!(run.len(), 2);
            for (sample, x) in run.iter().zip(expected) {
                assert_eq!(sample.point, p(x));
                assert_eq!(sample.distance_px, prefix + f64::from(x));
            }
        }
    }

    #[test]
    fn huge_single_segment_steps_only_visible_ink() {
        let segments = [(p(-268_435_456.), p(1_000_003.), 269_435_459.)];
        let mut count = 0;
        assert!(walk_visible_stroke_runs(
            &segments,
            0.0..f64::INFINITY,
            rect(0., 20.),
            &[rect(4.25, 0.5)],
            Some((1., 1.)),
            0.,
            20,
            |run| {
                let (a, b) = (run[0].point.x, run[1].point.x);
                assert!(a >= -0.0001 && b <= 20.0001);
                assert!(b <= 4.2501 || a >= 4.7499);
                assert!(
                    (a - [0., 2., 4., 4.75, 6., 8., 10., 12., 14., 16., 18.][count]).abs() < 0.0001
                );
                count += 1;
            }
        ));
        assert_eq!(count, 11);
    }

    #[test]
    fn solid_trims_preserve_vertices_but_never_connect_jumps() {
        let segments = [
            (p(0.), p(4.), 4.),
            (p(4.), p(10.), 6.),
            (p(20.), p(24.), 4.),
        ];
        let mut runs = Vec::new();
        assert!(walk_visible_stroke_runs(
            &segments,
            2.0..13.,
            rect(0., 30.),
            &[],
            None,
            0.,
            0,
            |run| {
                runs.push(
                    run.iter()
                        .map(|s| (s.point.x, s.distance_px))
                        .collect::<Vec<_>>(),
                );
            }
        ));
        assert_eq!(
            runs,
            [
                vec![(2., 2.), (4., 4.), (10., 10.)],
                vec![(20., 10.), (23., 13.)]
            ]
        );
        assert!(segments_intersect_rect(
            &segments,
            2.0..13.,
            rect(3., 1.),
            &[]
        ));
        assert!(!segments_intersect_rect(
            &segments,
            2.0..13.,
            rect(3., 1.),
            &[rect(2., 2.)]
        ));
        assert!(!segments_intersect_rect(
            &segments,
            2.0..13.,
            rect(23., 1.),
            &[]
        ));
    }

    #[test]
    fn subpixel_dashes_that_round_to_one_point_do_bounded_work() {
        assert!(!walk_visible_stroke_runs(
            &[(p(1e9), p(1e9 + 128.), 128.)],
            0.0..128.,
            rect(1e9, 128.),
            &[],
            Some((1e-20, 1e-20)),
            0.,
            4,
            |_| panic!()
        ));
    }

    #[test]
    fn budget_caps_visible_dashes_across_holes_and_preserves_the_last_corner() {
        let mut count = 0;
        assert!(walk_visible_stroke_runs(
            &[(p(0.), p(1e6), 1e6)],
            0.0..1e6,
            rect(0., 1e6),
            &[rect(20., 5.)],
            Some((0.25, 0.25)),
            0.,
            MAX_VISIBLE_DASHES,
            |run| {
                assert_eq!(run.len(), 2);
                count += 1;
            }
        ));
        assert_eq!(count, MAX_VISIBLE_DASHES);
        let corner = [(p(0.), p(2.), 2.), (p(2.), ViewPoint::new(2., 8.), 8.)];
        let clip = ViewRect::new(p(0.), ViewSize::new(10., 10.));
        assert!(walk_visible_stroke_runs(
            &corner,
            0.0..10.,
            clip,
            &[],
            Some((4., 2.)),
            0.,
            1,
            |run| {
                assert_eq!(run.len(), 3);
                assert_eq!(run[2].point, ViewPoint::new(2., 2.));
            }
        ));
        for (extent, budget) in [(0.0..10., 0), (4.0..6., 1), (5.0..5., 1)] {
            assert!(!walk_visible_stroke_runs(
                &corner,
                extent,
                clip,
                &[],
                Some((4., 2.)),
                0.,
                budget,
                |_| panic!()
            ));
        }
    }

    #[test]
    fn wing_color_requires_consensus_and_width_is_independent_of_dimming() {
        let parent = NodeId::from_u64(1);
        let side = HandlePosition::Right;
        let mut wings = TrunkStyleAccumulator::new();
        let key = test_group(parent, side);
        let mut record =
            |color, width| wings.record(key, EdgeStyle::new().with_width(width), color, 2.);
        record(7, 4.);
        record(7, 2.);
        assert_eq!(wings.base(key).color, Some(7));
        wings.record(key, EdgeStyle::new(), 8, 5.);
        wings.record(key, EdgeStyle::new(), 7, 3.);
        assert_eq!(wings.base(key).color, None);
        assert_eq!(wings.base(key).width, Some(2.));
        assert_eq!(
            wings.base(test_group(parent, HandlePosition::Left)).width,
            None
        );
    }
    fn test_group(parent: NodeId, side: HandlePosition) -> TrunkGroupKey {
        TrunkGroupKey {
            parent,
            side,
            family: crate::TrunkFamily::ForkSpine,
            source_port: None,
            quantized_anchor: [0; 2],
            geometry: [0; 5],
        }
    }

    #[test]
    fn fork_edges_use_effective_parent_and_skip_unshared_edges() {
        let parent = NodeId::from_u64(1);
        let child = NodeId::from_u64(2);
        let side = HandlePosition::Top;
        let mut item = EdgePaintItem {
            hover_progress: 0.0,
            emphasis_dim: 0.0,
            crossing_gaps: Default::default(),
            paint: Default::default(),
            generation: 0,
            trunk_group: None,
            trunk_taper_ratio: 0.,
            view_edge: crate::ViewEdgeId::Structural(child),
            source: NodeId::from_u64(3),
            target: child,
            effective_source: parent,
            effective_target: child,
            branch_depth: 1,
            root_branch: None,
            source_side: side,
            target_side: HandlePosition::Left,
            has_underline_segment: false,
            kind: crate::EdgeKind::Structural,
            proxied: true,
            selected: false,
            hovered: false,
            emphasis: NodeEmphasis::Dimmed,
            source_marker: crate::EdgeMarkerKind::None,
            simplified_lod: false,
            hide_markers: false,
            lod_opacity: 1.0,
            target_marker: crate::EdgeMarkerKind::None,
            source_marker_backoff_px: 0.,
            target_marker_backoff_px: 0.,
            path: crate::EdgePathRef::Structural(child),
        };
        let mut wings = TrunkStyleAccumulator::new();
        wings.record_edge_item(&item, EdgeStyle::new(), 1, 1.);
        item.trunk_group = Some(test_group(parent, side));
        wings.record_edge_item(&item, EdgeStyle::new(), 2, 2.);
        assert_eq!(wings.base(test_group(parent, side)).color, Some(2));
        assert_eq!(wings.base(test_group(item.source, side)).width, None);
    }
}
