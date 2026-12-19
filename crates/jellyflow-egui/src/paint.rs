mod ribbon;

use egui::{
    Align2, Color32, FontId, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2, pos2, vec2,
};
use jellyflow::{
    AlignmentAxis, CanvasPoint, CanvasView, ConnectionPolicy, DropIntent, EdgeAnchor,
    EdgeFlattenOptions, EdgeKind, EdgeMarkerKind, EdgePaintPlan, EdgePath, FramePlan, GraphSource,
    HandlePosition, HitTarget, InteractionPresentation, MiniMapProjection, MiniMapScene,
    NodeEmphasis, PathCommand, ViewEdgeId, ViewPoint, ViewRect, ViewSize, ViewportTransform,
    flatten_edge_path,
};

use rustc_hash::FxHashMap;

use crate::theme::finite_opacity;
use crate::{
    BackgroundPattern, BackgroundVignette, CanvasAppearance, CanvasTheme, EdgeHalo, EdgeStyle,
    EdgeStyleTarget, FlowCanvasCallbacks, GridStyle,
};

#[derive(Clone, Copy)]
pub(crate) struct Projection {
    pub rect: Rect,
    pub viewport: ViewportTransform,
}

impl Projection {
    pub fn screen(self, point: ViewPoint) -> Pos2 {
        self.rect.min + vec2(point.x, point.y)
    }

    pub fn local(self, point: Pos2) -> ViewPoint {
        let delta = point - self.rect.min;
        ViewPoint::new(delta.x, delta.y)
    }

    pub fn screen_rect(self, rect: ViewRect) -> Rect {
        Rect::from_min_size(
            self.screen(rect.origin),
            vec2(rect.size.width, rect.size.height),
        )
    }

    pub fn local_rect(self, rect: Rect) -> ViewRect {
        ViewRect::new(
            self.local(rect.min),
            ViewSize::new(rect.width(), rect.height()),
        )
    }

    pub fn canvas(self, point: CanvasPoint) -> Option<Pos2> {
        Some(self.screen(self.viewport.screen_point_for_canvas(point)?))
    }

    pub fn size(self) -> ViewSize {
        ViewSize::new(self.rect.width(), self.rect.height())
    }
}

pub(crate) fn background(painter: &Painter, projection: Projection, appearance: CanvasAppearance) {
    let rect = painter.clip_rect();
    painter.rect_filled(rect, 0, appearance.theme.background);
    let spacing = appearance.grid_spacing;
    let pattern = appearance.background.map_or_else(
        || match appearance.grid {
            GridStyle::None => BackgroundPattern::None,
            GridStyle::Dots => BackgroundPattern::Dots {
                spacing,
                radius: 1.0,
                major_every: 0,
                major_radius: 1.0,
            },
            GridStyle::Lines => BackgroundPattern::Lines {
                spacing,
                width: 1.0,
                major_every: 0,
                major_width: 1.0,
            },
            GridStyle::Cross => BackgroundPattern::Cross {
                spacing,
                arm_length: 2.0,
                width: 1.0,
                major_every: 0,
            },
        },
        |bg| bg.pattern,
    );
    let spacing = match pattern {
        BackgroundPattern::None => 0.0,
        BackgroundPattern::Dots { spacing, .. }
        | BackgroundPattern::Lines { spacing, .. }
        | BackgroundPattern::Cross { spacing, .. } => spacing,
    };
    let legacy = appearance.background.is_none();
    let step = if legacy { spacing.max(8.0) } else { spacing } * projection.viewport.zoom;
    if spacing.is_finite()
        && spacing > 0.0
        && step.is_finite()
        && step > 0.0
        && projection.viewport.is_valid()
    {
        let fade = appearance.background.is_some_and(|bg| bg.fade_at_low_zoom);
        for (step, alpha) in grid_octaves(step, legacy, fade) {
            grid_layer(painter, projection, pattern, appearance.theme, step, alpha);
        }
    }
    if let Some(vignette) = appearance.background.and_then(|bg| bg.vignette) {
        paint_vignette(painter, projection.rect, vignette);
    }
}

fn grid_octaves(mut step: f32, legacy: bool, fade: bool) -> [(f32, f32); 2] {
    while step < 14.0 {
        step *= 2.0;
    }
    if legacy {
        while step > 96.0 {
            step *= 0.5;
        }
    }
    let blend = if fade {
        let t = ((28.0 - step) / 14.0).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    } else {
        0.0
    };
    [(step, 1.0 - blend), (step * 2.0, blend)]
}

