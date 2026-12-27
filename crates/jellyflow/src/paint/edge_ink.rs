//! Renderer-neutral edge ink resolution shared across canvas backends.
//!
//! Resolves stroke widths, role colors, gradients, opacity/dimming, halos, dashes,
//! animation state, markers, and endpoint backoffs in one pass without UI crate dependencies.

use crate::paint::{EdgeHalo, EdgeStyle, EdgeStyleTarget};
use crate::stroke::{
    EdgeStrokePrepareOptions, EdgeVisualOptions, EdgeVisualRole, StrokeCap,
    halo_total_extra_width_px, resolve_edge_visual_spec, resolve_edge_visual_state,
    resolve_summary_bracket_visual_state,
};
use crate::{
    ConnectionPreview, EdgeKind, EdgeMarkerKind, EdgePaintItem, ExitingEdgeItem,
    InteractionPresentation, SummaryBracketPaintItem,
};

fn finite_01(value: f32, fallback: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        fallback
    }
}

fn positive_finite(value: Option<f32>) -> Option<f32> {
    value.filter(|v| v.is_finite() && *v > 0.0)
}

/// Semantic edge color palette supplied by a host theme.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct EdgeInkPalette<C = [u8; 4]> {
    pub background: C,
    pub structural: C,
    pub flow: C,
    pub reference: C,
    pub proxied: C,
    pub selected: C,
    pub hover: C,
    pub cut: C,
    pub splice: C,
    pub attach: C,
    pub valid: C,
    pub invalid: C,
}

impl<C> EdgeInkPalette<C> {
    /// Creates a palette initialized with `background` and `default_edge` for every edge role.
    #[must_use]
    pub const fn new(background: C, default_edge: C) -> Self
    where
        C: Copy,
    {
        Self {
            background,
            structural: default_edge,
            flow: default_edge,
            reference: default_edge,
            proxied: default_edge,
            selected: default_edge,
            hover: default_edge,
            cut: default_edge,
            splice: default_edge,
            attach: default_edge,
            valid: default_edge,
            invalid: default_edge,
        }
    }

    #[must_use]
    pub fn with_background(mut self, color: C) -> Self {
        self.background = color;
        self
    }

    #[must_use]
    pub fn with_structural(mut self, color: C) -> Self {
        self.structural = color;
        self
    }

    #[must_use]
    pub fn with_flow(mut self, color: C) -> Self {
        self.flow = color;
        self
    }

    #[must_use]
    pub fn with_reference(mut self, color: C) -> Self {
        self.reference = color;
        self
    }

    #[must_use]
    pub fn with_proxied(mut self, color: C) -> Self {
        self.proxied = color;
        self
    }

    #[must_use]
    pub fn with_selected(mut self, color: C) -> Self {
        self.selected = color;
        self
    }

    #[must_use]
    pub fn with_hover(mut self, color: C) -> Self {
        self.hover = color;
        self
    }

    #[must_use]
    pub fn with_cut(mut self, color: C) -> Self {
        self.cut = color;
        self
    }

    #[must_use]
    pub fn with_splice(mut self, color: C) -> Self {
        self.splice = color;
        self
    }

    #[must_use]
    pub fn with_attach(mut self, color: C) -> Self {
        self.attach = color;
        self
    }

    #[must_use]
    pub fn with_valid(mut self, color: C) -> Self {
        self.valid = color;
        self
    }

    #[must_use]
    pub fn with_invalid(mut self, color: C) -> Self {
        self.invalid = color;
        self
    }

    /// Returns the resting theme color for an edge kind and proxy flag.
    #[must_use]
    pub const fn base_color(&self, kind: EdgeKind, proxied: bool) -> C
    where
        C: Copy,
    {
        if proxied {
            self.proxied
        } else {
            match kind {
                EdgeKind::Structural => self.structural,
                EdgeKind::Flow => self.flow,
                EdgeKind::Reference => self.reference,
            }
        }
    }

    /// Converts all palette colors with `f`.
    #[must_use]
    pub fn map_color<D>(self, mut f: impl FnMut(C) -> D) -> EdgeInkPalette<D> {
        EdgeInkPalette {
            background: f(self.background),
            structural: f(self.structural),
            flow: f(self.flow),
            reference: f(self.reference),
            proxied: f(self.proxied),
            selected: f(self.selected),
            hover: f(self.hover),
            cut: f(self.cut),
            splice: f(self.splice),
            attach: f(self.attach),
            valid: f(self.valid),
            invalid: f(self.invalid),
        }
    }
}

/// Complete renderer-neutral input to [`resolve_edge_ink`].
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct EdgeInkInput<C = [u8; 4]> {
    pub kind: EdgeKind,
    pub proxied: bool,
    pub role: EdgeVisualRole,
    pub emphasis_mode: crate::EdgeEmphasisMode,
    pub style: EdgeStyle<C>,
    pub default_width_px: f32,
    pub zoom: f32,
    pub dimmed_edge_opacity: f32,
    pub reduce_motion: bool,
    pub elapsed_secs: f64,
    pub source_marker: EdgeMarkerKind,
    pub target_marker: EdgeMarkerKind,
    pub source_marker_backoff_px: f32,
    pub target_marker_backoff_px: f32,
    pub hide_markers: bool,
    pub simplified_lod: bool,
    pub lod_opacity: f32,
    pub hover_progress: Option<f32>,
    pub emphasis_dim: Option<f32>,
    /// Fallback dash pattern used when `style.dash` is `None` (for example `(6.0, 4.0)` on
    /// connection previews).
    pub default_dash: Option<(f32, f32)>,
    /// Fallback resting color used when neither feedback nor `style.color` overrides the stroke.
    pub default_color_override: Option<C>,
}

