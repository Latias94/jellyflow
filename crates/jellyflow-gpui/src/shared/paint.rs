//! Vector painting primitives for background grids, Phase B edges, semantic overlays, and
//! interactive minimaps.

use crate::backend::{
    Background, BorderStyle, Bounds, BoxShadow, ContentMask, Corners, Edges, FillOptions, FillRule,
    Hsla, LineCap, LineJoin, LinearColorStop, PaintQuad, PathBuilder, PathStyle, Pixels, Point,
    Rgba, Size, StrokeOptions, Window, fill, linear_color_stop, linear_gradient, point, px, size,
};
use jellyflow::{
    AlignmentAxis, AlignmentGuide, BranchSide, CanvasPoint, CanvasRect, CanvasView,
    DEFAULT_ANIMATED_DASH_PATTERN, DEFAULT_AS_CHILD_STUB_PX, DropIntent, DropPreview,
    EdgeFlattenOptions, EdgeId, EdgeKind, EdgeMarkerKind, EdgePaintItem, EdgePaintPlan, EdgePath,
    ForkTrunkPaintItem, ForkWingAccumulator, FramePlan, GraphSource, HitTarget,
    InteractionPresentation, MAX_HALO_WIDTH_PX, MAX_STROKE_WIDTH_PX, MAX_VISIBLE_DASHES,
    MiniMapOptions, MiniMapProjection, NodeEmphasis, NodeId, PathCommand, RibbonSection,
    StrokeSample, SummaryBracketPaintItem, ViewEdgeId, ViewPoint, ViewRect, ViewSize,
    ViewportTransform, build_minimap_scene, clip_segment_to_rect_f64, compute_grid_octaves,
    expand_knockout_rects, flatten_edge_path, grid_axis_ticks, knockout_margin_px,
    ribbon_outline_polygon, sanitize_dash_pattern, sanitize_dash_pattern_min,
    segments_intersect_rect, solve_ribbon_sections, walk_visible_stroke_runs,
};
use rustc_hash::FxHashMap;

use crate::{
    BackgroundPattern, CanvasAppearance, CanvasBackground, EdgeHalo, EdgeStyle, GridStyle,
    MiniMapNodeStyle, StrokeCap,
};

#[cfg(test)]
mod tests;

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

pub(super) fn opacity(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        1.0
    }
}