fn grid_layer(
    painter: &Painter,
    projection: Projection,
    pattern: BackgroundPattern,
    theme: CanvasTheme,
    step: f32,
    alpha: f32,
) {
    let alpha = finite_opacity(alpha, 0.0);
    if !step.is_finite() || alpha == 0.0 {
        return;
    }
    let rect = painter.clip_rect();
    let (every, minor, major) = match pattern {
        BackgroundPattern::None => return,
        BackgroundPattern::Lines {
            width,
            major_every,
            major_width,
            ..
        } => (major_every, width, major_width),
        BackgroundPattern::Dots {
            radius,
            major_every,
            major_radius,
            ..
        } => (major_every, radius, major_radius),
        BackgroundPattern::Cross {
            width, major_every, ..
        } => (major_every, width, width),
    };
    let ink = |is_major| {
        let (size, color) = if is_major {
            (major, theme.grid_major)
        } else {
            (minor, theme.grid)
        };
        Stroke::new(size, color.gamma_multiply(alpha))
    };
    // Use signed world indices so the major tier survives clipping and negative pans.
    let ticks = |min: f32, extent: f32, origin: f32, pan: f32| {
        let offset = f64::from(pan) * f64::from(projection.viewport.zoom) + f64::from(origin - min);
        let step = f64::from(step);
        let first = -(offset / step).floor();
        let start = offset.rem_euclid(step);
        (0..((f64::from(extent) - start) / step).ceil() as usize).map(move |i| {
            let major = every > 0 && (first + i as f64).rem_euclid(f64::from(every)) == 0.0;
            (min + (start + step * i as f64) as f32, major)
        })
    };
    let pan = projection.viewport.pan;
    let xs = ticks(rect.left(), rect.width(), projection.rect.left(), pan.x);
    let ys = ticks(rect.top(), rect.height(), projection.rect.top(), pan.y);
    if matches!(pattern, BackgroundPattern::Lines { .. }) {
        for (x, major) in xs {
            painter.vline(x, rect.y_range(), ink(major));
        }
        for (y, major) in ys {
            painter.hline(rect.x_range(), y, ink(major));
        }
        return;
    }
    for (x, mx) in xs {
        for (y, my) in ys.clone() {
            let point = pos2(x, y);
            let stroke = ink(mx && my);
            if let BackgroundPattern::Cross { arm_length, .. } = pattern {
                for axis in [Vec2::X, Vec2::Y] {
                    painter.line_segment(
                        [point - axis * arm_length, point + axis * arm_length],
                        stroke,
                    );
                }
            } else {
                painter.circle_filled(point, stroke.width, stroke.color);
            }
        }
    }
}

fn paint_vignette(painter: &Painter, rect: Rect, vignette: BackgroundVignette) {
    let extent = vignette.extent_ratio.clamp(0.0, 0.5);
    let strength = finite_opacity(vignette.strength, 0.0);
    if !extent.is_finite() || extent == 0.0 || strength == 0.0 {
        return;
    }
    let inner = rect.shrink2(rect.size() * extent);
    let mut mesh = egui::Mesh::default();
    let edge = vignette.color.gamma_multiply(strength);
    for (r, color) in [(rect, edge), (inner, Color32::TRANSPARENT)] {
        for corner in [
            r.left_top(),
            r.right_top(),
            r.right_bottom(),
            r.left_bottom(),
        ] {
            mesh.colored_vertex(corner, color);
        }
    }
    for i in 0..4 {
        let next = (i + 1) % 4;
        mesh.add_triangle(i, next, i + 4);
        mesh.add_triangle(i + 4, next, next + 4);
    }
    painter.add(Shape::mesh(mesh));
}

pub(crate) struct EdgePainter {
    pub projection: Projection,
    pub clip: Rect,
    pub appearance: CanvasAppearance,
    pub time: f64,
    pub reduce_motion: bool,
}

const MAX_STROKE_WIDTH_PX: f32 = 256.0;

fn stroke_width(width: Option<f32>) -> Option<f32> {
    width
        .filter(|w| w.is_finite() && *w > 0.0)
        .map(|w| w.min(MAX_STROKE_WIDTH_PX))
}

