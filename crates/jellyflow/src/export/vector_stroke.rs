//! World-space path operations for SVG strokes at unit zoom.
use super::{ResolvedSvgEdgeStyle, WorldInk};
use crate::{
    CanvasPoint, CanvasRect, EdgeCrossingGap, PathCommand, StrokeCap, StrokeCapPolicy,
    StrokeWalkScratch, ViewPoint, ViewRect, ViewportTransform,
};
use std::fmt::Write;
use std::ops::Range;

#[derive(Default)]
pub(super) struct SvgStrokeScratch {
    pub walk: StrokeWalkScratch,
    pub bridge: Vec<PathCommand>,
    pub ribbon: RibbonBuffers,
}
#[derive(Default)]
pub(super) struct RibbonBuffers {
    sections: crate::RibbonScratch,
    bands: crate::GradientBandBuilder,
    outline: Vec<ViewPoint>,
    cuts: Vec<Range<f64>>,
    gaps: Vec<Range<f64>>,
    stops: Vec<f64>,
    data: String,
}

/// Replace only the crossed portion of each subpath, retaining every MoveTo.
pub(super) fn bridge_path(
    commands: &[PathCommand],
    gaps: &[EdgeCrossingGap],
    walk: &mut StrokeWalkScratch,
    out: &mut Vec<PathCommand>,
) {
    out.clear();
    let Some(total) =
        crate::flatten_edge_path_to_screen_into(commands, ViewportTransform::default(), 0.1, walk)
    else {
        return;
    };
    crate::resolve_path_crossing_gaps_into(&walk.subpath_starts, total, gaps, &mut walk.gaps);
    let mut base = 0.;
    let mut first = 0;
    for (last, end) in walk
        .subpath_starts
        .iter()
        .copied()
        .chain([(walk.screen_segments.len(), total)])
    {
        let path = &walk.screen_segments[first..last];
        if path.is_empty() {
            continue;
        }
        first = last;
        let at = |d: f64| {
            let mut x = base;
            for &seg in path {
                if x + seg.2 >= d {
                    let p = crate::stroke::sample(seg, x, (d - x).clamp(0., seg.2)).point;
                    return CanvasPoint::new(p.x, p.y);
                }
                x += seg.2;
            }
            let p = path.last().unwrap().1;
            CanvasPoint::new(p.x, p.y)
        };
        out.push(PathCommand::MoveTo(at(base)));
        let mut cursor = base;
        let append = |from, to, out: &mut Vec<PathCommand>| {
            if from >= to {
                return;
            }
            let mut x = base;
            for &(_, p, len) in path {
                x += len;
                if x >= to {
                    break;
                }
                if x > from {
                    out.push(PathCommand::LineTo(CanvasPoint::new(p.x, p.y)));
                }
            }
            out.push(PathCommand::LineTo(at(to)));
        };
        for gap in walk.gaps.iter().filter(|g| g.start >= base && g.end <= end) {
            append(cursor, gap.start, out);
            let (a, b) = (at(gap.start), at(gap.end));
            let (dx, dy) = (b.x - a.x, b.y - a.y);
            let sign = if dx < 0. || (dx == 0. && dy < 0.) {
                -1.
            } else {
                1.
            };
            let offset =
                |p: CanvasPoint| CanvasPoint::new(p.x + sign * dy * 0.66, p.y - sign * dx * 0.66);
            out.push(PathCommand::CubicTo {
                control1: offset(a),
                control2: offset(b),
                to: b,
            });
            cursor = gap.end;
        }
        append(cursor, end, out);
        base = end;
    }
}

fn merge(cuts: &mut Vec<Range<f64>>) {
    cuts.sort_unstable_by(|a, b| a.start.total_cmp(&b.start));
    cuts.dedup_by(|b, a| {
        if b.start > a.end {
            return false;
        }
        a.end = a.end.max(b.end);
        true
    });
}