fn vignette_panels(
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
        let axis = |pan, extent| {
            grid_axis_ticks(pan, viewport.zoom, 0., extent, octave.step_px, major_every)
                .map(|tick| (tick.pos_px, tick.is_major))
        };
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
        let xs = axis(viewport.pan.x, w);
        let ys = axis(viewport.pan.y, h);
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

fn default_edge_width(appearance: &CanvasAppearance, zoom: f32) -> f32 {
    let width = positive(Some(appearance.edge_stroke_width)).unwrap_or(2.0);
    (width * zoom.sqrt()).clamp(1.25, 4.5)
}

fn scaled_width(width: f32, zoom: f32) -> f32 {
    (width * zoom.sqrt()).clamp(f32::MIN_POSITIVE, MAX_STROKE_WIDTH_PX)
}

fn edge_base_width(style: EdgeStyle, zoom: f32, fallback: f32) -> f32 {
    positive(style.stroke_width).map_or(fallback, |width| scaled_width(width, zoom))
}

fn resting_width(kind: EdgeKind, width: f32) -> f32 {
    if kind == EdgeKind::Structural {
        (width * 1.15).min(MAX_STROKE_WIDTH_PX)
    } else {
        width
    }
}

fn base_color(kind: EdgeKind, proxied: bool, appearance: &CanvasAppearance) -> Hsla {
    let theme = &appearance.theme;
    if proxied {
        return theme.edge_proxied;
    }
    match kind {
        EdgeKind::Structural => theme.edge_structural,
        EdgeKind::Flow => theme.edge_flow,
        EdgeKind::Reference => theme.edge_reference,
    }
}

fn paint_fork_trunks(
    plan: &EdgePaintPlan,
    appearance: &CanvasAppearance,
    zoom: f32,
    base_width: f32,
    style: impl Fn(&EdgePaintItem) -> EdgeStyle,
    mut paint: impl FnMut(&[ForkTrunkPaintItem], Hsla, f32),
) {
    if plan.fork_trunks.is_empty() {
        return;
    }
    // A wing can span both paint layers. Resolve its base stroke before hover and cut feedback.
    let mut wings = ForkWingAccumulator::new();
    for item in plan.resting_edges.iter().chain(&plan.elevated_edges) {
        if !item.has_fork_trunk {
            continue;
        }
        let style = style(item);
        let mut color = style
            .stroke_color
            .unwrap_or_else(|| base_color(item.kind, item.proxied, appearance));
        color.a = opacity(color.a) * opacity(style.opacity);
        let width = resting_width(item.kind, edge_base_width(style, zoom, base_width));
        wings.record_edge_item(item, color, width);
    }
    // Composite overlapping caps once per wing, in first appearance order.
    let mut groups = Vec::<Vec<ForkTrunkPaintItem>>::new();
    let mut indices = FxHashMap::default();
    for trunk in &plan.fork_trunks {
        let index = *indices
            .entry((trunk.parent, trunk.side))
            .or_insert_with(|| {
                groups.push(Vec::new());
                groups.len() - 1
            });
        groups[index].push(*trunk);
    }
    for group in groups {
        let (mut color, width, dimmed) = wings.resolve(
            group[0].parent,
            group[0].side,
            appearance.theme.edge_structural,
            resting_width(EdgeKind::Structural, base_width),
        );
        if dimmed {
            color.a *= opacity(appearance.chrome.dimmed_edge_opacity);
        }
        paint(&group, color, width);
    }
}

fn fork_path(
    trunks: &[ForkTrunkPaintItem],
    bounds: Bounds<Pixels>,
    viewport: ViewportTransform,
    width: f32,
) -> PathBuilder {
    let mut builder = ribbon_builder();
    let clip = stroke_clip(bounds, width);
    for trunk in trunks {
        let (Some(a), Some(b)) = (
            viewport.screen_point_for_canvas(trunk.start),
            viewport.screen_point_for_canvas(trunk.end),
        ) else {
            continue;
        };
        let length = screen_length(a, b);
        walk_visible_stroke_runs(
            &[(a, b, length)],
            0.0..length,
            clip,
            &[],
            None,
            0.,
            MAX_VISIBLE_DASHES,
            |run| {
                solve_ribbon_sections(
                    run,
                    StrokeCap::Round,
                    |_| width * 0.5,
                    |sections| {
                        add_outline(
                            &mut builder,
                            bounds.origin,
                            &ribbon_outline_polygon(sections),
                        );
                    },
                );
            },
        );
    }
    builder
}

#[derive(Default)]
pub(super) struct ResolvedEdgeStyles {
    pub edges: FxHashMap<ViewEdgeId, EdgeStyle>,
    pub brackets: FxHashMap<NodeId, EdgeStyle>,
    pub preview: Option<EdgeStyle>,
}

/// Paints Phase B resting and elevated edges and brackets using pre-resolved styles.
///
/// Returns `true` strictly when at least one edge that actually intersects the painted viewport
/// bounds requests flow animation with a finite non-zero speed.
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_edges(
    bounds: Bounds<Pixels>,
    view: &CanvasView,
    plan: &EdgePaintPlan,
    presentation: &InteractionPresentation,
    appearance: &CanvasAppearance,
    resolved_styles: &ResolvedEdgeStyles,
    label_rects: &FxHashMap<EdgeId, Vec<ViewRect>>,
    edge_anim_phase: f32,
    window: &mut Window,
) -> bool {
    let viewport = view.viewport();
    if !viewport.is_valid() {
        return false;
    }
    let base_width = default_edge_width(appearance, viewport.zoom);
    let mut any_animated = false;

    let style = |item: &EdgePaintItem| {
        resolved_styles
            .edges
            .get(&item.view_edge)
            .copied()
            .unwrap_or_default()
    };
    paint_fork_trunks(
        plan,
        appearance,
        viewport.zoom,
        base_width,
        style,
        |trunks, color, width| {
            if let Ok(path) = fork_path(trunks, bounds, viewport, width).build() {
                window.paint_path(path, color);
            }
        },
    );
    let mut paint = |path: &EdgePath, state, style, labels: &[ViewRect]| {
        let (wire, animated) = styled_wire(
            state,
            style,
            appearance,
            viewport.zoom,
            base_width,
            edge_anim_phase,
        );
        any_animated |= wire.paint(bounds, viewport, path, labels, window) && animated;
    };
    for (elevated, edges) in [(false, &plan.resting_edges), (true, &plan.elevated_edges)] {
        for item in edges {
            if let Some(path) = item.path.path(view) {
                let labels = match item.view_edge {
                    ViewEdgeId::Authored(id) => {
                        label_rects.get(&id).map(Vec::as_slice).unwrap_or_default()
                    }
                    ViewEdgeId::Structural(_) => &[],
                };
                paint(
                    path,
                    StrokeState::edge(item, presentation),
                    style(item),
                    labels,
                );
            }
        }
        for item in &plan.summary_brackets {
            if item.is_elevated() == elevated {
                let style = resolved_styles
                    .brackets
                    .get(&item.summary_node)
                    .copied()
                    .unwrap_or_default();
                paint(&item.path, StrokeState::bracket(item), style, &[]);
            }
        }
    }
    any_animated
}

#[derive(Default)]
struct StrokeState {
    kind: EdgeKind,
    proxied: bool,
    selected: bool,
    hovered: bool,
    emphasis: NodeEmphasis,
    marked_for_cut: bool,
    splice_target: bool,
    source_marker: EdgeMarkerKind,
    target_marker: EdgeMarkerKind,
    target_marker_backoff_px: f32,
}

impl StrokeState {
    fn edge(item: &EdgePaintItem, presentation: &InteractionPresentation) -> Self {
        Self {
            kind: item.kind,
            proxied: item.proxied,
            selected: item.selected,
            hovered: item.hovered,
            emphasis: item.emphasis,
            marked_for_cut: presentation.is_edge_marked_for_cut(item.view_edge),
            splice_target: presentation.is_edge_splice_target(item.view_edge),
            source_marker: item.source_marker,
            target_marker: item.target_marker,
            target_marker_backoff_px: item.target_marker_backoff_px,
        }
    }

    fn bracket(item: &SummaryBracketPaintItem) -> Self {
        Self {
            kind: EdgeKind::Structural,
            selected: item.selected,
            hovered: item.hovered,
            emphasis: item.emphasis,
            ..Self::default()
        }
    }
}

fn styled_wire(
    item: StrokeState,
    mut custom_style: EdgeStyle,
    appearance: &CanvasAppearance,
    zoom: f32,
    base_width: f32,
    edge_anim_phase: f32,
) -> (Wire, bool) {
    let StrokeState {
        marked_for_cut,
        splice_target,
        ..
    } = item;
    let theme = &appearance.theme;
    let default_color = if item.selected {
        theme.edge_selected
    } else if item.hovered {
        theme.edge_hover
    } else {
        base_color(item.kind, item.proxied, appearance)
    };
    let dimmed = item.emphasis == NodeEmphasis::Dimmed
        && !item.selected
        && !item.hovered
        && !marked_for_cut
        && !splice_target;
    let highlighted = item.emphasis == NodeEmphasis::Highlighted;

    let color = if marked_for_cut {
        theme.cut_edge
    } else if splice_target {
        theme.drop_splice
    } else {
        custom_style.stroke_color.unwrap_or(default_color)
    };
    let target_color = if marked_for_cut || splice_target {
        None
    } else {
        custom_style.target_color
    };
    if dimmed {
        custom_style.opacity =
            opacity(custom_style.opacity) * opacity(appearance.chrome.dimmed_edge_opacity);
    }

    let taper = positive(custom_style.end_width);
    let edge_base_width = edge_base_width(custom_style, zoom, base_width);
    let stroke_width = if marked_for_cut || splice_target {
        edge_base_width * 1.55
    } else if item.selected {
        edge_base_width * 1.45
    } else if item.hovered {
        edge_base_width * 1.25
    } else if dimmed {
        (edge_base_width * 0.85).max(1.0)
    } else if highlighted {
        edge_base_width * 1.15
    } else {
        resting_width(item.kind, edge_base_width)
    };

    let halo_alpha = if marked_for_cut || splice_target {
        0.28
    } else if item.selected || item.hovered {
        0.22
    } else if highlighted {
        0.14
    } else {
        0.0
    };
    let halo = (halo_alpha > 0.0).then_some(EdgeHalo::new(
        Hsla {
            a: opacity(color.a) * halo_alpha,
            ..color
        },
        5.5,
    ));
    let default_dash = if item.proxied {
        Some((4.0_f32, 4.0_f32))
    } else if item.kind == EdgeKind::Reference {
        Some((7.0_f32, 5.0_f32))
    } else {
        None
    };
    let wire = Wire {
        style: custom_style,
        bg_fill: theme.background,
        color,
        target: target_color,
        width: stroke_width.min(MAX_STROKE_WIDTH_PX),
        end_width: taper.map(|w| {
            (scaled_width(w, zoom) * (stroke_width / edge_base_width)).min(MAX_STROKE_WIDTH_PX)
        }),
        halo,
        dash: default_dash,
        phase: 0.,
        source_marker: item.source_marker,
        target_marker: item.target_marker,
        target_marker_backoff: item.target_marker_backoff_px,
    };
    wire.resolve(!marked_for_cut && !dimmed, edge_anim_phase)
}

fn edge_intersects_bounds(
    bounds: Bounds<Pixels>,
    viewport: ViewportTransform,
    path: &EdgePath,
    stroke_width: f32,
) -> bool {
    if let [PathCommand::MoveTo(a), PathCommand::LineTo(b)] = path.commands.as_slice() {
        let Some((a, b)) = viewport
            .screen_point_for_canvas(*a)
            .zip(viewport.screen_point_for_canvas(*b))
        else {
            return false;
        };
        return clip_segment_to_rect_f64(a, b, stroke_clip(bounds, stroke_width)).is_some();
    }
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

impl crate::CanvasPaintContext {
    /// Paint world-space commands with stroke width and dash lengths in logical pixels.
    pub fn paint_path_commands(
        &self,
        commands: &[PathCommand],
        fill: Option<Hsla>,
        stroke: Option<(Hsla, f32)>,
        dash: Option<(f32, f32)>,
        window: &mut Window,
    ) {
        let paint = |mut builder: PathBuilder, color, window: &mut Window| {
            append_commands(&mut builder, commands, |p| self.canvas_to_window(p));
            if let Ok(path) = builder.build() {
                window.paint_path(path, color);
            }
        };
        if let Some(color) = fill {
            paint(PathBuilder::fill(), color, window);
        }
        if let Some((color, width)) = stroke
            && width.is_finite()
            && width > 0.
        {
            let width = width.clamp(0.25, MAX_STROKE_WIDTH_PX);
            let mut builder = stroke_builder(width, StrokeCap::Round);
            if let Some(pattern) = dash.and_then(|d| sanitize_dash_pattern_min(d, 0.25)) {
                // Expand only visible dashes, with the phase measured from the original path.
                let path = EdgePath {
                    commands: commands.to_vec(),
                    label: jellyflow::EdgePathLabel {
                        point: CanvasPoint::default(),
                        offset_x: 0.,
                        offset_y: 0.,
                    },
                };
                let Some(segments) = screen_segments(self.viewport, &path) else {
                    return;
                };
                walk_visible_stroke_runs(
                    &segments,
                    0.0..f64::INFINITY,
                    stroke_clip(self.bounds, width),
                    &[],
                    Some(pattern),
                    0.,
                    MAX_VISIBLE_DASHES,
                    |run| append_run(&mut builder, self.bounds.origin, run),
                );
                if let Ok(path) = builder.build() {
                    window.paint_path(path, color);
                }
            } else {
                paint(builder, color, window);
            }
        }
    }
}

fn append_commands(
    builder: &mut PathBuilder,
    commands: &[PathCommand],
    project: impl Fn(CanvasPoint) -> Option<ScreenPoint>,
) {
    for cmd in commands {
        match *cmd {
            PathCommand::MoveTo(p) => {
                if let Some(p) = project(p) {
                    builder.move_to(p)
                }
            }
            PathCommand::LineTo(p) => {
                if let Some(p) = project(p) {
                    builder.line_to(p)
                }
            }
            PathCommand::CubicTo {
                control1,
                control2,
                to,
            } => {
                if let (Some(a), Some(b), Some(c)) =
                    (project(control1), project(control2), project(to))
                {
                    builder.cubic_bezier_to(c, a, b)
                }
            }
        }
    }
}

fn stroke_builder(width: f32, cap: StrokeCap) -> PathBuilder {
    PathBuilder::default().with_style(PathStyle::Stroke(StrokeOptions {
        line_width: width,
        line_cap: match cap {
            StrokeCap::Butt => LineCap::Butt,
            StrokeCap::Square => LineCap::Square,
            _ => LineCap::Round,
        },
        line_join: LineJoin::Round,
        ..Default::default()
    }))
}

struct Wire {
    style: EdgeStyle,
    bg_fill: Hsla,
    color: Hsla,
    target: Option<Hsla>,
    width: f32,
    end_width: Option<f32>,
    halo: Option<EdgeHalo>,
    dash: Option<(f32, f32)>,
    phase: f64,
    source_marker: EdgeMarkerKind,
    target_marker: EdgeMarkerKind,
    target_marker_backoff: f32,
}

type ScreenPoint = Point<Pixels>;
type ScreenSegment = (ViewPoint, ViewPoint, f64);

fn screen_length(a: ViewPoint, b: ViewPoint) -> f64 {
    (f64::from(b.x) - f64::from(a.x)).hypot(f64::from(b.y) - f64::from(a.y))
}

// Keep geometry in canvas-local logical pixels until submitting it to GPUI.
fn stroke_clip(bounds: Bounds<Pixels>, pad: f32) -> ViewRect {
    ViewRect::new(
        ViewPoint::new(-pad, -pad),
        ViewSize::new(
            bounds.size.width.as_f32() + 2. * pad,
            bounds.size.height.as_f32() + 2. * pad,
        ),
    )
}

fn screen_segments(viewport: ViewportTransform, path: &EdgePath) -> Option<Vec<ScreenSegment>> {
    let flat = flatten_edge_path(path, EdgeFlattenOptions::new(0.25 / viewport.zoom)).ok()?;
    let mut segments = Vec::with_capacity(flat.segments.len());
    for segment in flat.segments {
        let a = viewport.screen_point_for_canvas(segment.from)?;
        let b = viewport.screen_point_for_canvas(segment.to)?;
        let len = screen_length(a, b);
        if len > 0. {
            segments.push((a, b, len));
        }
    }
    Some(segments)
}

fn append_run(builder: &mut PathBuilder, origin: ScreenPoint, run: &[StrokeSample]) {
    builder.move_to(view_to_window(origin, run[0].point));
    for sample in &run[1..] {
        builder.line_to(view_to_window(origin, sample.point));
    }
}

fn add_outline(builder: &mut PathBuilder, origin: ScreenPoint, points: &[ViewPoint]) {
    if let Some((first, rest)) = points.split_first() {
        builder.move_to(view_to_window(origin, *first));
        for &p in rest {
            builder.line_to(view_to_window(origin, p));
        }
        builder.close();
    }
}

impl Wire {
    // Resolve explicit solids, invalid patterns and invisible ink before requesting ticks.
    fn resolve(mut self, allow_animation: bool, elapsed: f32) -> (Self, bool) {
        let alpha = opacity(self.style.opacity);
        let fade = |color: &mut Hsla| color.a = opacity(color.a) * alpha;
        fade(&mut self.color);
        fade(&mut self.bg_fill);
        for color in [
            &mut self.target,
            &mut self.style.marker_color,
            &mut self.style.source_marker_color,
            &mut self.style.target_marker_color,
        ]
        .into_iter()
        .flatten()
        {
            fade(color);
        }
        if let Some(halo) = self.style.halo.as_mut().unwrap_or(&mut self.halo) {
            fade(&mut halo.color);
        }
        let speed = self.style.animation_speed_px_per_sec;
        let moving =
            allow_animation && self.style.animated && speed.is_finite() && speed.abs() > 1e-3;
        self.dash = self
            .style
            .dash
            .unwrap_or_else(|| {
                self.dash
                    .or(moving.then_some(DEFAULT_ANIMATED_DASH_PATTERN))
            })
            .and_then(sanitize_dash_pattern);
        let visible_ink = self.color.a > 0.
            || self.target.is_some_and(|c| c.a > 0.)
            || self.halo().is_some_and(|halo| halo.color.a > 0.);
        let animated = moving && self.dash.is_some() && visible_ink;
        if animated {
            self.phase = f64::from(elapsed) * f64::from(speed);
        }
        (self, animated)
    }

    fn radius_at(&self, distance: f64, total: f64, extra: f32) -> f32 {
        let end = self.end_width.unwrap_or(self.width);
        (self.width + (end - self.width) * (distance / total) as f32 + extra)
            .min(MAX_STROKE_WIDTH_PX)
            * 0.5
    }

    fn halo(&self) -> Option<EdgeHalo> {
        let mut halo = self.style.halo.unwrap_or(self.halo)?;
        halo.width_px = positive(Some(halo.width_px))?.min(MAX_HALO_WIDTH_PX);
        Some(halo)
    }

    fn paint(
        &self,
        bounds: Bounds<Pixels>,
        viewport: ViewportTransform,
        path: &EdgePath,
        labels: &[ViewRect],
        window: &mut Window,
    ) -> bool {
        let cap = self.style.line_cap.unwrap_or_default();
        let max_width = self.width.max(self.end_width.unwrap_or_default());
        let halo_width = self.halo().map_or(0., |halo| halo.width_px);
        let source = self.style.source_marker.unwrap_or(self.source_marker);
        let target = self.style.target_marker.unwrap_or(self.target_marker);
        let scale = positive(self.style.marker_scale).unwrap_or(1.0);
        let source_metrics = jellyflow::marker_metrics(source, viewport.zoom, scale);
        let target_metrics = jellyflow::marker_metrics(target, viewport.zoom, scale);
        let knockouts = self
            .style
            .label_knockout_padding_px
            .filter(|pad| !labels.is_empty() && pad.is_finite() && *pad >= 0.)
            .map(|pad| {
                expand_knockout_rects(
                    labels,
                    knockout_margin_px(pad, max_width * 0.5, halo_width, cap),
                )
            })
            .unwrap_or_default();
        let start = f64::from(self.style.source_backoff_px.max(0.));
        let backoff = f64::from(self.style.target_backoff_px.max(0.));
        let safe = stroke_clip(bounds, 4096.);
        let inside = |p| {
            viewport
                .screen_point_for_canvas(p)
                .is_some_and(|pt| safe.contains_point(pt))
        };
        let native = self.end_width.is_none()
            && self.target.is_none()
            && knockouts.is_empty()
            && start == 0.
            && backoff == 0.
            && !source_metrics.is_visible()
            && !target_metrics.is_visible()
            && self.phase == 0.
            && path.commands.iter().all(|cmd| match *cmd {
                PathCommand::MoveTo(p) | PathCommand::LineTo(p) => inside(p),
                PathCommand::CubicTo {
                    control1,
                    control2,
                    to,
                } => inside(control1) && inside(control2) && inside(to),
            });
        if native {
            if !edge_intersects_bounds(bounds, viewport, path, max_width + halo_width) {
                return false;
            }
            let mut paint = |extra: f32, color: Hsla| {
                let mut builder =
                    stroke_builder((self.width + extra).min(MAX_STROKE_WIDTH_PX), cap);
                if let Some((on, off)) = self.dash {
                    builder = builder.dash_array(&[px(on), px(off)]);
                }
                append_commands(&mut builder, &path.commands, |p| {
                    canvas_to_window(bounds.origin, viewport, p)
                });
                if let Ok(path) = builder.build() {
                    window.paint_path(path, color);
                }
            };
            if let Some(halo) = self.halo() {
                paint(halo.width_px, halo.color);
            }
            paint(0., self.color);
            return true;
        }

        // One untrimmed polyline supplies both marker chords, halo and shaft. Every
        // run keeps absolute arc length through backoffs, label holes and clipping.
        let Some(segments) = screen_segments(viewport, path) else {
            return false;
        };
        let total: f64 = segments.iter().map(|s| s.2).sum();
        let end = total - backoff;
        if start >= end {
            return false;
        }
        let extent = start + f64::from(source_metrics.shaft_trim_px)
            ..end - f64::from(target_metrics.shaft_trim_px);
        let visible = segments_intersect_rect(
            &segments,
            extent.clone(),
            stroke_clip(bounds, (max_width + halo_width) * 0.5),
            &knockouts,
        );
        if visible {
            let mut stroke = |extra: f32, color: Hsla, gradient: Option<Hsla>| {
                let ribbon = self.end_width.is_some() || gradient.is_some();
                let mut builder = if ribbon {
                    ribbon_builder()
                } else {
                    stroke_builder((self.width + extra).min(MAX_STROKE_WIDTH_PX), cap)
                };
                let clip = stroke_clip(bounds, (max_width + extra).clamp(64., MAX_STROKE_WIDTH_PX));
                walk_visible_stroke_runs(
                    &segments,
                    extent.clone(),
                    clip,
                    &knockouts,
                    self.dash,
                    self.phase,
                    MAX_VISIBLE_DASHES,
                    |run| {
                        if ribbon {
                            solve_ribbon_sections(
                                run,
                                cap,
                                |d| self.radius_at(d, total, extra),
                                |sections| {
                                    if let Some(dst) = gradient {
                                        paint_gradient(
                                            bounds.origin,
                                            sections,
                                            total,
                                            color,
                                            dst,
                                            window,
                                        );
                                    } else {
                                        add_outline(
                                            &mut builder,
                                            bounds.origin,
                                            &ribbon_outline_polygon(sections),
                                        );
                                    }
                                },
                            );
                        } else {
                            append_run(&mut builder, bounds.origin, run);
                        }
                    },
                );
                if gradient.is_none()
                    && let Ok(path) = builder.build()
                {
                    window.paint_path(path, color);
                }
            };
            if let Some(halo) = self.halo() {
                stroke(halo.width_px, halo.color, None);
            }
            stroke(0., self.color, self.target);
        }
        if let Some(pose) = jellyflow::sample_polyline_marker_pose(
            &segments,
            start,
            end,
            start,
            true,
            source_metrics,
        ) {
            paint_marker(
                bounds.origin,
                pose,
                source,
                self.style
                    .source_marker_color
                    .or(self.style.marker_color)
                    .unwrap_or(self.color),
                self.bg_fill,
                self.width,
                cap,
                window,
            );
        }
        if let Some(pose) = jellyflow::sample_polyline_marker_pose(
            &segments,
            start,
            end,
            end - f64::from(self.target_marker_backoff.max(0.)),
            false,
            target_metrics,
        ) {
            paint_marker(
                bounds.origin,
                pose,
                target,
                self.style
                    .target_marker_color
                    .or(self.style.marker_color)
                    .or(self.target)
                    .unwrap_or(self.color),
                self.bg_fill,
                self.end_width.unwrap_or(self.width),
                cap,
                window,
            );
        }
        visible
    }
}

fn positive(value: Option<f32>) -> Option<f32> {
    value.filter(|v| v.is_finite() && *v > 0.0)
}

// All contours follow the same winding. EvenOdd would subtract overlapping round caps.
fn ribbon_builder() -> PathBuilder {
    PathBuilder::default().with_style(PathStyle::Fill(FillOptions {
        fill_rule: FillRule::NonZero,
    }))
}

fn paint_gradient(
    origin: ScreenPoint,
    sections: &[RibbonSection],
    total: f64,
    source: Hsla,
    target: Hsla,
    window: &mut Window,
) {
    let pixel = 1.0 / window.scale_factor();
    let mut paint = |outline: &[ViewPoint], background: Background| {
        let mut path = ribbon_builder();
        add_outline(&mut path, origin, outline);
        if let Ok(path) = path.build() {
            window.paint_path(path, background);
        }
    };
    gradient_bands(
        sections,
        total,
        source,
        target,
        |outline, angle, from, to, join| {
            if let Some(join) = join {
                // Two independently antialiased halves cover only 75% of a shared pixel.
                // Back just the joint, compensating for source-over at half coverage.
                let mut color = to.color;
                color.a = (color.a / (2.0 - color.a)).powi(2);
                paint(&joint_backing(join, pixel), color.into());
            }
            paint(outline, linear_gradient(angle, from, to));
        },
    );
}

// Follow both sides of the seam, including a fan's stationary inner vertex.
fn joint_backing([prev, joint, next]: &[RibbonSection; 3], pixel: f32) -> [ViewPoint; 6] {
    let toward = |p: ViewPoint, q: ViewPoint| {
        let t = (pixel / p.distance_to(q)).min(0.5);
        ViewPoint::new(p.x + (q.x - p.x) * t, p.y + (q.y - p.y) * t)
    };
    [
        toward(joint.left, prev.left),
        joint.left,
        toward(joint.left, next.left),
        toward(joint.right, next.right),
        joint.right,
        toward(joint.right, prev.right),
    ]
}

fn gradient_bands(
    sections: &[RibbonSection],
    total: f64,
    source: Hsla,
    target: Hsla,
    mut emit: impl FnMut(
        &[ViewPoint],
        f32,
        LinearColorStop,
        LinearColorStop,
        Option<&[RibbonSection; 3]>,
    ),
) {
    let a = Rgba::from(source);
    let b = Rgba::from(target);
    let color_at = |d: f64| {
        let t = (d / total) as f32;
        let mix = |x: f32, y: f32| x + (y - x) * t;
        Rgba {
            r: mix(a.r, b.r),
            g: mix(a.g, b.g),
            b: mix(a.b, b.b),
            a: mix(a.a, b.a),
        }
    };
    // The same section terminates one band and starts the next. Only true run ends
    // carry caps, and clipping/dashing never reset the distance along the original path.
    let mut i = 0;
    while i + 1 < sections.len() {
        let mut end = i + 1;
        let fan = sections[i].distance_px == sections[end].distance_px;
        if fan {
            // Paint the entire arc in one polygon. A zero-length centerline
            // has no gradient direction and per-triangle AA would show seams.
            while end + 1 < sections.len()
                && sections[end + 1].distance_px == sections[i].distance_px
            {
                end += 1;
            }
        }
        let outline = ribbon_outline_polygon(&sections[i..=end]);
        let (angle, from, to) = if fan {
            (0., 0., 1.)
        } else {
            band_gradient(&sections[i], &sections[end], &outline)
        };
        emit(
            &outline,
            angle,
            linear_color_stop(color_at(sections[i].distance_px), from),
            linear_color_stop(color_at(sections[end].distance_px), to),
            sections[end - 1..].first_chunk::<3>(),
        );
        i = end;
    }
}

// GPUI scales the gradient direction by the path bounds' aspect ratio and uses
// the dominant axis extent for stop positions. Undo that scaling to follow the tangent.
fn band_gradient(a: &RibbonSection, b: &RibbonSection, outline: &[ViewPoint]) -> (f32, f32, f32) {
    let mut lo = a.center;
    let mut hi = a.center;
    for p in outline {
        lo.x = lo.x.min(p.x);
        lo.y = lo.y.min(p.y);
        hi.x = hi.x.max(p.x);
        hi.y = hi.y.max(p.y);
    }
    let w = hi.x - lo.x;
    let h = hi.y - lo.y;
    let dx = b.center.x - a.center.x;
    let dy = b.center.y - a.center.y;
    let angle = (dx * h).atan2(-dy * w).to_degrees().rem_euclid(360.0);
    let extent = if dx.abs() > dy.abs() { w } else { h };
    let mid = ViewPoint::new(lo.x + w * 0.5, lo.y + h * 0.5);
    let scale = dx.hypot(dy) * extent;
    let project = |p: ViewPoint| 0.5 + ((p.x - mid.x) * dx + (p.y - mid.y) * dy) / scale;
    // Clamp each miter to its joint color, including the part extending past the
    // centerline. On very short segments the two miters can span the whole band.
    let from = project(a.left).max(project(a.right)).max(0.0);
    let to = project(b.left).min(project(b.right)).min(1.0);
    if from < to {
        (angle, from, to)
    } else {
        (angle, 0.0, 1.0)
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_marker(
    origin: ScreenPoint,
    pose: jellyflow::MarkerPose,
    kind: EdgeMarkerKind,
    color: Hsla,
    bg_fill: Hsla,
    stroke_width: f32,
    cap: StrokeCap,
    window: &mut Window,
) {
    let m = pose.metrics;
    if !m.is_visible() {
        return;
    }
    let tip = view_to_window(origin, pose.tip);
    let ux = pose.direction.x;
    let uy = pose.direction.y;
    let nx = -uy;
    let ny = ux;
    let inset = pose.inset_center();
    let center = view_to_window(origin, inset);

    match kind {
        EdgeMarkerKind::Circle | EdgeMarkerKind::CircleOpen => {
            let radius = m.radius_px;
            let bounds = Bounds::new(
                point(center.x - px(radius), center.y - px(radius)),
                size(px(radius * 2.0), px(radius * 2.0)),
            );
            let circle = if kind == EdgeMarkerKind::CircleOpen {
                let stroke_w = stroke_width.clamp(1.4 * m.scale, radius * 0.6);
                fill(bounds, bg_fill)
                    .border_widths(px(stroke_w))
                    .border_color(color)
            } else {
                fill(bounds, color)
            };
            window.paint_quad(circle.corner_radii(px(radius)));
        }
        EdgeMarkerKind::Diamond | EdgeMarkerKind::DiamondOpen => {
            let half_l = m.length_px * 0.5;
            let half_w = m.wing_px;
            let back = point(tip.x - px(ux * m.length_px), tip.y - px(uy * m.length_px));
            let mid_x = tip.x - px(ux * half_l);
            let mid_y = tip.y - px(uy * half_l);
            let left = point(mid_x - px(nx * half_w), mid_y - px(ny * half_w));
            let right = point(mid_x + px(nx * half_w), mid_y + px(ny * half_w));
            let mut diamond = |mut builder: PathBuilder, fill: Hsla| {
                builder.move_to(tip);
                builder.line_to(left);
                builder.line_to(back);
                builder.line_to(right);
                builder.close();
                if let Ok(path) = builder.build() {
                    window.paint_path(path, fill);
                }
            };
            if kind == EdgeMarkerKind::DiamondOpen {
                diamond(PathBuilder::fill(), bg_fill);
                diamond(stroke_builder(stroke_width.max(1.4 * m.scale), cap), color);
            } else {
                diamond(PathBuilder::fill(), color);
            }
        }
        EdgeMarkerKind::Bar => {
            let half = m.wing_px;
            let mut builder = stroke_builder(stroke_width.max(1.6 * m.scale), cap);
            builder.move_to(point(center.x - px(nx * half), center.y - px(ny * half)));
            builder.line_to(point(center.x + px(nx * half), center.y + px(ny * half)));
            if let Ok(path) = builder.build() {
                window.paint_path(path, color);
            }
        }
        EdgeMarkerKind::Arrow => {
            let left = point(
                tip.x - px(ux * m.length_px - nx * m.wing_px),
                tip.y - px(uy * m.length_px - ny * m.wing_px),
            );
            let right = point(
                tip.x - px(ux * m.length_px + nx * m.wing_px),
                tip.y - px(uy * m.length_px + ny * m.wing_px),
            );
            let mut builder = stroke_builder(stroke_width, cap);
            builder.move_to(left);
            builder.line_to(tip);
            builder.line_to(right);
            if let Ok(path) = builder.build() {
                window.paint_path(path, color);
            }
        }
        EdgeMarkerKind::ArrowClosed => {
            let left = point(
                tip.x - px(ux * m.length_px - nx * m.wing_px),
                tip.y - px(uy * m.length_px - ny * m.wing_px),
            );
            let right = point(
                tip.x - px(ux * m.length_px + nx * m.wing_px),
                tip.y - px(uy * m.length_px + ny * m.wing_px),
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
        _ => {}
    }
}

/// Paints interactive overlays on top of cards: handles, connection wire, guides, marquee, lasso,
/// knife cut stroke and semantic drop preview.
///
/// Returns `true` when an active visible connection preview wire requested flow animation.
pub(crate) fn paint_overlays(
    bounds: Bounds<Pixels>,
    frame: &FramePlan,
    appearance: &CanvasAppearance,
    preview_style: Option<EdgeStyle>,
    edge_anim_phase: f32,
    show_drop_preview: bool,
    window: &mut Window,
) -> bool {
    let viewport = frame.viewport;
    let presentation = &frame.presentation;
    if !viewport.is_valid() {
        return false;
    }
    let origin = bounds.origin;
    let theme = &appearance.theme;
    let chrome = &appearance.chrome;
    let mut preview_animated = false;

    // 1. Alignment snap guides.
    for guide in &presentation.alignment_guides {
        paint_guide(bounds, viewport, *guide, theme.guide, window);
    }

    // 2. Semantic DropZone preview (InsertSibling / AsChild / MergeInto / SpliceEdge / InsideContainer).
    if show_drop_preview && let Some(preview) = presentation.drop_preview {
        paint_drop_preview(origin, viewport, preview, appearance, window);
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
            Some(true) => custom_style.stroke_color.unwrap_or(theme.connection_valid),
            None => custom_style.stroke_color.unwrap_or(theme.edge_selected),
        };
        let target_color = if valid == Some(false) {
            None
        } else {
            custom_style.target_color
        };
        let stroke_width = positive(custom_style.stroke_width)
            .unwrap_or(2.6)
            .min(MAX_STROKE_WIDTH_PX);
        let default_dash = if valid == Some(true) {
            None
        } else {
            Some((6.0, 4.0))
        };
        let wire = Wire {
            style: custom_style,
            bg_fill: theme.background,
            color,
            target: target_color,
            width: stroke_width,
            end_width: positive(custom_style.end_width).map(|width| width.min(MAX_STROKE_WIDTH_PX)),
            halo: Some(EdgeHalo::new(
                Hsla {
                    a: opacity(color.a) * 0.24,
                    ..color
                },
                5.0,
            )),
            dash: default_dash,
            phase: 0.,
            source_marker: EdgeMarkerKind::None,
            target_marker: EdgeMarkerKind::None,
            target_marker_backoff: 0.0,
        };
        let (wire, animated) = wire.resolve(valid != Some(false), edge_anim_phase);
        preview_animated = wire.paint(bounds, viewport, path, &[], window) && animated;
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
            chrome.marquee_border_width,
            chrome.marquee_corner_radius,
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

    // Keep hover feedback visual only. The hit plan retains the resting hit radius.
    let mut handle = |target: HitTarget,
                      pos: ViewPoint,
                      base: f32,
                      corner: Option<f32>,
                      width: f32,
                      bg: Hsla,
                      border: Hsla| {
        let center = view_to_window(origin, pos);
        let hovered = presentation.hovered_target == target;
        let r = base
            * if hovered {
                chrome.handle_hover_scale
            } else {
                1.0
            };
        if !r.is_finite() || r <= 0.0 {
            return;
        }
        let (bg, border) = if hovered {
            (theme.handle_stroke, theme.handle_fill)
        } else {
            (bg, border)
        };
        window.paint_quad(PaintQuad {
            bounds: Bounds::new(
                point(center.x - px(r), center.y - px(r)),
                size(px(2.0 * r), px(2.0 * r)),
            ),
            corner_radii: Corners::all(px(corner.unwrap_or(r).clamp(0.0, r))),
            background: bg.into(),
            border_widths: Edges::all(px(width.max(0.0))),
            border_color: border,
            border_style: BorderStyle::Solid,
        });
        if chrome.connect_handle_show_plus && matches!(target, HitTarget::Connect(..)) {
            let arm = px((r - width).max(0.0) * 0.72);
            let half = px((r * 0.12).clamp(0.5, 1.0));
            for (x, y) in [(arm, half), (half, arm)] {
                window.paint_quad(fill(
                    Bounds::new(point(center.x - x, center.y - y), size(x * 2.0, y * 2.0)),
                    border,
                ));
            }
        }
    };
    for h in &frame.resize_handles {
        handle(
            HitTarget::Resize(h.node, h.handle),
            h.screen_pos,
            chrome.resize_handle_radius,
            Some(chrome.resize_handle_corner_radius),
            chrome.resize_handle_border_width,
            theme.handle_fill,
            theme.handle_stroke,
        );
    }
    for h in &frame.bend_handles {
        handle(
            HitTarget::Bend(h.edge),
            h.screen_pos,
            chrome.bend_handle_radius,
            None,
            1.5,
            if h.has_custom_center {
                theme.edge_selected
            } else {
                theme.handle_fill
            },
            theme.handle_stroke,
        );
    }
    for h in &frame.reconnect_knobs {
        handle(
            HitTarget::Reconnect(h.edge, h.endpoint),
            h.screen_pos,
            chrome.reconnect_knob_radius,
            None,
            1.75,
            theme.handle_fill,
            theme.edge_selected,
        );
    }
    for &(child, pos) in &frame.branch_reconnect_knobs {
        handle(
            HitTarget::StructuralBranch(child),
            pos,
            chrome.reconnect_knob_radius,
            None,
            1.75,
            theme.handle_fill,
            theme.edge_selected,
        );
    }
    for h in &frame.connect_handles {
        handle(
            HitTarget::Connect(h.node, h.side),
            h.screen_pos,
            h.radius_px,
            None,
            chrome.connect_handle_border_width,
            theme.handle_fill,
            theme.handle_stroke,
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
        _ => {}
    }
}

fn paint_side_badge(
    origin: Point<Pixels>,
    viewport: ViewportTransform,
    badge: CanvasRect,
    active: bool,
    appearance: &CanvasAppearance,
    window: &mut Window,
) {
    let theme = &appearance.theme;
    let chrome = &appearance.chrome;
    let fill_color = if active {
        Hsla {
            a: 0.16,
            ..theme.drop_attach
        }
    } else {
        Hsla {
            a: 0.86,
            ..theme.handle_fill
        }
    };
    let border_color = if active {
        theme.drop_attach
    } else {
        Hsla {
            a: theme.drop_attach.a * 0.55,
            ..theme.drop_attach
        }
    };
    paint_canvas_box(
        origin,
        viewport,
        badge,
        fill_color,
        border_color,
        if active { 2.0 } else { 1.5 },
        chrome.drop_side_badge_corner_radius,
        if active {
            BorderStyle::Solid
        } else {
            BorderStyle::Dashed
        },
        window,
    );
    if let Some(center) = badge
        .center()
        .and_then(|center| canvas_to_window(origin, viewport, center))
    {
        let arm = px(5.0);
        let thickness = px(1.0);
        window.paint_quad(fill(
            Bounds::new(
                point(center.x - arm, center.y - thickness),
                size(arm * 2.0, thickness * 2.0),
            ),
            border_color,
        ));
        window.paint_quad(fill(
            Bounds::new(
                point(center.x - thickness, center.y - arm),
                size(thickness * 2.0, arm * 2.0),
            ),
            border_color,
        ));
    }
}

fn paint_drop_preview(
    origin: Point<Pixels>,
    viewport: ViewportTransform,
    preview: DropPreview,
    appearance: &CanvasAppearance,
    window: &mut Window,
) {
    let theme = &appearance.theme;
    let chrome = &appearance.chrome;
    let mut painted_side_badge = false;
    for side_badge in preview.side_badges_iter() {
        paint_side_badge(
            origin,
            viewport,
            side_badge.rect,
            side_badge.active,
            appearance,
            window,
        );
        painted_side_badge = true;
    }
    if !painted_side_badge && let Some(badge) = preview.badge_rect {
        paint_side_badge(origin, viewport, badge, true, appearance, window);
    }
    match preview.intent {
        DropIntent::InsertSibling {
            indicator_start,
            indicator_end,
            ..
        } => {
            // The core supplies both endpoints in canvas space for either sibling axis.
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
                    chrome.drop_ring_border_width,
                    chrome.drop_ring_corner_radius,
                    BorderStyle::Solid,
                    window,
                );
                if preview.badge_rect.is_some() {
                    return;
                }
                let anchor_x = match side {
                    BranchSide::Left => rect.left(),
                    BranchSide::Right | BranchSide::Auto => rect.right(),
                };
                let stub_x = match side {
                    BranchSide::Left => rect.left() - DEFAULT_AS_CHILD_STUB_PX / viewport.zoom,
                    BranchSide::Right | BranchSide::Auto => {
                        rect.right() + DEFAULT_AS_CHILD_STUB_PX / viewport.zoom
                    }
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
                    chrome.drop_merge_corner_radius,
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
                    chrome.drop_ring_border_width,
                    chrome.drop_container_corner_radius,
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
        DropIntent::DetachBranch { pos } => {
            if let Some(pt) = canvas_to_window(origin, viewport, pos) {
                // An isolated root surrounded by a broken ring, independent of zoom.
                let color = theme.drop_insert;
                window.paint_quad(PaintQuad {
                    bounds: Bounds::new(
                        point(pt.x - px(14.0), pt.y - px(14.0)),
                        size(px(28.0), px(28.0)),
                    ),
                    corner_radii: Corners::all(px(14.0)),
                    background: Hsla { a: 0.16, ..color }.into(),
                    border_widths: Edges::all(px(2.0)),
                    border_color: color,
                    border_style: BorderStyle::Dashed,
                });
                window.paint_quad(
                    fill(
                        Bounds::new(
                            point(pt.x - px(5.0), pt.y - px(4.0)),
                            size(px(10.0), px(8.0)),
                        ),
                        color,
                    )
                    .corner_radii(px(2.0)),
                );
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
pub(super) fn paint_minimap<S: GraphSource + ?Sized>(
    bounds: Bounds<Pixels>,
    source: &S,
    view: &CanvasView,
    presentation: &InteractionPresentation,
    canvas_viewport_size: ViewSize,
    projection: MiniMapProjection,
    appearance: &CanvasAppearance,
    minimap_styles: &FxHashMap<NodeId, MiniMapNodeStyle>,
    window: &mut Window,
) {
    let theme = &appearance.theme;
    let origin = bounds.origin;
    let panel_rect = projection.panel_rect;
    let panel = appearance.minimap_style;
    let dim = opacity(appearance.chrome.dimmed_minimap_opacity);
    let panel_bounds = Bounds::new(
        view_to_window(origin, panel_rect.origin),
        size(px(panel_rect.size.width), px(panel_rect.size.height)),
    );
    let radius = panel
        .corner_radius
        .max(0.0)
        .min(panel_rect.size.width.min(panel_rect.size.height) * 0.5);
    let corners = Corners::all(px(radius));
    if let Some(shadow) = panel.shadow {
        window.paint_drop_shadows(
            panel_bounds,
            corners,
            &[BoxShadow {
                color: shadow.color,
                offset: point(px(shadow.offset_x), px(shadow.offset_y)),
                blur_radius: px(shadow.blur_radius.max(0.0)),
                spread_radius: px(shadow.spread_radius),
                inset: false,
            }],
        );
    }
    let border = panel.border_width.max(0.0);
    window.paint_quad(PaintQuad {
        bounds: panel_bounds,
        corner_radii: corners,
        background: theme.minimap_bg.into(),
        border_widths: Edges::all(px(border)),
        border_color: theme.minimap_border,
        border_style: BorderStyle::Solid,
    });
    if let Some(color) = panel.top_rim {
        let inset = radius.min(panel_rect.size.width * 0.25).max(border);
        if panel_rect.size.width > inset * 2.0 && panel_rect.size.height > border * 2.0 + 1.0 {
            window.paint_quad(fill(
                Bounds::new(
                    panel_bounds.origin + point(px(inset), px(border)),
                    size(panel_bounds.size.width - px(inset * 2.0), px(1.0)),
                ),
                color,
            ));
        }
    }
    let mut opts = MiniMapOptions::default();
    opts.show_edges = panel.show_edges;
    opts.max_edges = appearance.minimap_max_edges;
    let scene = build_minimap_scene(
        source,
        view,
        presentation,
        canvas_viewport_size,
        projection,
        opts,
    );

    let mask = ContentMask {
        bounds: panel_bounds.intersect(&bounds),
    };
    window.with_content_mask(Some(mask), |window| {
        let paint_node =
            |node: &jellyflow::MiniMapNodeRect, container: bool, window: &mut Window| {
                let style = minimap_styles.get(&node.node).copied().unwrap_or_default();
                let width = node.rect.size.width.max(if container { 2.0 } else { 3.0 });
                let height = node.rect.size.height.max(if container { 2.0 } else { 2.5 });
                let b = Bounds::new(
                    view_to_window(origin, node.rect.origin),
                    size(px(width), px(height)),
                );
                let tint = |mut c: Hsla| {
                    if node.emphasis == NodeEmphasis::Dimmed && !node.selected {
                        c.a *= dim;
                    }
                    c
                };
                let bg = style.fill.unwrap_or(if container {
                    theme.minimap_container
                } else if node.selected {
                    theme.minimap_node_selected
                } else {
                    theme.minimap_node
                });
                let border = style.border.or(if container {
                    None
                } else if node.selected {
                    Some(theme.minimap_node_selected)
                } else if node.emphasis == NodeEmphasis::Highlighted {
                    Some(theme.minimap_viewport_stroke)
                } else {
                    None
                });
                let r = panel
                    .node_corner_radius
                    .max(0.0)
                    .min(width.min(height) * 0.5);
                if let Some(color) = border {
                    window.paint_quad(PaintQuad {
                        bounds: b,
                        corner_radii: Corners::all(px(r)),
                        background: tint(bg).into(),
                        border_widths: Edges::all(px(1.0)),
                        border_color: tint(color),
                        border_style: BorderStyle::Solid,
                    });
                } else {
                    window.paint_quad(fill(b, tint(bg)).corner_radii(px(r)));
                }
                if let Some(color) = style.accent_bar
                    && height >= 4.0
                {
                    let inset = r.min(width * 0.25);
                    let top = if border.is_some() { 1.0 } else { 0.0 };
                    window.paint_quad(fill(
                        Bounds::new(
                            b.origin + point(px(inset), px(top)),
                            size(px(width - 2.0 * inset), px((height * 0.25).clamp(1.5, 2.0))),
                        ),
                        tint(color),
                    ));
                }
            };
        for node in &scene.containers {
            paint_node(node, true, window);
        }
        if !scene.edges.is_empty() && panel.edge_width.is_finite() && panel.edge_width > 0.0 {
            let mut builder = PathBuilder::stroke(px(panel.edge_width));
            for &(a, b) in &scene.edges {
                builder.move_to(view_to_window(origin, a));
                builder.line_to(view_to_window(origin, b));
            }
            if let Ok(path) = builder.build() {
                window.paint_path(path, theme.minimap_edge);
            }
        }
        for node in &scene.nodes {
            paint_node(node, false, window);
        }
        if panel_rect.size.width <= 4.0 || panel_rect.size.height <= 4.0 {
            return;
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
                corner_radii: Corners::all(px(panel.viewport_corner_radius.max(0.0))),
                background: theme.minimap_viewport_fill.into(),
                border_widths: Edges::all(px(panel.viewport_border_width.max(0.0))),
                border_color: theme.minimap_viewport_stroke,
                border_style: BorderStyle::Solid,
            });
        }
    });
}