impl EdgePainter {
    pub fn edges<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        view: &CanvasView,
        plan: &EdgePaintPlan,
        presentation: &InteractionPresentation,
        callbacks: &mut FlowCanvasCallbacks<'_, S>,
    ) -> (Vec<Shape>, bool) {
        let mut shapes = Vec::new();
        let mut animated = false;
        let theme = self.appearance.theme;
        let default_width = stroke_width(Some(self.appearance.edge_width)).unwrap_or(2.0);
        let mut resolve = |target, default_color, dashed: bool| {
            let style = callbacks
                .edge_style
                .as_mut()
                .map_or_else(EdgeStyle::default, |resolve| resolve(source, target));
            let start = style.color.unwrap_or(default_color);
            let width = stroke_width(style.width).unwrap_or(default_width);
            Ink {
                style,
                start,
                end: style.target_color.unwrap_or(start),
                width,
                end_width: stroke_width(style.end_width).unwrap_or(width),
                dash: style
                    .dash
                    .unwrap_or((dashed || style.animated).then_some((8.0, 5.0))),
                halo: style.halo.flatten(),
                marker_color: style.marker_color,
                markers: [EdgeMarkerKind::None; 2],
                target_backoff: 0.0,
            }
        };
        // Reserve the back layer so even stateful resolvers run only once per branch.
        shapes.resize(plan.fork_trunks.len(), Shape::Noop);
        for item in &plan.summary_brackets {
            let target = EdgeStyleTarget::SummaryBracket {
                summary_node: item.summary_node,
                parent: item.parent,
                branch_depth: item.branch_depth,
                root_branch: item.root_branch,
                selected: item.selected,
                hovered: item.hovered,
                emphasis: item.emphasis,
            };
            let mut ink = resolve(target, theme.structural, false);
            ink.apply_state(
                &self.appearance,
                item.selected,
                item.hovered,
                item.emphasis,
                None,
            );
            animated |= self.path(&mut shapes, &item.path, ink);
        }
        let mut wings = FxHashMap::default();
        for item in plan.resting_edges.iter().chain(&plan.elevated_edges) {
            let Some(path) = item.path.path(view) else {
                continue;
            };
            let cut = match item.view_edge {
                ViewEdgeId::Authored(id) => presentation.cut_edges.contains(&id),
                ViewEdgeId::Structural(child) => {
                    presentation.cut_structural_branches.contains(&child)
                }
            };
            let splice = presentation.drop_preview.is_some_and(|drop| {
                matches!(drop.intent, DropIntent::SpliceEdge { edge, .. }
                    if item.view_edge == ViewEdgeId::Authored(edge))
            });
            let target = EdgeStyleTarget::Edge {
                view_edge: item.view_edge,
                source: item.source,
                target: item.target,
                effective_source: item.effective_source,
                effective_target: item.effective_target,
                branch_depth: item.branch_depth,
                root_branch: item.root_branch,
                kind: item.kind,
                proxied: item.proxied,
                marked_for_cut: cut,
                splice_target: splice,
                selected: item.selected,
                hovered: item.hovered,
                emphasis: item.emphasis,
            };
            let default = if item.proxied {
                theme.proxied
            } else {
                match item.kind {
                    EdgeKind::Structural => theme.structural,
                    EdgeKind::Reference => theme.reference,
                    _ => theme.flow,
                }
            };
            let mut ink = resolve(
                target,
                default,
                item.proxied || item.kind == EdgeKind::Reference,
            );
            ink.markers = [item.source_marker, item.target_marker];
            ink.target_backoff = item.target_marker_backoff_px;
            if item.has_fork_trunk {
                let stroke = wings
                    .entry((item.effective_source, item.source_side))
                    .or_insert(Some(Stroke::new(ink.width, ink.start)));
                if let Some(shared) = stroke {
                    if shared.color == ink.start {
                        shared.width = shared.width.min(ink.width);
                    } else {
                        *stroke = None;
                    }
                }
            }
            let preview = if cut {
                Some(theme.cut)
            } else if splice {
                Some(theme.valid)
            } else {
                None
            };
            ink.apply_state(
                &self.appearance,
                item.selected,
                item.hovered,
                item.emphasis,
                preview,
            );
            animated |= self.path(&mut shapes, path, ink);
        }
        for (slot, trunk) in shapes.iter_mut().zip(&plan.fork_trunks) {
            let stroke = wings
                .get(&(trunk.parent, trunk.side))
                .copied()
                .flatten()
                .unwrap_or_else(|| Stroke::new(default_width, theme.structural));
            if let (Some(a), Some(b)) = (
                self.projection.canvas(trunk.start),
                self.projection.canvas(trunk.end),
            ) && let Some((start, end)) = clip_segment(a, b, self.clip.expand(stroke.width + 1.))
                && end > start
            {
                *slot = ribbon::trunk(a.lerp(b, start), a.lerp(b, end), stroke);
            }
        }
        (shapes, animated)
    }

    pub fn wire<S: GraphSource + ?Sized>(
        &self,
        painter: &Painter,
        source: &S,
        presentation: &InteractionPresentation,
        callbacks: &mut FlowCanvasCallbacks<'_, S>,
    ) -> bool {
        let Some(wire) = presentation.connection_preview.as_ref() else {
            return false;
        };
        let Some(path) = wire.path.as_ref() else {
            return false;
        };
        let theme = self.appearance.theme;
        let target = EdgeStyleTarget::Wire {
            from_port: wire.from.anchor.port_id(),
            target_port: wire
                .target
                .as_ref()
                .and_then(|(end, _)| end.anchor.port_id()),
            kind: wire.kind,
        };
        let style = callbacks
            .edge_style
            .as_mut()
            .map_or_else(EdgeStyle::default, |resolve| resolve(source, target));
        let valid = wire
            .target
            .as_ref()
            .map(|(_, decision)| decision.is_allowed());
        let color = match valid {
            Some(true) => theme.valid,
            Some(false) => theme.invalid,
            None => style.color.unwrap_or(theme.accent),
        };
        let mut shapes = Vec::new();
        let width = stroke_width(style.width).unwrap_or(2.0);
        let animated = self.path(
            &mut shapes,
            path,
            Ink {
                style,
                halo: style.halo.flatten(),
                marker_color: style.marker_color,
                end_width: stroke_width(style.end_width).unwrap_or(width),
                width,
                start: color,
                end: if valid.is_some() {
                    color
                } else {
                    style.target_color.unwrap_or(color)
                },
                dash: style.dash.unwrap_or(Some((6.0, 4.0))),
                markers: [EdgeMarkerKind::None; 2],
                target_backoff: 0.0,
            },
        );
        painter.extend(shapes);
        animated
    }

    /// Paints the stroke and markers, returning whether the visible shaft needs another frame.
    fn path(&self, shapes: &mut Vec<Shape>, path: &EdgePath, mut ink: Ink) -> bool {
        if !ink.width.is_finite()
            || !ink.end_width.is_finite()
            || ink.width.max(ink.end_width) <= 0.0
        {
            return false;
        }
        ink.width = ink.width.min(MAX_STROKE_WIDTH_PX);
        ink.end_width = ink.end_width.min(MAX_STROKE_WIDTH_PX);
        let Some(options) = EdgeFlattenOptions::new(0.1).for_zoom(self.projection.viewport.zoom)
        else {
            return false;
        };
        let Ok(path) = flatten_edge_path(path, options) else {
            return false;
        };
        let segments: Vec<_> = path
            .segments
            .iter()
            .filter_map(|segment| {
                let from = self.projection.canvas(segment.from)?;
                let to = self.projection.canvas(segment.to)?;
                let length = from.distance(to);
                (length > 0.001 && length.is_finite()).then_some((from, to, length))
            })
            .collect();
        let total: f32 = segments.iter().map(|segment| segment.2).sum();
        let start = ink.style.source_backoff_px.max(0.0);
        let target_backoff = ink.style.target_backoff_px.max(0.0) + ink.target_backoff.max(0.0);
        let end = total - target_backoff;
        if !total.is_finite() || start >= end {
            return false;
        }
        ink.dash = ink
            .dash
            .filter(|(on, off)| (on + off).is_finite() && *on >= 1.0 && *off >= 1.0);
        let moving = ink.dash.is_some()
            && ink.style.animated
            && !self.reduce_motion
            && ink.style.speed.is_finite()
            && ink.style.speed != 0.0;
        let phase = if moving {
            self.time * f64::from(ink.style.speed)
        } else {
            0.0
        };
        let has_visible_geometry =
            ribbon::paint(shapes, self.clip, &segments, &ink, start, end, phase);
        let animated = moving && has_visible_geometry;
        let scale = ink.style.marker_scale.unwrap_or(1.0);
        if !scale.is_finite() || scale <= 0.0 {
            return animated;
        }
        for (index, mut remaining, color, kind) in [
            (0, start, ink.start, ink.style.source_marker),
            (1, target_backoff, ink.end, ink.style.target_marker),
        ] {
            let kind = kind.unwrap_or(ink.markers[index]);
            if kind == EdgeMarkerKind::None {
                continue;
            }
            // Walk across short flattened segments to find the trimmed endpoint tangent.
            for i in 0..segments.len() {
                let (a, b, len) = segments[if index == 0 {
                    i
                } else {
                    segments.len() - 1 - i
                }];
                if remaining <= len {
                    let (tip, inside) = if index == 0 { (a, b) } else { (b, a) };
                    marker(
                        shapes,
                        self.clip,
                        kind,
                        tip.lerp(inside, remaining / len),
                        tip - inside,
                        ink.marker_color.unwrap_or(color),
                        scale,
                    );
                    break;
                }
                remaining -= len;
            }
        }
        animated
    }
}