/// SVG accepts an odd number of lengths by repeating the entire list. Only
/// user units and px can be evaluated without a CSS layout context.
#[derive(Clone, PartialEq)]
pub(super) enum DashPattern {
    Inherit,
    Solid,
    Array {
        css: String,
        lengths: Vec<f64>,
        period: f64,
    },
}
impl DashPattern {
    pub fn parse(array: Option<String>) -> Self {
        let Some(css) = array else {
            return Self::Inherit;
        };
        let mut lengths = Vec::new();
        for token in css
            .split(|c: char| c == ',' || c.is_ascii_whitespace())
            .filter(|s| !s.is_empty())
        {
            let Ok(n) = token.strip_suffix("px").unwrap_or(token).parse::<f64>() else {
                return Self::Solid;
            };
            if !n.is_finite() || n < 0. || n > f64::from(f32::MAX) {
                return Self::Solid;
            }
            lengths.push(n);
        }
        if lengths.len() % 2 == 1 {
            lengths.extend_from_within(..);
        }
        let period: f64 = lengths.iter().sum();
        // Below the ribbon solver's geometric tolerance, use the solid fallback.
        if !period.is_finite() || period < 0.001 {
            return Self::Solid;
        }
        Self::Array {
            css,
            lengths,
            period,
        }
    }
    pub fn css(&self) -> Option<&str> {
        if let Self::Array { css, .. } = self {
            Some(css)
        } else {
            None
        }
    }
}

/// Jump directly to the period intersecting this visible interval. Offscreen
/// prefixes never consume work and a full export walks every visible period.
pub(super) fn svg_dash_gaps_into(
    pattern: &DashPattern,
    offset: f32,
    window: Range<f64>,
    gaps: &mut Vec<Range<f64>>,
    mut dot: impl FnMut(f64),
) {
    let DashPattern::Array {
        lengths, period, ..
    } = pattern
    else {
        return;
    };
    let mut cursor = window.start - (window.start + f64::from(offset)).rem_euclid(*period);
    while cursor < window.end {
        let prev = cursor;
        for &[on, off] in lengths.as_chunks::<2>().0 {
            if on == 0. && window.contains(&cursor) {
                dot(cursor);
            }
            let left = cursor + on;
            cursor = left + off;
            let gap = left.max(window.start)..cursor.min(window.end);
            if !gap.is_empty() {
                gaps.push(gap);
            }
        }
        if cursor <= prev {
            break;
        }
    }
}

fn polygon(data: &mut String, outline: &[ViewPoint]) {
    for (i, p) in outline.iter().enumerate() {
        write!(data, "{}{} {}", if i == 0 { 'M' } else { 'L' }, p.x, p.y).unwrap();
    }
    if !outline.is_empty() {
        data.push('Z');
    }
}

#[derive(Clone, Copy)]
pub(super) struct RibbonPaint<'a> {
    pub key: &'a str,
    pub attribute: &'a str,
    pub id: &'a str,
    pub color: &'a str,
    pub target: Option<&'a str>,
    pub extra: f32,
    pub halo_crossing: bool,
}