impl<C> EdgeInkInput<C> {
    /// Creates an edge ink input with resting defaults.
    #[must_use]
    pub const fn new(
        kind: EdgeKind,
        style: EdgeStyle<C>,
        zoom: f32,
        default_width_px: f32,
    ) -> Self {
        Self {
            kind,
            proxied: false,
            role: EdgeVisualRole::Default,
            style,
            emphasis_mode: crate::EdgeEmphasisMode::Default,
            default_width_px,
            zoom,
            dimmed_edge_opacity: 0.2,
            reduce_motion: false,
            elapsed_secs: 0.0,
            source_marker: EdgeMarkerKind::None,
            target_marker: EdgeMarkerKind::None,
            source_marker_backoff_px: 0.,
            target_marker_backoff_px: 0.0,
            hide_markers: false,
            simplified_lod: false,
            lod_opacity: 1.0,
            hover_progress: None,
            emphasis_dim: None,
            default_dash: None,
            default_color_override: None,
        }
    }

    #[must_use]
    pub const fn with_emphasis_mode(mut self, mode: crate::EdgeEmphasisMode) -> Self {
        self.emphasis_mode = mode;
        self
    }
    /// Builds an input from a planned authored or structural edge item.
    #[must_use]
    pub fn from_edge_item(
        item: &EdgePaintItem,
        presentation: &InteractionPresentation,
        style: EdgeStyle<C>,
        zoom: f32,
        default_width_px: f32,
    ) -> Self {
        let mut style = style;
        if item.trunk_group.is_some() {
            style.source_marker = None;
            style.source_backoff_px = 0.;
        }
        Self {
            kind: item.kind,
            proxied: item.proxied,
            role: resolve_edge_visual_state(item, presentation),
            style,
            emphasis_mode: crate::EdgeEmphasisMode::Default,
            default_width_px,
            zoom,
            dimmed_edge_opacity: 0.2,
            reduce_motion: false,
            elapsed_secs: 0.0,
            source_marker: item.source_marker,
            target_marker: item.target_marker,
            source_marker_backoff_px: item.source_marker_backoff_px,
            target_marker_backoff_px: item.target_marker_backoff_px,
            hide_markers: item.hide_markers,
            simplified_lod: item.simplified_lod,
            lod_opacity: item.lod_opacity,
            hover_progress: Some(item.hover_progress),
            emphasis_dim: Some(item.emphasis_dim),
            default_dash: None,
            default_color_override: None,
        }
    }

    /// Builds an input from a planned summary bracket item.
    #[must_use]
    pub fn from_summary_bracket(
        item: &SummaryBracketPaintItem,
        style: EdgeStyle<C>,
        zoom: f32,
        default_width_px: f32,
    ) -> Self {
        Self {
            kind: EdgeKind::Structural,
            role: resolve_summary_bracket_visual_state(item),
            hover_progress: Some(item.hover_progress),
            emphasis_dim: Some(item.emphasis_dim),
            ..Self::new(EdgeKind::Structural, style, zoom, default_width_px)
        }
    }

    /// Builds an input from an exiting ghost edge item. Exiting ghosts never animate dashes.
    #[must_use]
    pub fn from_exiting_edge(item: &ExitingEdgeItem, zoom: f32, default_width_px: f32) -> Self {
        Self::from_styled_exiting_edge(item, EdgeStyle::new(), zoom, default_width_px)
    }
    /// Preserve the host style while fading a retained ghost, even after deletion.
    pub fn from_styled_exiting_edge(
        item: &ExitingEdgeItem,
        mut style: EdgeStyle<C>,
        zoom: f32,
        default_width_px: f32,
    ) -> Self {
        style.opacity = Some(item.opacity * style.opacity.map_or(1., |v| finite_01(v, 1.)));
        Self {
            reduce_motion: true,
            lod_opacity: item.lod_opacity,
            proxied: item.proxied,
            hide_markers: item.hide_markers,
            simplified_lod: item.simplified_lod,
            source_marker: item.source_marker,
            target_marker: item.target_marker,
            source_marker_backoff_px: item.source_marker_backoff_px,
            target_marker_backoff_px: item.target_marker_backoff_px,
            ..Self::new(item.kind, style, zoom, default_width_px)
        }
    }

    /// Builds an input from an active connection preview, applying valid/invalid target color
    /// overrides, clearing `target_color` and custom marker colors on target feedback, disabling
    /// animation when invalid, and supplying the canonical `(6.0, 4.0)` preview default dash.
    #[must_use]
    pub fn from_connection_preview(
        preview: &ConnectionPreview,
        mut style: EdgeStyle<C>,
        palette: &EdgeInkPalette<C>,
        zoom: f32,
        default_width_px: f32,
    ) -> Self
    where
        C: Copy,
    {
        if let Some((_, decision)) = preview.target.as_ref() {
            let valid = decision.is_allowed();
            style.color = Some(if valid {
                palette.valid
            } else {
                palette.invalid
            });
            style.target_color = None;
            style.marker_color = None;
            style.source_marker_color = None;
            style.target_marker_color = None;
            if !valid {
                style.animated = Some(false);
            }
        }
        Self {
            default_dash: Some((6.0, 4.0)),
            default_color_override: Some(palette.selected),
            ..Self::new(preview.kind, style, zoom, default_width_px)
        }
    }

    #[must_use]
    pub const fn with_dimmed_edge_opacity(mut self, opacity: f32) -> Self {
        self.dimmed_edge_opacity = opacity;
        self
    }