struct Ink {
    style: EdgeStyle,
    halo: Option<EdgeHalo>,
    marker_color: Option<Color32>,
    end_width: f32,
    width: f32,
    start: Color32,
    end: Color32,
    dash: Option<(f32, f32)>,
    markers: [EdgeMarkerKind; 2],
    target_backoff: f32,
}

impl Ink {
    fn apply_state(
        &mut self,
        appearance: &CanvasAppearance,
        selected: bool,
        hovered: bool,
        emphasis: NodeEmphasis,
        preview: Option<Color32>,
    ) {
        let accent = appearance.theme.accent;
        if (selected || hovered) && self.style.halo.is_none() {
            self.halo = Some(EdgeHalo::new(accent.gamma_multiply(0.32), 4.0));
        }
        if let Some(color) = preview {
            self.start = color;
            self.end = color;
            self.width += 2.0;
            self.end_width += 2.0;
        } else if selected || hovered {
            self.start = blend(self.start, accent, 0.55);
            self.end = blend(self.end, accent, 0.55);
            let extra_width = if selected { 1.5 } else { 0.8 };
            self.width += extra_width;
            self.end_width += extra_width;
        } else if emphasis == NodeEmphasis::Dimmed {
            let opacity = finite_opacity(
                appearance.chrome.dimmed_edge_opacity,
                crate::CanvasChromeStyle::default().dimmed_edge_opacity,
            );
            self.start = self.start.gamma_multiply(opacity);
            self.end = self.end.gamma_multiply(opacity);
            if let Some(halo) = &mut self.halo {
                halo.color = halo.color.gamma_multiply(opacity);
            }
            self.marker_color = self.marker_color.map(|color| color.gamma_multiply(opacity));
        }
    }
}

fn blend(a: Color32, b: Color32, t: f32) -> Color32 {
    if a == b {
        return a;
    }
    let a = egui::Rgba::from(a);
    let b = egui::Rgba::from(b);
    (a * (1.0 - t) + b * t).into()
}

fn clip_segment(from: Pos2, to: Pos2, rect: Rect) -> Option<(f32, f32)> {
    let delta = to - from;
    let mut lo: f32 = 0.0;
    let mut hi: f32 = 1.0;
    for (p, q) in [
        (-delta.x, from.x - rect.left()),
        (delta.x, rect.right() - from.x),
        (-delta.y, from.y - rect.top()),
        (delta.y, rect.bottom() - from.y),
    ] {
        if p < 0.0 {
            lo = lo.max(q / p);
        } else if p > 0.0 {
            hi = hi.min(q / p);
        } else if q < 0.0 {
            return None;
        }
    }
    (lo <= hi).then_some((lo, hi))
}

fn marker(
    shapes: &mut Vec<Shape>,
    clip: Rect,
    kind: EdgeMarkerKind,
    tip: Pos2,
    direction: Vec2,
    color: Color32,
    scale: f32,
) {
    if kind == EdgeMarkerKind::None || !clip.expand(17.0 * scale).contains(tip) {
        return;
    }
    let unit = direction.normalized() * scale;
    let back = tip - unit * 9.0;
    let wing = vec2(-unit.y, unit.x) * 4.0;
    let shape = match kind {
        EdgeMarkerKind::Arrow => Shape::line(
            vec![back + wing, tip, back - wing],
            Stroke::new(1.6 * scale, color),
        ),
        EdgeMarkerKind::ArrowClosed => {
            Shape::convex_polygon(vec![tip, back + wing, back - wing], color, Stroke::NONE)
        }
        EdgeMarkerKind::Circle => Shape::circle_filled(tip - unit * 3.5, 3.5 * scale, color),
        EdgeMarkerKind::Diamond => Shape::convex_polygon(
            vec![tip, back + wing, back - unit * 7.0, back - wing],
            color,
            Stroke::NONE,
        ),
        _ => return,
    };
    shapes.push(shape);
}