/// A local axis extended to distances zero and total preserves the original
/// progress even with CSS colors that have no numeric representation here.
fn gradient_axis(a: crate::RibbonSection, b: crate::RibbonSection, total: f64) -> [f64; 4] {
    let dx = f64::from(b.center.x) - f64::from(a.center.x);
    let dy = f64::from(b.center.y) - f64::from(a.center.y);
    let len = b.distance_px - a.distance_px;
    // A fan has constant progress. Use a long axis centered at its arc fraction.
    let (ux, uy) = if len > 0. && (dx != 0. || dy != 0.) {
        (dx / len, dy / len)
    } else {
        (1e6 / total, 0.)
    };
    let x = f64::from(a.center.x) - ux * a.distance_px;
    let y = f64::from(a.center.y) - uy * a.distance_px;
    [x, y, x + ux * total, y + uy * total]
}

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_ribbons(
    walk: &mut StrokeWalkScratch,
    buf: &mut RibbonBuffers,
    ink: &WorldInk,
    style: &ResolvedSvgEdgeStyle<'_>,
    clip: ViewRect,
    labels: &[CanvasRect],
    paint: RibbonPaint<'_>,
    output: &mut String,
    definitions: &mut String,
) {
    let RibbonBuffers {
        sections,
        bands,
        outline,
        cuts,
        gaps,
        stops,
        data,
    } = buf;
    let RibbonPaint {
        key,
        attribute,
        id,
        color,
        target,
        extra,
        halo_crossing,
    } = paint;
    let total: f64 = walk.screen_segments.iter().map(|s| s.2).sum();
    let extent = ink.trim..total - ink.end_trim;
    let start = style.stroke_width;
    let end = style.end_width.unwrap_or(start);
    let radius = |d: f64| 0.5 * (start + extra + (end - start) * (d / total) as f32);
    let fades = if halo_crossing { &walk.gaps[..] } else { &[] };
    stops.clear();
    cuts.clear();
    if halo_crossing {
        for fade in fades {
            let cut = crate::halo_fade_boundaries(fade);
            stops.extend([fade.start, cut.start, cut.end, fade.end]);
            cuts.push(cut);
        }
    } else {
        cuts.extend_from_slice(&walk.gaps);
    }
    for label in labels {
        let Some(rect) = label.to_view_rect(ViewportTransform::default()) else {
            continue;
        };
        let mut base = 0.;
        for &(a, b, len) in &walk.screen_segments {
            if let Some((lo, hi)) = crate::stroke::clip_segment_to_rect_f64(a, b, rect)
                && hi > lo
            {
                cuts.push(base + lo * len..base + hi * len);
            }
            base += len;
        }
    }
    merge(cuts);
    gaps.clear();
    let mut index = 0;
    // Clip before expanding dash cycles. Use half-open segment windows so a
    // zero-length on at an interior vertex contributes only one round dot.
    if let DashPattern::Array { .. } = style.dash {
        crate::stroke::visit_intervals(
            &walk.screen_segments,
            extent.clone(),
            clip,
            &[],
            cuts,
            &mut walk.intervals,
            |segment, base, span| {
                svg_dash_gaps_into(
                    &style.dash,
                    style.dash_offset,
                    base + span.start..base + span.end,
                    gaps,
                    |d| {
                        if style.cap != StrokeCap::Round {
                            return;
                        }
                        let p = crate::stroke::sample(segment, base, d - base).point;
                        let r = radius(d);
                        let alpha = crate::crossing_coverage(fades, d);
                        let fill = if let Some(target) = target {
                            let x1 = f64::from(p.x) - d;
                            let x2 = x1 + total;
                            let name = format!("jf-{key}-dot-{index}");
                            index += 1;
                            writeln!(definitions,r#"<linearGradient id="{name}" gradientUnits="userSpaceOnUse" x1="{x1}" y1="0" x2="{x2}" y2="0"><stop offset="0" stop-color="{color}"/><stop offset="1" stop-color="{target}"/></linearGradient>"#).unwrap();
                            format!("url(#{name})")
                        } else {
                            color.to_owned()
                        };
                        writeln!(output,r#"<circle {attribute}="{id}" cx="{}" cy="{}" r="{r}" fill="{fill}" opacity="{alpha}"/>"#,p.x,p.y).unwrap();
                    },
                );
                false
            },
        );
    }
    gaps.extend_from_slice(cuts);
    merge(gaps);
    let policy = StrokeCapPolicy {
        endpoint_cap: style.cap,
        ..Default::default()
    };
    let mut painter = BandPainter {
        paint,
        index,
        total,
        fades,
        clip,
        output,
        definitions,
    };
    data.clear();
    crate::stroke::walk_visible_stroke_runs_with_scratch(
        &walk.screen_segments,
        extent.clone(),
        clip,
        &[],
        gaps,
        None,
        0.,
        usize::MAX,
        &mut walk.intervals,
        &mut walk.run,
        |run| {
            let span = run[0].distance_px..run.last().unwrap().distance_px;
            let caps = policy.caps(span, extent.clone(), cuts);
            crate::solve_ribbon_sections_with_stops(
                run,
                caps,
                stops,
                radius,
                |strip| {
                    if target.is_none() && fades.is_empty() {
                        crate::ribbon_outline_polygon_into(strip, outline);
                        polygon(data, outline);
                        return;
                    }
                    bands.walk(
                        strip,
                        1.,
                        |_, _| false,
                        |band| {
                            painter.band(band, data);
                        },
                    );
                },
                sections,
            );
        },
    );
    if !data.is_empty() {
        writeln!(
            output,
            r#"<path {attribute}="{id}" d="{data}" fill="{color}" stroke="none"/>"#
        )
        .unwrap();
    }
}

struct BandPainter<'a> {
    paint: RibbonPaint<'a>,
    index: usize,
    total: f64,
    fades: &'a [Range<f64>],
    clip: ViewRect,
    output: &'a mut String,
    definitions: &'a mut String,
}
impl BandPainter<'_> {
    fn band(&mut self, band: crate::GradientBand<'_>, data: &mut String) {
        let RibbonPaint {
            key,
            attribute,
            id,
            color,
            target,
            ..
        } = self.paint;
        let index = self.index;
        self.index += 1;
        let (a, b) = (band.first, band.last);
        let fill = if let Some(target) = target {
            let [x1, y1, x2, y2] = gradient_axis(a, b, self.total);
            let name = format!("jf-{key}-gradient-{index}");
            writeln!(self.definitions,r#"<linearGradient id="{name}" gradientUnits="userSpaceOnUse" x1="{x1}" y1="{y1}" x2="{x2}" y2="{y2}"><stop offset="0" stop-color="{color}"/><stop offset="1" stop-color="{target}"/></linearGradient>"#).unwrap();
            format!("url(#{name})")
        } else {
            color.to_owned()
        };
        let ca = crate::crossing_coverage(self.fades, a.distance_px);
        let cb = crate::crossing_coverage(self.fades, b.distance_px);
        let coverage = if ca != cb {
            // Scope the fade to this polygon. A folded-back neighbor may occupy
            // exactly the same world coordinates at full opacity.
            let name = format!("jf-{key}-fade-{index}");
            let clip = self.clip;
            writeln!(self.definitions,r#"<linearGradient id="{name}" gradientUnits="userSpaceOnUse" x1="{}" y1="{}" x2="{}" y2="{}"><stop offset="0" stop-color="white" stop-opacity="{ca}"/><stop offset="1" stop-color="white" stop-opacity="{cb}"/></linearGradient>"#,a.center.x,a.center.y,b.center.x,b.center.y).unwrap();
            writeln!(self.definitions,r#"<mask id="{name}-mask"><rect x="{}" y="{}" width="{}" height="{}" fill="url(#{name})"/></mask>"#,clip.origin.x,clip.origin.y,clip.size.width,clip.size.height).unwrap();
            format!(r#" mask="url(#{name}-mask)""#)
        } else if ca < 1. {
            format!(r#" opacity="{ca}""#)
        } else {
            String::new()
        };
        // Back the antialiased seam within a continuous gradient, never across
        // a cut or into a fade shoulder.
        if target.is_some()
            && self.fades.is_empty()
            && let Some(joint) = band.joint_backing
        {
            polygon(data, &joint);
            writeln!(self.output, r#"<path d="{data}" fill="{fill}"/>"#).unwrap();
            data.clear();
        }
        polygon(data, band.outline);
        writeln!(
            self.output,
            r#"<path {attribute}="{id}" d="{data}" fill="{fill}" stroke="none"{coverage}/>"#
        )
        .unwrap();
        data.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use PathCommand::{LineTo, MoveTo};
    #[test]
    fn halo_does_not_erase_a_returning_segment_at_the_same_position() {
        let p = |x| CanvasPoint::new(x, 0.);
        let commands = [MoveTo(p(0.)), LineTo(p(100.)), LineTo(p(0.))];
        let gaps = [EdgeCrossingGap::new(p(50.), 0.25, 10.)];
        let mut scene = super::super::SvgScene::default();
        let mut tag = super::super::SvgPathTag::new("data-edge", "fold", "fold");
        tag.gaps = &gaps;
        super::super::paint_path(
            &mut scene,
            &commands,
            None,
            &super::super::ExportScope::AllVisible,
            &Default::default(),
            &ResolvedSvgEdgeStyle::new(
                super::super::SvgEdgeStyle::new()
                    .with_stroke_width(20.)
                    .with_cap(StrokeCap::Butt),
                "black",
            ),
            &super::super::SvgExportOptions::default().with_edge_crossings(
                crate::EdgeCrossingPolicy::Halo {
                    width_px: 10.,
                    max_crossings: 1,
                },
            ),
            tag,
        );
        assert_eq!(scene.edges.matches(" mask=").count(), 2);
        let last = scene
            .edges
            .lines()
            .rfind(|s| s.contains("data-edge"))
            .unwrap();
        assert!(
            !last.contains("mask=") && last.contains("L0 -10L0 10"),
            "{last}"
        );
    }

    #[test]
    fn bridge_stays_on_its_arm_and_phase_advances_across_moves() {
        let p = |x| CanvasPoint::new(x, 0.);
        let commands = [
            MoveTo(p(0.)),
            LineTo(p(10.)),
            MoveTo(p(40.)),
            LineTo(p(50.)),
        ];
        let mut walk = StrokeWalkScratch::default();
        let mut out = Vec::new();
        bridge_path(
            &commands,
            &[EdgeCrossingGap::new(p(9.), 0.45, 6.)],
            &mut walk,
            &mut out,
        );
        assert_eq!(walk.gaps.len(), 1);
        assert_eq!(walk.gaps[0].end, 10.);
        assert!(matches!(out[2],PathCommand::CubicTo{to,..} if to==p(10.)));
        assert_eq!(&out[3..], &commands[2..]);
        let coincident = [
            MoveTo(p(0.)),
            LineTo(p(10.)),
            MoveTo(p(10.)),
            LineTo(p(20.)),
        ];
        bridge_path(
            &coincident,
            &[EdgeCrossingGap::new(p(9.), 0.45, 6.)],
            &mut walk,
            &mut out,
        );
        assert_eq!(walk.subpath_starts, [(1, 10.)]);
        assert_eq!(walk.gaps[0].end, 10.);
        assert_eq!(&out[3..], &coincident[2..]);
        let style = ResolvedSvgEdgeStyle::new(
            super::super::SvgEdgeStyle::new()
                .with_cap(StrokeCap::Butt)
                .with_dash_pattern([4., 2.]),
            "black",
        );
        let ink = super::super::world_ink(
            &commands,
            crate::EdgeStrokePrepareOptions::new(2.),
            &[],
            &mut walk,
        )
        .unwrap();
        let mut svg = String::new();
        paint_ribbons(
            &mut walk,
            &mut RibbonBuffers::default(),
            &ink,
            &style,
            ViewRect::new(ViewPoint::new(-1., -2.), crate::ViewSize::new(60., 4.)),
            &[],
            RibbonPaint {
                key: "arm",
                attribute: "data-trunk",
                id: "0",
                color: "black",
                target: None,
                extra: 0.,
                halo_crossing: false,
            },
            &mut svg,
            &mut String::new(),
        );
        let starts: Vec<_> = svg
            .split('M')
            .skip(1)
            .map(|s| s.split_once(' ').unwrap().0)
            .collect();
        assert_eq!(starts, ["0", "6", "42", "48"]);
    }
}