    #[must_use]
    pub const fn with_motion(mut self, reduce_motion: bool, elapsed_secs: f64) -> Self {
        self.reduce_motion = reduce_motion;
        self.elapsed_secs = elapsed_secs;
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
    pub const fn with_default_dash(mut self, dash: Option<(f32, f32)>) -> Self {
        self.default_dash = dash;
        self
    }

    #[must_use]
    pub fn with_default_color_override(mut self, color: Option<C>) -> Self {
        self.default_color_override = color;
        self
    }

    #[must_use]
    pub const fn with_markers(
        mut self,
        source_marker: EdgeMarkerKind,
        target_marker: EdgeMarkerKind,
        target_marker_backoff_px: f32,
    ) -> Self {
        self.source_marker = source_marker;
        self.target_marker = target_marker;
        self.target_marker_backoff_px = target_marker_backoff_px;
        self
    }

    #[must_use]
    pub const fn with_lod(
        mut self,
        simplified_lod: bool,
        hide_markers: bool,
        lod_opacity: f32,
    ) -> Self {
        self.simplified_lod = simplified_lod;
        self.hide_markers = hide_markers;
        self.lod_opacity = lod_opacity;
        self
    }

    #[must_use]
    pub const fn with_optical(
        mut self,
        hover_progress: Option<f32>,
        emphasis_dim: Option<f32>,
    ) -> Self {
        self.hover_progress = hover_progress;
        self.emphasis_dim = emphasis_dim;
        self
    }
}

/// Finalized renderer-neutral stroke ink, markers, halo, dash, and motion state.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct ResolvedEdgeInk<C = [u8; 4]> {
    pub start_color: C,
    pub end_color: C,
    /// True when the two raw colors differ after feedback overrides.
    pub has_gradient: bool,
    /// Opacity-scaled background mask color for open markers.
    pub marker_fill: C,
    pub source_marker: EdgeMarkerKind,
    pub target_marker: EdgeMarkerKind,
    pub source_marker_color: C,
    pub target_marker_color: C,
    pub width_px: f32,
    pub end_width_px: f32,
    /// Resting stroke width before interaction emphasis, suitable for shared fork trunks.
    pub resting_width_px: f32,
    pub resting_end_width_px: f32,
    pub role_multiplier: f32,
    pub shared_leg: bool,
    /// A solid, halo-free stem has the same resolved color at this junction.
    pub matching_junction: bool,
    pub(crate) zoom: f32,
    /// `true` iff an explicit positive finite `end_width` was requested.
    pub tapered: bool,
    pub cap: StrokeCap,
    pub dash: Option<(f32, f32)>,
    pub phase_px: f64,
    /// Sanitized halo with opacity already folded into `color` (`opacity == 1.0`), or `None` when
    /// suppressed, zero-width, or invisible.
    pub halo: Option<EdgeHalo<C>>,
    /// Non-negative finite knockout clearance in logical pixels, if requested.
    pub label_knockout: Option<f32>,
    pub marker_scale: f32,
    pub source_backoff_px: f32,
    pub target_backoff_px: f32,
    /// Non-negative scene marker backoff (`0.0` when `target_marker == EdgeMarkerKind::None`).
    pub target_marker_backoff_px: f32,
    pub simplified_lod: bool,
    /// `true` when at least one stroke stop or halo carries visible ink.
    pub visible_ink: bool,
    /// `true` when animated dashes are actively moving and carry visible ink.
    pub moving: bool,
}

impl<C> ResolvedEdgeInk<C> {
    /// Arc-length profile. The interactive factor has zero slope at both ends of its ramp.
    pub fn width_at(&self, q: f32) -> f32 {
        if q == 0. {
            return self.width_px;
        }
        if !self.shared_leg {
            return self.width_px + (self.end_width_px - self.width_px) * q;
        }
        let t = (q / 0.15).clamp(0., 1.);
        let base = self.width_px + (self.resting_end_width_px - self.width_px) * q;
        (base * (1. + (self.role_multiplier - 1.) * t * t * (3. - 2. * t)))
            .clamp(1., crate::MAX_STROKE_WIDTH_PX)
    }
    /// Insert ramp samples even on a straight, two-vertex leg.
    pub fn ramp_samples<'a>(
        &self,
        run: &'a [crate::StrokeSample],
        interval: &crate::EdgeStrokeInterval,
        out: &'a mut Vec<crate::StrokeSample>,
    ) -> &'a [crate::StrokeSample] {
        if !self.shared_leg || self.role_multiplier == 1. || run.len() < 2 {
            return run;
        }
        out.clear();
        out.push(run[0]);
        for pair in run.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            if interval.progress(a.distance_px) < 0.15 {
                for i in 1..=8 {
                    let d = interval.path.start
                        + (interval.path.end - interval.path.start) * 0.15 * f64::from(i) / 8.;
                    if d > a.distance_px && d < b.distance_px {
                        let t = ((d - a.distance_px) / (b.distance_px - a.distance_px)) as f32;
                        out.push(crate::StrokeSample {
                            point: crate::ViewPoint::new(
                                a.point.x + (b.point.x - a.point.x) * t,
                                a.point.y + (b.point.y - a.point.y) * t,
                            ),
                            distance_px: d,
                        });
                    }
                }
            }
            out.push(b);
        }
        out
    }
    /// Returns the sanitized total extra halo diameter in logical pixels (`0.0` if no halo).
    #[must_use]
    pub fn halo_extra_width_px(&self) -> f32 {
        self.halo.as_ref().map_or(0.0, |h| h.width_px)
    }

    /// Returns the wider of `width_px` and `end_width_px`.
    #[must_use]
    pub fn max_width_px(&self) -> f32 {
        let max = self.width_px.max(self.end_width_px);
        if self.shared_leg {
            max.max(self.width_px * self.role_multiplier)
                .min(crate::MAX_STROKE_WIDTH_PX)
        } else {
            max
        }
    }

    /// Conservative per-side obstacle clearance for the painted stroke and halo.
    #[must_use]
    pub fn corridor_half_width_px(&self) -> f32 {
        self.max_width_px() * 0.5 + crate::halo_per_side_spread_px(self.halo_extra_width_px())
    }

    /// Returns the combined non-negative target backoff (host backoff + scene marker backoff).
    #[must_use]
    pub fn effective_target_marker_backoff_px(&self) -> f32 {
        self.target_backoff_px.max(0.0) + self.target_marker_backoff_px
    }

    /// Builds [`EdgeStrokePrepareOptions`] matching this resolved ink.
    #[must_use]
    pub fn stroke_prepare_options(&self) -> EdgeStrokePrepareOptions {
        EdgeStrokePrepareOptions {
            simplified_lod: self.simplified_lod,
            width_px: self.width_px,
            end_width_px: self.end_width_px,
            cap: self.cap,
            halo_extra_width_px: self.halo_extra_width_px(),
            label_knockout_px: self.label_knockout,
            marker_scale: self.marker_scale,
            source_marker: self.source_marker,
            target_marker: self.target_marker,
            source_backoff_px: self.source_backoff_px,
            target_backoff_px: self.target_backoff_px,
            target_marker_backoff_px: self.target_marker_backoff_px,
        }
    }
}