pub(crate) fn interaction(
    painter: &Painter,
    projection: Projection,
    appearance: CanvasAppearance,
    frame: &FramePlan,
    hovered: HitTarget,
    connection: ConnectionPolicy,
) {
    let presentation = &frame.presentation;
    let theme = appearance.theme;
    let chrome = appearance.chrome;
    let scale = |target| {
        if hovered == target {
            chrome.handle_hover_scale.max(0.0)
        } else {
            1.0
        }
    };
    let accent = Stroke::new(1.0, theme.accent);
    for guide in &presentation.alignment_guides {
        let rect = painter.clip_rect();
        if let Some(point) = projection.canvas(CanvasPoint::new(guide.coordinate, guide.coordinate))
        {
            match guide.axis {
                AlignmentAxis::Vertical => {
                    painter.vline(point.x, rect.y_range(), accent);
                }
                AlignmentAxis::Horizontal => {
                    painter.hline(rect.x_range(), point.y, accent);
                }
                _ => {}
            }
        }
    }
    if let Some(world) = presentation.marquee_rect
        && let Some(rect) = project_rect(projection, world)
    {
        painter.rect(
            rect,
            chrome.marquee_corner_radius,
            theme.accent.gamma_multiply(0.15),
            Stroke::new(chrome.marquee_border_width, theme.accent),
            StrokeKind::Inside,
        );
    }
    let lasso: Vec<_> = presentation
        .lasso_polygon
        .iter()
        .filter_map(|&point| projection.canvas(point))
        .collect();
    if lasso.len() > 2 {
        painter.add(Shape::closed_line(lasso, accent));
    }
    let knife: Vec<_> = presentation
        .cut_polyline
        .iter()
        .filter_map(|&point| projection.canvas(point))
        .collect();
    if knife.len() > 1 {
        painter.add(Shape::line(
            knife.clone(),
            Stroke::new(7.0, theme.cut.gamma_multiply(0.25)),
        ));
        painter.add(Shape::line(knife, Stroke::new(2.4, theme.cut)));
    }
    if let Some(drop) = presentation.drop_preview {
        let mut painted_side_badge = false;
        for badge in drop.side_badges_iter() {
            if let Some(rect) = project_rect(projection, badge.rect) {
                let border_color = if badge.active {
                    theme.valid
                } else {
                    theme.valid.gamma_multiply(0.55)
                };
                let fill_color = if badge.active {
                    theme.valid.gamma_multiply(0.16)
                } else {
                    theme.surface.gamma_multiply(0.90)
                };
                painter.rect(
                    rect,
                    chrome.drop_side_badge_corner_radius,
                    fill_color,
                    Stroke::new(if badge.active { 1.8 } else { 1.2 }, border_color),
                    StrokeKind::Inside,
                );
                painter.text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    "+ Child",
                    FontId::proportional(12.0),
                    border_color,
                );
                painted_side_badge = true;
            }
        }
        match drop.intent {
            DropIntent::InsertSibling {
                indicator_start,
                indicator_end,
                ..
            } => {
                if let (Some(a), Some(b)) = (
                    projection.canvas(indicator_start),
                    projection.canvas(indicator_end),
                ) {
                    // The core supplies oriented endpoints, including vertical sibling bands.
                    painter.line_segment([a, b], Stroke::new(3.0, theme.valid));
                    for end in [a, b] {
                        painter.circle_filled(end, 3.5, theme.valid);
                    }
                }
            }
            DropIntent::DetachBranch { pos } => {
                if let Some(point) = projection.canvas(pos) {
                    painter.circle_stroke(point, 8.0, Stroke::new(2.0, theme.accent));
                    let card = frame
                        .foreground_nodes
                        .iter()
                        .chain(&frame.backdrop_nodes)
                        .filter(|item| presentation.drag_roots.contains(&item.id))
                        .map(|item| projection.screen_rect(item.screen_rect()))
                        .find(|rect| rect.contains(point))
                        .unwrap_or_else(|| Rect::from_center_size(point, Vec2::splat(16.0)));
                    let y = if card.top() - projection.rect.top() >= 32.0 {
                        card.top() - 18.0
                    } else {
                        card.bottom() + 18.0
                    };
                    let badge = crate::canvas::clamp_overlay(
                        Rect::from_center_size(pos2(point.x, y), vec2(66.0, 22.0)),
                        projection.rect,
                        4.0,
                    );
                    painter.rect(
                        badge,
                        chrome.drop_side_badge_corner_radius,
                        theme.surface,
                        Stroke::new(1.5, theme.accent),
                        StrokeKind::Inside,
                    );
                    painter.text(
                        badge.center(),
                        Align2::CENTER_CENTER,
                        "Detach",
                        FontId::proportional(12.0),
                        theme.text,
                    );
                }
            }
            DropIntent::SpliceEdge { canvas_pos, .. } => {
                if let Some(point) = projection.canvas(canvas_pos) {
                    painter.circle(point, 7.0, theme.surface, Stroke::new(2.0, theme.valid));
                }
            }
            DropIntent::AsChild { side, .. } => {
                if let Some(rect) = drop
                    .target_rect
                    .and_then(|rect| project_rect(projection, rect))
                {
                    painter.rect(
                        rect.expand(3.0),
                        chrome.drop_ring_corner_radius,
                        theme.valid.gamma_multiply(0.12),
                        Stroke::new(chrome.drop_ring_border_width, theme.valid),
                        StrokeKind::Inside,
                    );
                    if drop.badge_rect.is_none() && !painted_side_badge {
                        let (ax, sx) = match side {
                            jellyflow::BranchSide::Left => (rect.left(), rect.left() - 22.0),
                            _ => (rect.right(), rect.right() + 22.0),
                        };
                        let cy = rect.center().y;
                        painter.line_segment(
                            [pos2(ax, cy), pos2(sx, cy)],
                            Stroke::new(2.5, theme.valid),
                        );
                        painter.circle_filled(pos2(sx, cy), 4.5, theme.valid);
                    }
                }
                if !painted_side_badge
                    && let Some(rect) = drop
                        .badge_rect
                        .and_then(|rect| project_rect(projection, rect))
                {
                    painter.rect(
                        rect,
                        chrome.drop_side_badge_corner_radius,
                        theme.surface,
                        Stroke::new(1.5, theme.valid),
                        StrokeKind::Inside,
                    );
                    painter.text(
                        rect.center(),
                        Align2::CENTER_CENTER,
                        "+ Child",
                        FontId::proportional(12.0),
                        theme.valid,
                    );
                }
            }
            DropIntent::MergeInto { .. } => {
                if let Some(rect) = drop
                    .target_rect
                    .and_then(|rect| project_rect(projection, rect))
                {
                    let merge_col = theme.invalid;
                    painter.rect(
                        rect.expand(2.0),
                        chrome.drop_merge_corner_radius,
                        merge_col.gamma_multiply(0.18),
                        Stroke::new(2.2, merge_col),
                        StrokeKind::Inside,
                    );
                    painter.rect_stroke(
                        rect.shrink(4.0),
                        (chrome.drop_merge_corner_radius - 2.0).max(0.0),
                        Stroke::new(1.4, merge_col.gamma_multiply(0.85)),
                        StrokeKind::Inside,
                    );
                }
            }
            DropIntent::InsideContainer { .. } => {
                if let Some(rect) = drop
                    .target_rect
                    .and_then(|rect| project_rect(projection, rect))
                {
                    painter.rect(
                        rect.expand(3.0),
                        chrome.drop_container_corner_radius,
                        theme.accent.gamma_multiply(0.12),
                        Stroke::new(2.0, theme.accent),
                        StrokeKind::Inside,
                    );
                }
            }
            _ => {}
        }
    }
    if appearance.show_resize_handles {
        for handle in &frame.resize_handles {
            painter.rect(
                Rect::from_center_size(
                    projection.screen(handle.screen_pos),
                    Vec2::splat(
                        2.0 * chrome.resize_handle_radius
                            * scale(HitTarget::Resize(handle.node, handle.handle)),
                    ),
                ),
                chrome.resize_handle_corner_radius,
                theme.surface,
                Stroke::new(chrome.resize_handle_border_width, theme.accent),
                StrokeKind::Inside,
            );
        }
    }
    if appearance.show_bend_handles {
        for handle in &frame.bend_handles {
            let center = projection.screen(handle.screen_pos);
            let fill = if handle.has_custom_center {
                theme.accent
            } else {
                theme.surface
            };
            painter.circle(
                center,
                chrome.bend_handle_radius * scale(HitTarget::Bend(handle.edge)),
                fill,
                accent,
            );
        }
    }
    if appearance.show_reconnect_knobs {
        for &(child, pos) in &frame.branch_reconnect_knobs {
            painter.circle(
                projection.screen(pos),
                chrome.reconnect_knob_radius * scale(HitTarget::StructuralBranch(child)),
                theme.surface,
                accent,
            );
        }
        for knob in &frame.reconnect_knobs {
            painter.circle(
                projection.screen(knob.screen_pos),
                chrome.reconnect_knob_radius
                    * scale(HitTarget::Reconnect(knob.edge, knob.endpoint)),
                theme.surface,
                accent,
            );
        }
    }
    for handle in &frame.connect_handles {
        connect_handle(
            painter,
            projection.screen(handle.screen_pos),
            handle.radius_px,
            appearance,
            hovered == HitTarget::Connect(handle.node, handle.side),
        );
    }
    if connection.show_node_connect_handles
        && let Some(wire) = &presentation.connection_preview
        && wire.reconnecting_edge.is_none()
        && let EdgeAnchor::NodeSide { side, .. } = wire.from.anchor
        && let Some(PathCommand::MoveTo(point)) =
            wire.path.as_ref().and_then(|path| path.commands.first())
        && let Some(anchor) = projection.canvas(*point)
    {
        let direction = match side {
            HandlePosition::Top => -Vec2::Y,
            HandlePosition::Right => Vec2::X,
            HandlePosition::Bottom => Vec2::Y,
            HandlePosition::Left => -Vec2::X,
        };
        let radius = connection.node_connect_handle_radius_px.max(0.0);
        let hit_radius = connection.node_connect_handle_hit_radius_px.max(radius);
        let offset = connection
            .node_connect_handle_offset_px
            .max(hit_radius + 1.0);
        connect_handle(
            painter,
            anchor + direction * offset,
            radius,
            appearance,
            true,
        );
    }
}

fn connect_handle(
    painter: &Painter,
    center: Pos2,
    radius: f32,
    appearance: CanvasAppearance,
    hot: bool,
) {
    let theme = appearance.theme;
    let chrome = appearance.chrome;
    let (radius, fill, ink) = if hot {
        (
            radius * chrome.handle_hover_scale.max(0.0),
            theme.accent,
            theme.surface,
        )
    } else {
        (radius, theme.surface, theme.accent)
    };
    painter.circle(
        center,
        radius,
        fill,
        Stroke::new(chrome.connect_handle_border_width, theme.accent),
    );
    if !chrome.connect_handle_show_plus {
        return;
    }
    for axis in [Vec2::X, Vec2::Y] {
        let cross = axis * radius * 0.55;
        painter.line_segment([center - cross, center + cross], Stroke::new(1.0, ink));
    }
}

fn project_rect(projection: Projection, world: jellyflow::CanvasRect) -> Option<Rect> {
    Some(Rect::from_min_max(
        projection.canvas(world.origin)?,
        projection.canvas(world.checked_max()?)?,
    ))
}

pub(crate) fn minimap<S: GraphSource + ?Sized>(
    painter: &Painter,
    source: &S,
    projection: Projection,
    map: MiniMapProjection,
    scene: MiniMapScene,
    appearance: CanvasAppearance,
    callbacks: &mut FlowCanvasCallbacks<'_, S>,
) {
    let rect = projection.screen_rect(map.panel_rect);
    let panel = appearance.minimap_style;
    if let Some(shadow) = panel.shadow {
        let shadow = egui::epaint::Shadow {
            offset: [shadow.offset_x.round() as i8, shadow.offset_y.round() as i8],
            spread: shadow.spread_radius.round() as u8,
            blur: shadow.blur_radius.round() as u8,
            color: shadow.color,
        };
        painter.add(shadow.as_shape(rect, panel.corner_radius));
    }
    let painter = painter.with_clip_rect(rect);
    let theme = appearance.theme;
    painter.rect(
        rect,
        panel.corner_radius,
        theme.surface,
        Stroke::new(panel.border_width, theme.grid),
        StrokeKind::Inside,
    );
    if let Some(color) = panel.top_rim {
        let inset = panel
            .corner_radius
            .max(panel.border_width)
            .min(rect.width() * 0.5);
        painter.hline(
            rect.left() + inset..=rect.right() - inset,
            rect.top() + panel.border_width + 0.5,
            Stroke::new(1.0, color),
        );
    }
    for (from, to) in scene.edges {
        painter.line_segment(
            [projection.screen(from), projection.screen(to)],
            Stroke::new(panel.edge_width, theme.flow.gamma_multiply(0.45)),
        );
    }
    for node in scene.containers.into_iter().chain(scene.nodes) {
        let style = callbacks
            .minimap_style
            .as_mut()
            .map_or_else(crate::MiniMapNodeStyle::default, |style| {
                style(source, node)
            });
        let base = if node.selected {
            theme.accent
        } else if node.is_container {
            theme.grid
        } else {
            theme.flow
        };
        let opacity = if node.emphasis == NodeEmphasis::Dimmed {
            finite_opacity(
                appearance.chrome.dimmed_minimap_opacity,
                crate::CanvasChromeStyle::default().dimmed_minimap_opacity,
            )
        } else {
            1.0
        };
        let rect = projection.screen_rect(node.rect);
        let rect = Rect::from_center_size(rect.center(), rect.size().max(Vec2::splat(2.0)));
        let radius = if panel.node_corner_radius.is_finite() {
            panel.node_corner_radius.max(0.0)
        } else {
            0.0
        }
        .min(rect.width().min(rect.height()) * 0.5);
        painter.rect(
            rect,
            radius,
            style.fill.unwrap_or(base).gamma_multiply(opacity),
            style.border.map_or(Stroke::NONE, |color| {
                Stroke::new(0.7, color.gamma_multiply(opacity))
            }),
            StrokeKind::Inside,
        );
        if let Some(bar) = style.accent_bar
            && rect.height() >= 4.0
        {
            let inset = radius.min(rect.width() * 0.25);
            let top = if style.border.is_some() { 1.0 } else { 0.0 };
            let strip_w = (rect.width() - 2.0 * inset).max(1.0);
            let strip_h = (rect.height() * 0.25).clamp(1.5, 2.0);
            let strip = Rect::from_min_size(rect.min + vec2(inset, top), vec2(strip_w, strip_h));
            painter.rect_filled(
                strip,
                radius.min(strip_h * 0.5),
                bar.gamma_multiply(opacity),
            );
        }
    }
    painter.rect(
        projection.screen_rect(scene.viewport_rect),
        panel.viewport_corner_radius,
        theme.accent.gamma_multiply(0.10),
        Stroke::new(panel.viewport_border_width, theme.accent),
        StrokeKind::Inside,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::StrokeCap;

    #[test]
    fn grid_octaves_cross_fade_at_world_aligned_thresholds() {
        for (spacing, step, coarse) in [
            (13.9, 27.8, 0.000606414),
            (14.0, 14.0, 1.0),
            (16.0, 16.0, 324.0 / 343.0),
            (28.0, 28.0, 0.0),
            (28.1, 28.1, 0.0),
        ] {
            let [(fine_step, a), (coarse_step, b)] = grid_octaves(spacing, false, true);
            assert_eq!((fine_step, coarse_step), (step, step * 2.0));
            assert!((b - coarse).abs() < 1e-6 && (a - (1.0 - coarse)).abs() < 1e-6);
        }
        assert_eq!(grid_octaves(7.0, false, false), [(14.0, 1.0), (28.0, 0.0)]);
    }

    #[test]
    fn resolver_receives_cut_and_splice_flags_and_extreme_tapers_stay_bounded() {
        use jellyflow::{CanvasSize, DropPreview, Edge, Graph, Node};
        let mut graph: Graph = Graph::new();
        let card = |x| {
            Node::new("card", CanvasPoint::new(x, 200.), ())
                .with_fixed_size(CanvasSize::new(80., 40.))
        };
        let a = graph.add_node(card(0.));
        let b = graph.add_node(card(600.));
        let edge = graph.add_edge(Edge::between_nodes(a, b));
        let mut view = CanvasView::new();
        view.sync_graph(&graph);
        let mut presentation = InteractionPresentation::default();
        presentation.cut_edges.insert(edge);
        presentation.drop_preview = Some(DropPreview::new(
            DropIntent::SpliceEdge {
                edge,
                canvas_pos: CanvasPoint::new(300., 220.),
            },
            None,
            None,
        ));
        let plan = view.build_edge_paint_plan_for_edges(&graph, &presentation, &[edge]);
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(800., 500.));
        let painter = EdgePainter {
            projection: Projection {
                rect,
                viewport: ViewportTransform::default(),
            },
            clip: rect,
            appearance: CanvasAppearance::default(),
            time: 0.,
            reduce_motion: false,
        };
        let mut seen = Vec::new();
        let mut render = |_: &mut egui::Ui, _: &Graph, _: &mut crate::NodeRenderContext<'_>| {};
        let mut resolve = |_: &Graph, target| {
            seen.push(target);
            EdgeStyle::default().with_taper(f32::MAX, f32::MAX)
        };
        let mut callbacks = FlowCanvasCallbacks::new(&mut render);
        callbacks.edge_style = Some(&mut resolve);
        let (shapes, _) = painter.edges(&graph, &view, &plan, &presentation, &mut callbacks);
        assert!(matches!(
            seen.as_slice(),
            [EdgeStyleTarget::Edge {
                marked_for_cut: true,
                splice_target: true,
                ..
            }]
        ));
        let Some(Shape::Mesh(mesh)) = shapes.first() else {
            panic!("missing edge mesh")
        };
        assert!(!mesh.vertices.is_empty());
        assert!(mesh.vertices.iter().all(|v| v.pos.is_finite()));
        assert!(mesh.calc_bounds().height() <= MAX_STROKE_WIDTH_PX + 2.);
    }

    #[test]
    fn nearly_collinear_tapered_bends_have_finite_vertices() {
        let points = [
            pos2(0., 0.),
            pos2(50., 0.),
            pos2(50.01, 0.00001),
            pos2(90., 0.00002),
            pos2(140., 0.00002),
            pos2(160., 20.),
        ];
        let segments: Vec<_> = points
            .windows(2)
            .map(|p| (p[0], p[1], p[0].distance(p[1])))
            .collect();
        let ink = Ink {
            style: EdgeStyle::default().with_taper(20., 1.),
            halo: None,
            marker_color: None,
            width: 20.,
            end_width: 1.,
            start: Color32::RED,
            end: Color32::BLUE,
            dash: None,
            markers: [EdgeMarkerKind::None; 2],
            target_backoff: 0.,
        };
        let mut shapes = Vec::new();
        let length = segments.iter().map(|s| s.2).sum();
        assert!(ribbon::paint(
            &mut shapes,
            Rect::EVERYTHING,
            &segments,
            &ink,
            0.,
            length,
            0.
        ));
        let [Shape::Mesh(mesh)] = shapes.as_slice() else {
            panic!("missing ribbon")
        };
        assert!(!mesh.vertices.is_empty());
        assert!(
            mesh.vertices
                .iter()
                .all(|v| v.pos.is_finite() && v.pos.x.abs() < 200. && v.pos.y.abs() < 40.)
        );
    }

    #[test]
    fn foldback_rounds_the_tip_at_the_same_gradient_and_taper_stop() {
        let ink = Ink {
            style: EdgeStyle::default().with_line_cap(StrokeCap::Butt),
            halo: None,
            marker_color: None,
            width: 10.0,
            end_width: 2.0,
            start: Color32::RED,
            end: Color32::BLUE,
            dash: None,
            markers: [EdgeMarkerKind::None; 2],
            target_backoff: 0.0,
        };
        let a = pos2(10.0, 20.0);
        let b = pos2(60.0, 20.0);
        let mut shapes = Vec::new();
        assert!(ribbon::paint(
            &mut shapes,
            Rect::EVERYTHING,
            &[(a, b, 50.0), (b, a, 50.0)],
            &ink,
            0.0,
            100.0,
            0.0
        ));
        let [Shape::Mesh(mesh)] = shapes.as_slice() else {
            panic!("missing ribbon")
        };
        let joint = blend(ink.start, ink.end, 0.5);
        let tip: Vec<_> = mesh
            .vertices
            .iter()
            .filter(|v| v.color == joint && v.pos.x >= b.x)
            .collect();
        assert!(tip.len() > 4);
        for vertex in tip {
            let radius = vertex.pos.distance(b);
            assert!(radius == 0. || (radius - 3.).abs() < 0.001);
        }
        assert!((63.5..=63.651).contains(&mesh.calc_bounds().right()));
    }
}