/// Resolves complete renderer-neutral edge ink from `input` and `palette`.
///
/// Returns `None` when `input.zoom` is non-finite or non-positive.
#[must_use]
pub fn resolve_edge_ink<C: Copy + PartialEq>(
    input: EdgeInkInput<C>,
    palette: &EdgeInkPalette<C>,
    mut scale_alpha: impl FnMut(C, f32) -> C,
    mut is_visible: impl FnMut(C) -> bool,
) -> Option<ResolvedEdgeInk<C>> {
    let default_width = positive_finite(Some(input.default_width_px)).unwrap_or(2.0);
    let base_width = positive_finite(input.style.width).unwrap_or(default_width);
    let explicit_end_width = positive_finite(input.style.end_width);

    let mut options = EdgeVisualOptions::new(input.kind, input.zoom, base_width)
        .with_role(input.role)
        .with_proxied(input.proxied)
        .with_reduce_motion(input.reduce_motion);
    options.emphasis_mode = input.emphasis_mode;
    options.hover_progress = input.hover_progress;
    options.emphasis_dim = input.emphasis_dim;
    options.end_width_px = explicit_end_width;
    options.dash = if input.simplified_lod {
        Some(None)
    } else {
        input.style.dash.or_else(|| input.default_dash.map(Some))
    };
    options.animated = input.style.animated.unwrap_or(false) && !input.simplified_lod;
    if let Some(speed) = input.style.speed {
        options.speed_px_per_sec = speed;
    }
    options.elapsed_secs = input.elapsed_secs;
    let spec = resolve_edge_visual_spec(options)?;

    let feedback = match input.role {
        EdgeVisualRole::KnifeCut => Some(palette.cut),
        EdgeVisualRole::SpliceTarget => Some(palette.splice),
        EdgeVisualRole::AttachTarget { .. } => Some(palette.attach),
        _ => None,
    };
    let raw_start = feedback
        .or(input.style.color)
        .or(input.default_color_override)
        .unwrap_or_else(|| match input.role {
            EdgeVisualRole::Selected => palette.selected,
            EdgeVisualRole::Hovered => palette.hover,
            _ => palette.base_color(input.kind, input.proxied),
        });
    let raw_target = input
        .style
        .target_color
        .filter(|c| feedback.is_none() && *c != raw_start);
    let has_gradient = raw_target.is_some();
    let raw_end = raw_target.unwrap_or(raw_start);

    let style_alpha = input.style.opacity.map_or(1.0, |v| finite_01(v, 1.0));
    let lod_alpha = finite_01(input.lod_opacity, 1.0);
    let dim = input
        .emphasis_dim
        .filter(|d| d.is_finite())
        .map(|d| d.clamp(0.0, 1.0))
        .unwrap_or_else(|| f32::from(input.role == EdgeVisualRole::Dimmed));
    let dimmed_opacity = finite_01(input.dimmed_edge_opacity, 0.2);
    let dim_mul = (1.0 - dim) + dim * dimmed_opacity;
    let effective_alpha = style_alpha * lod_alpha * dim_mul;

    let start_color = scale_alpha(raw_start, effective_alpha);
    let end_color = scale_alpha(raw_end, effective_alpha);
    let marker_fill = scale_alpha(palette.background, effective_alpha);
    let (raw_src_marker_color, raw_dst_marker_color) = if feedback.is_some() {
        (raw_start, raw_end)
    } else {
        (
            input
                .style
                .source_marker_color
                .or(input.style.marker_color)
                .unwrap_or(raw_start),
            input
                .style
                .target_marker_color
                .or(input.style.marker_color)
                .unwrap_or(raw_end),
        )
    };
    let source_marker_color = scale_alpha(raw_src_marker_color, effective_alpha);
    let target_marker_color = scale_alpha(raw_dst_marker_color, effective_alpha);

    let halo = match input.style.halo {
        Some(None) => None,
        Some(Some(h)) => {
            let width_px = halo_total_extra_width_px(h.width_px);
            if width_px <= 0.0 {
                None
            } else {
                let color = scale_alpha(h.color, finite_01(h.opacity, 1.0) * effective_alpha);
                is_visible(color).then(|| EdgeHalo::new(color).with_width(width_px))
            }
        }
        None => {
            let width_px = if spec.halo_alpha > 0.0 {
                halo_total_extra_width_px(spec.halo_width_px)
            } else {
                0.0
            };
            if width_px <= 0.0 {
                None
            } else {
                let color =
                    scale_alpha(raw_start, finite_01(spec.halo_alpha, 0.0) * effective_alpha);
                is_visible(color).then(|| EdgeHalo::new(color).with_width(width_px))
            }
        }
    };

    let (source_marker, target_marker) = if input.hide_markers {
        (EdgeMarkerKind::None, EdgeMarkerKind::None)
    } else {
        (
            input.style.source_marker.unwrap_or(input.source_marker),
            input.style.target_marker.unwrap_or(input.target_marker),
        )
    };
    let target_marker_backoff_px = if target_marker == EdgeMarkerKind::None {
        0.0
    } else if input.target_marker_backoff_px.is_finite() {
        input.target_marker_backoff_px.max(0.0)
    } else {
        0.0
    };
    let label_knockout = input.style.label_knockout.padding();

    let visible_ink = is_visible(start_color)
        || (has_gradient && is_visible(end_color))
        || halo.is_some_and(|h| is_visible(h.color));
    let moving = spec.moving && visible_ink;
    let phase_px = if moving { spec.phase_px } else { 0.0 };

    Some(ResolvedEdgeInk {
        start_color,
        end_color,
        has_gradient,
        marker_fill,
        source_marker,
        target_marker,
        source_marker_color,
        target_marker_color,
        width_px: spec.width_px,
        end_width_px: spec.end_width_px,
        resting_width_px: spec.resting_width_px,
        resting_end_width_px: spec.resting_end_width_px,
        role_multiplier: spec.role_multiplier,
        shared_leg: false,
        matching_junction: false,
        zoom: input.zoom,
        tapered: explicit_end_width.is_some(),
        cap: input.style.cap.unwrap_or_default(),
        dash: spec.dash,
        phase_px,
        halo,
        label_knockout,
        marker_scale: input.style.marker_scale.unwrap_or(1.0),
        source_backoff_px: if source_marker != EdgeMarkerKind::None
            && input.source_marker_backoff_px > 0.
            && input.source_marker_backoff_px.is_finite()
        {
            input.style.source_backoff_px.max(0.) + input.source_marker_backoff_px
        } else {
            input.style.source_backoff_px
        },
        target_backoff_px: input.style.target_backoff_px,
        target_marker_backoff_px,
        simplified_lod: input.simplified_lod,
        visible_ink,
        moving,
    })
}

/// Per-frame settings shared by every ink layer in a pane.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct EdgeInkPlanOptions {
    pub default_width_px: f32,
    pub emphasis_mode: crate::EdgeEmphasisMode,
    pub dimmed_edge_opacity: f32,
    pub reduce_motion: bool,
    pub elapsed_secs: f64,
}

impl Default for EdgeInkPlanOptions {
    fn default() -> Self {
        Self {
            default_width_px: 2.,
            emphasis_mode: crate::EdgeEmphasisMode::Default,
            dimmed_edge_opacity: 0.2,
            reduce_motion: false,
            elapsed_secs: 0.,
        }
    }
}

impl EdgeInkPlanOptions {
    #[must_use]
    pub const fn with_default_width_px(mut self, width: f32) -> Self {
        self.default_width_px = width;
        self
    }
    #[must_use]
    pub const fn with_emphasis_mode(mut self, mode: crate::EdgeEmphasisMode) -> Self {
        self.emphasis_mode = mode;
        self
    }
    #[must_use]
    pub const fn with_dimmed_edge_opacity(mut self, opacity: f32) -> Self {
        self.dimmed_edge_opacity = opacity;
        self
    }
    #[must_use]
    pub const fn with_motion(mut self, reduce_motion: bool, elapsed_secs: f64) -> Self {
        self.reduce_motion = reduce_motion;
        self.elapsed_secs = elapsed_secs;
        self
    }
}

/// Reuse one plan per pane. Indices match the corresponding frame slices,
/// including slots whose ink could not be resolved.
#[derive(Debug)]
pub struct EdgeInkPlan<C> {
    groups: crate::TrunkStyleAccumulator<C>,
    styles: Vec<EdgeStyle<C>>,
    exiting_trunks: Vec<Option<ResolvedEdgeInk<C>>>,
    exiting_edges: Vec<Option<ResolvedEdgeInk<C>>>,
    shared_trunks: Vec<Option<ResolvedEdgeInk<C>>>,
    resting_edges: Vec<Option<ResolvedEdgeInk<C>>>,
    elevated_edges: Vec<Option<ResolvedEdgeInk<C>>>,
    summary_brackets: Vec<Option<ResolvedEdgeInk<C>>>,
    connection_preview: Option<ResolvedEdgeInk<C>>,
    corridor_half_width_px: f32,
}

impl<C> Default for EdgeInkPlan<C> {
    fn default() -> Self {
        Self {
            groups: Default::default(),
            styles: Vec::new(),
            exiting_trunks: Vec::new(),
            exiting_edges: Vec::new(),
            shared_trunks: Vec::new(),
            resting_edges: Vec::new(),
            elevated_edges: Vec::new(),
            summary_brackets: Vec::new(),
            connection_preview: None,
            corridor_half_width_px: 0.,
        }
    }
}

impl<C> EdgeInkPlan<C> {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn exiting_trunk(&self, i: usize) -> Option<&ResolvedEdgeInk<C>> {
        self.exiting_trunks.get(i)?.as_ref()
    }
    pub fn exiting_edge(&self, i: usize) -> Option<&ResolvedEdgeInk<C>> {
        self.exiting_edges.get(i)?.as_ref()
    }
    pub fn shared_trunk(&self, i: usize) -> Option<&ResolvedEdgeInk<C>> {
        self.shared_trunks.get(i)?.as_ref()
    }
    pub fn resting_edge(&self, i: usize) -> Option<&ResolvedEdgeInk<C>> {
        self.resting_edges.get(i)?.as_ref()
    }
    pub fn elevated_edge(&self, i: usize) -> Option<&ResolvedEdgeInk<C>> {
        self.elevated_edges.get(i)?.as_ref()
    }
    pub fn summary_bracket(&self, i: usize) -> Option<&ResolvedEdgeInk<C>> {
        self.summary_brackets.get(i)?.as_ref()
    }
    pub fn connection_preview(&self) -> Option<&ResolvedEdgeInk<C>> {
        self.connection_preview.as_ref()
    }
    pub fn corridor_half_width_px(&self) -> f32 {
        self.corridor_half_width_px
    }
    pub fn accumulator(&self) -> &crate::TrunkStyleAccumulator<C> {
        &self.groups
    }
}

impl<C: Copy + PartialEq> EdgeInkPlan<C> {
    /// Resolve each host target once. Only live legs need their overrides cached
    /// between the consensus pass and the final junction pass.
    pub fn resolve_frame_into(
        &mut self,
        frame: &crate::FramePlan,
        palette: &EdgeInkPalette<C>,
        options: EdgeInkPlanOptions,
        mut scale_alpha: impl FnMut(C, f32) -> C,
        mut is_visible: impl FnMut(C) -> bool,
        mut resolve_style: impl FnMut(EdgeStyleTarget<'_>) -> EdgeStyle<C>,
    ) {
        let zoom = frame.viewport.zoom;
        let width = positive_finite(Some(options.default_width_px)).unwrap_or(2.);
        let plan = &frame.edge_plan;
        let presentation = &frame.presentation;
        let mut resolve = |input: EdgeInkInput<C>| {
            let reduced = input.reduce_motion || options.reduce_motion;
            resolve_edge_ink(
                input
                    .with_emphasis_mode(options.emphasis_mode)
                    .with_dimmed_edge_opacity(options.dimmed_edge_opacity)
                    .with_motion(reduced, options.elapsed_secs),
                palette,
                &mut scale_alpha,
                &mut is_visible,
            )
        };
        self.groups.retain_frame_exits(frame);
        self.exiting_trunks.clear();
        for item in &frame.exiting_trunks {
            let style = resolve_style(EdgeStyleTarget::ExitingTrunk { item });
            let mut ink = resolve(self.groups.exiting_trunk_input(item, style, zoom, width));
            if let Some(ink) = &mut ink {
                self.groups.finish_stem(&item.trunk, ink);
            }
            self.exiting_trunks.push(ink);
        }
        self.exiting_edges.clear();
        for item in &frame.exiting_edges {
            let style = resolve_style(EdgeStyleTarget::ExitingEdge { item });
            let mut ink = resolve(self.groups.exiting_edge_input(item, style, zoom, width));
            if let Some(ink) = &mut ink {
                self.groups.join_exiting_leg(item, ink);
            }
            self.exiting_edges.push(ink);
        }

        self.groups.clear();
        self.styles.clear();
        for item in plan.resting_edges.iter().chain(&plan.elevated_edges) {
            let style = resolve_style(EdgeStyleTarget::from_edge_item(item, presentation));
            self.styles.push(style);
            self.groups.record_edge_item(
                item,
                style,
                palette.base_color(item.kind, item.proxied),
                width,
            );
        }
        let mut corridor = 0_f32;
        self.shared_trunks.clear();
        for item in &plan.shared_trunks {
            let style = resolve_style(EdgeStyleTarget::from_trunk(item));
            let mut ink = resolve(self.groups.resolve(item, style, zoom, width));
            if let Some(ink) = &mut ink {
                self.groups.finish_stem(item, ink);
                corridor = corridor.max(ink.corridor_half_width_px());
            }
            self.shared_trunks.push(ink);
        }
        let (resting, elevated) = self.styles.split_at(plan.resting_edges.len());
        for (items, styles, out) in [
            (&plan.resting_edges, resting, &mut self.resting_edges),
            (&plan.elevated_edges, elevated, &mut self.elevated_edges),
        ] {
            out.clear();
            for (item, &style) in items.iter().zip(styles) {
                let mut ink = resolve(EdgeInkInput::from_edge_item(
                    item,
                    presentation,
                    style,
                    zoom,
                    width,
                ));
                if let Some(ink) = &mut ink {
                    self.groups.join_leg(item, ink);
                    corridor = corridor.max(ink.corridor_half_width_px());
                }
                out.push(ink);
            }
        }
        self.corridor_half_width_px = corridor;
        self.summary_brackets.clear();
        for item in &plan.summary_brackets {
            let style = resolve_style(EdgeStyleTarget::from_summary_bracket(item));
            self.summary_brackets
                .push(resolve(EdgeInkInput::from_summary_bracket(
                    item, style, zoom, width,
                )));
        }
        self.connection_preview = presentation
            .connection_preview
            .as_ref()
            .filter(|p| p.path.is_some())
            .and_then(|p| {
                let style = resolve_style(EdgeStyleTarget::from_connection_preview(p));
                resolve(EdgeInkInput::from_connection_preview(
                    p, style, palette, zoom, width,
                ))
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        CanvasPoint, ConnectionDecision, ConnectionEndpoint, ConnectionRejection,
        DEFAULT_ANIMATED_DASH_PATTERN, NodeId,
    };

    #[derive(Debug, Clone, Copy, PartialEq)]
    struct Rgba(f32, f32, f32, f32);

    fn scale(c: Rgba, alpha: f32) -> Rgba {
        Rgba(c.0, c.1, c.2, c.3 * alpha)
    }

    fn visible(c: Rgba) -> bool {
        c.3 > 0.0
    }

    fn palette() -> EdgeInkPalette<Rgba> {
        EdgeInkPalette::new(Rgba(0.05, 0.05, 0.05, 1.0), Rgba(0.5, 0.5, 0.5, 1.0))
            .with_structural(Rgba(0.1, 0.2, 0.3, 1.0))
            .with_flow(Rgba(0.2, 0.3, 0.4, 1.0))
            .with_reference(Rgba(0.3, 0.4, 0.5, 1.0))
            .with_proxied(Rgba(0.4, 0.5, 0.6, 1.0))
            .with_selected(Rgba(0.1, 0.6, 0.9, 1.0))
            .with_hover(Rgba(0.2, 0.7, 0.9, 1.0))
            .with_cut(Rgba(0.9, 0.1, 0.1, 1.0))
            .with_splice(Rgba(0.1, 0.8, 0.2, 1.0))
            .with_attach(Rgba(0.8, 0.5, 0.1, 1.0))
            .with_valid(Rgba(0.1, 0.9, 0.3, 1.0))
            .with_invalid(Rgba(0.9, 0.2, 0.2, 1.0))
    }

    #[test]
    fn roles_zooms_motion_and_feedback_suppress_custom_markers_and_gradients() {
        let pal = palette();
        let custom_src = Rgba(0.7, 0.1, 0.7, 1.0);
        let custom_dst = Rgba(0.1, 0.7, 0.7, 1.0);
        let custom_m = Rgba(0.9, 0.9, 0.1, 1.0);

        for (role, expected_color) in [
            (EdgeVisualRole::KnifeCut, pal.cut),
            (EdgeVisualRole::SpliceTarget, pal.splice),
            (
                EdgeVisualRole::AttachTarget {
                    label_slot: Some(0),
                },
                pal.attach,
            ),
        ] {
            let style = EdgeStyle::new()
                .with_gradient(custom_src, custom_dst)
                .with_marker_color(custom_m)
                .with_source_marker_color(custom_m)
                .with_target_marker_color(custom_m);
            let input = EdgeInkInput::new(EdgeKind::Flow, style, 1.0, 2.0).with_role(role);
            let ink = resolve_edge_ink(input, &pal, scale, visible).unwrap();
            assert_eq!(ink.start_color, expected_color);
            assert_eq!(ink.end_color, expected_color);
            assert!(!ink.has_gradient);
            assert_eq!(ink.source_marker_color, expected_color);
            assert_eq!(ink.target_marker_color, expected_color);
            assert!(ink.halo.is_some());
            assert_eq!(ink.halo.unwrap().opacity, 1.0);
        }

        // Non-feedback Selected preserves custom gradient and marker colors.
        let style = EdgeStyle::new()
            .with_gradient(custom_src, custom_dst)
            .with_source_marker_color(custom_m)
            .with_taper(4.0, 1.5)
            .with_animated(true)
            .with_speed(20.0);
        let ink = resolve_edge_ink(
            EdgeInkInput::new(EdgeKind::Flow, style, 1.0, 2.0)
                .with_role(EdgeVisualRole::Selected)
                .with_motion(false, 0.5),
            &pal,
            scale,
            visible,
        )
        .unwrap();
        assert_eq!(ink.start_color, custom_src);
        assert_eq!(ink.end_color, custom_dst);
        assert!(ink.has_gradient);
        assert!(ink.tapered);
        assert_eq!(ink.source_marker_color, custom_m);
        assert_eq!(ink.target_marker_color, custom_dst);
        assert_eq!(ink.dash, Some(DEFAULT_ANIMATED_DASH_PATTERN));
        assert!(ink.moving);
        assert_eq!(ink.phase_px, 10.0);

        // reduce_motion suppresses motion and implicit dashes.
        let reduced = resolve_edge_ink(
            EdgeInkInput::new(EdgeKind::Flow, style, 1.0, 2.0)
                .with_role(EdgeVisualRole::Selected)
                .with_motion(true, 0.5),
            &pal,
            scale,
            visible,
        )
        .unwrap();
        assert!(!reduced.moving);
        assert_eq!(reduced.dash, None);
        assert_eq!(reduced.phase_px, 0.0);
    }

    #[test]
    fn simplified_lod_and_hide_markers_and_halo_variants() {
        let pal = palette();
        let style = EdgeStyle::new()
            .with_dash(6.0, 3.0)
            .with_animated(true)
            .with_markers(EdgeMarkerKind::Bar, EdgeMarkerKind::Arrow);
        let lod = resolve_edge_ink(
            EdgeInkInput::new(EdgeKind::Flow, style, 0.2, 2.0)
                .with_lod(true, true, 0.45)
                .with_markers(EdgeMarkerKind::Circle, EdgeMarkerKind::Arrow, 3.0)
                .with_motion(false, 1.0),
            &pal,
            scale,
            visible,
        )
        .unwrap();
        assert!(lod.simplified_lod);
        assert_eq!(lod.dash, None);
        assert!(!lod.moving);
        assert_eq!(lod.source_marker, EdgeMarkerKind::None);
        assert_eq!(lod.target_marker, EdgeMarkerKind::None);
        assert_eq!(lod.target_marker_backoff_px, 0.0);
        assert!((lod.start_color.3 - 0.45).abs() < 1e-6);

        // Explicit halo suppression vs custom halo vs inherited role halo.
        let suppressed = resolve_edge_ink(
            EdgeInkInput::new(EdgeKind::Flow, EdgeStyle::new().without_halo(), 1.0, 2.0)
                .with_role(EdgeVisualRole::Selected),
            &pal,
            scale,
            visible,
        )
        .unwrap();
        assert!(suppressed.halo.is_none());
        assert_eq!(suppressed.halo_extra_width_px(), 0.0);

        let custom_halo = EdgeHalo::new(Rgba(1.0, 0.5, 0.0, 0.8))
            .with_width(8.0)
            .with_opacity(0.5);
        let with_custom = resolve_edge_ink(
            EdgeInkInput::new(
                EdgeKind::Flow,
                EdgeStyle::new().with_halo(custom_halo).with_opacity(0.5),
                1.0,
                2.0,
            ),
            &pal,
            scale,
            visible,
        )
        .unwrap();
        let halo = with_custom.halo.unwrap();
        assert_eq!(halo.width_px, 8.0);
        assert_eq!(halo.opacity, 1.0);
        assert!((halo.color.3 - 0.2).abs() < 1e-6);

        // Zero-width custom halo collapses to None.
        let zero_halo = resolve_edge_ink(
            EdgeInkInput::new(
                EdgeKind::Flow,
                EdgeStyle::new().with_halo(EdgeHalo::new(Rgba(1.0, 1.0, 1.0, 1.0)).with_width(0.0)),
                1.0,
                2.0,
            ),
            &pal,
            scale,
            visible,
        )
        .unwrap();
        assert!(zero_halo.halo.is_none());
    }

    #[test]
    fn connection_preview_handles_valid_invalid_and_unattached() {
        let pal = palette();
        let from_id = NodeId::new();
        let to_id = NodeId::new();
        let from = ConnectionEndpoint::floating(from_id);
        let to = ConnectionEndpoint::floating(to_id);
        let base_preview = |target| ConnectionPreview {
            from,
            from_position: None,
            kind: EdgeKind::Flow,
            cursor_canvas: CanvasPoint::new(100.0, 50.0),
            target,
            path: None,
            reconnecting_edge: None,
        };
        for preview in [
            base_preview(None),
            base_preview(Some((
                to,
                ConnectionDecision::Allowed {
                    source: from,
                    target: to,
                    replaced_edges: Vec::new(),
                },
            ))),
            base_preview(Some((
                to,
                ConnectionDecision::Rejected(ConnectionRejection::SelfLoop(from_id)),
            ))),
        ] {
            let target = crate::EdgeStyleTarget::from_connection_preview(&preview);
            let input =
                EdgeInkInput::from_connection_preview(&preview, EdgeStyle::new(), &pal, 1., 2.);
            assert_eq!(target.role(), input.role);
        }
        let custom_src_marker = Rgba(0.9, 0.8, 0.1, 1.0);
        let custom_dst_marker = Rgba(0.1, 0.8, 0.9, 1.0);
        let style = EdgeStyle::new()
            .with_gradient(Rgba(0.2, 0.2, 0.2, 1.0), Rgba(0.8, 0.8, 0.8, 1.0))
            .with_marker_color(Rgba(0.6, 0.3, 0.9, 1.0))
            .with_source_marker_color(custom_src_marker)
            .with_target_marker_color(custom_dst_marker)
            .with_animated(true);

        // Unattached keeps custom gradient, custom marker colors, and defaults to (6, 4) dash.
        let free = resolve_edge_ink(
            EdgeInkInput::from_connection_preview(&base_preview(None), style, &pal, 1.0, 2.0)
                .with_motion(false, 1.0),
            &pal,
            scale,
            visible,
        )
        .unwrap();
        assert!(free.has_gradient);
        assert_eq!(free.source_marker_color, custom_src_marker);
        assert_eq!(free.target_marker_color, custom_dst_marker);
        assert_eq!(free.dash, Some((6.0, 4.0)));
        assert!(free.moving);

        // Valid target overrides color to palette.valid and clears target_color + marker colors.
        let valid = resolve_edge_ink(
            EdgeInkInput::from_connection_preview(
                &base_preview(Some((
                    to,
                    ConnectionDecision::Allowed {
                        source: from,
                        target: to,
                        replaced_edges: Vec::new(),
                    },
                ))),
                style,
                &pal,
                1.0,
                2.0,
            )
            .with_motion(false, 1.0),
            &pal,
            scale,
            visible,
        )
        .unwrap();
        assert_eq!(valid.start_color, pal.valid);
        assert_eq!(valid.end_color, pal.valid);
        assert_eq!(valid.source_marker_color, pal.valid);
        assert_eq!(valid.target_marker_color, pal.valid);
        assert!(!valid.has_gradient);
        assert!(valid.moving);

        // Invalid target overrides color to palette.invalid, clears gradient + marker colors, and stops animation.
        let invalid = resolve_edge_ink(
            EdgeInkInput::from_connection_preview(
                &base_preview(Some((
                    to,
                    ConnectionDecision::Rejected(ConnectionRejection::SelfLoop(from_id)),
                ))),
                style,
                &pal,
                1.0,
                2.0,
            )
            .with_motion(false, 1.0),
            &pal,
            scale,
            visible,
        )
        .unwrap();
        assert_eq!(invalid.start_color, pal.invalid);
        assert_eq!(invalid.source_marker_color, pal.invalid);
        assert_eq!(invalid.target_marker_color, pal.invalid);
        assert!(!invalid.has_gradient);
        assert!(!invalid.moving);
        assert_eq!(invalid.phase_px, 0.0);
    }

    #[test]
    fn invisible_ink_gates_motion_and_sanitizes_non_finite_inputs() {
        let pal = palette();
        // Zero opacity makes ink invisible and disables moving even when animated.
        let invisible = resolve_edge_ink(
            EdgeInkInput::new(
                EdgeKind::Flow,
                EdgeStyle::new().with_opacity(0.0).with_animated(true),
                1.0,
                2.0,
            )
            .with_role(EdgeVisualRole::Selected)
            .with_motion(false, 1.0),
            &pal,
            scale,
            visible,
        )
        .unwrap();
        assert!(!invisible.visible_ink);
        assert!(!invisible.moving);
        assert_eq!(invisible.phase_px, 0.0);
        assert!(invisible.halo.is_none());

        // Non-finite opacity, width, lod_opacity, dimmed_edge_opacity, emphasis_dim fall back cleanly.
        let style = EdgeStyle::new()
            .with_width(f32::NAN)
            .with_opacity(f32::INFINITY)
            .with_label_knockout(-2.0);
        let sanitized = resolve_edge_ink(
            EdgeInkInput::new(EdgeKind::Flow, style, 1.0, f32::NEG_INFINITY)
                .with_dimmed_edge_opacity(f32::NAN)
                .with_lod(false, false, f32::NAN)
                .with_optical(Some(f32::NAN), Some(f32::NAN)),
            &pal,
            scale,
            visible,
        )
        .unwrap();
        assert_eq!(sanitized.width_px, 2.0);
        assert_eq!(sanitized.start_color.3, 1.0);
        assert_eq!(sanitized.label_knockout, None);

        // Non-finite Some(emphasis_dim) falls back to role == Dimmed, matching resolve_edge_visual_spec.
        let dimmed_nan = resolve_edge_ink(
            EdgeInkInput::new(EdgeKind::Flow, EdgeStyle::new(), 1.0, 2.0)
                .with_role(EdgeVisualRole::Dimmed)
                .with_dimmed_edge_opacity(0.25)
                .with_optical(Some(f32::NAN), Some(f32::NAN)),
            &pal,
            scale,
            visible,
        )
        .unwrap();
        assert!((dimmed_nan.start_color.3 - 0.25).abs() < 1e-6);
        assert!((dimmed_nan.width_px - 2.0 * 0.9).abs() < 1e-5);

        // Invalid zoom returns None.
        assert!(
            resolve_edge_ink(
                EdgeInkInput::new(EdgeKind::Flow, EdgeStyle::new(), 0.0, 2.0),
                &pal,
                scale,
                visible,
            )
            .is_none()
        );
        assert!(
            resolve_edge_ink(
                EdgeInkInput::new(EdgeKind::Flow, EdgeStyle::new(), f32::NAN, 2.0),
                &pal,
                scale,
                visible,
            )
            .is_none()
        );
    }
}
