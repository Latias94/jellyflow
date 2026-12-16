use egui::{
    Align2, Color32, FontId, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2, pos2, vec2,
};
use jellyflow::{
    AlignmentAxis, CanvasPoint, CanvasView, ConnectionPolicy, DropIntent, EdgeAnchor,
    EdgeFlattenOptions, EdgeKind, EdgeMarkerKind, EdgePaintPlan, EdgePath, FramePlan, GraphSource,
    HandlePosition, HitTarget, InteractionPresentation, MiniMapProjection, MiniMapScene,
    NodeEmphasis, PathCommand, ViewPoint, ViewRect, ViewSize, ViewportTransform, flatten_edge_path,
};

use crate::{
    CanvasAppearance, CanvasTheme, EdgeStyle, EdgeStyleTarget, FlowCanvasCallbacks, GridStyle,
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
    let mut step = appearance.grid_spacing * projection.viewport.zoom;
    let Some(origin) = projection.canvas(CanvasPoint::default()) else {
        return;
    };
    if appearance.grid == GridStyle::None || !step.is_finite() || step <= 0.0 {
        return;
    }
    if step < 12.0 {
        step *= (12.0 / step).ceil();
    }
    let start = rect.min
        + vec2(
            (origin.x - rect.min.x).rem_euclid(step),
            (origin.y - rect.min.y).rem_euclid(step),
        );
    let stroke = Stroke::new(1.0, appearance.theme.grid);
    let xs = ((rect.right() - start.x) / step).floor() as i32;
    let ys = ((rect.bottom() - start.y) / step).floor() as i32;
    if appearance.grid == GridStyle::Lines {
        for i in 0..=xs {
            painter.vline(start.x + i as f32 * step, rect.y_range(), stroke);
        }
        for j in 0..=ys {
            painter.hline(rect.x_range(), start.y + j as f32 * step, stroke);
        }
        return;
    }
    for i in 0..=xs {
        for j in 0..=ys {
            let point = start + vec2(i as f32 * step, j as f32 * step);
            if appearance.grid == GridStyle::Cross {
                for axis in [Vec2::X, Vec2::Y] {
                    painter.line_segment([point - axis * 2.0, point + axis * 2.0], stroke);
                }
            } else {
                painter.circle_filled(point, 1.0, stroke.color);
            }
        }
    }
}

pub(crate) struct EdgePainter {
    pub projection: Projection,
    pub clip: Rect,
    pub appearance: CanvasAppearance,
    pub time: f64,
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
        for item in plan.resting_edges.iter().chain(&plan.elevated_edges) {
            let Some(path) = item.path.path(view) else {
                continue;
            };
            let target = EdgeStyleTarget::Edge {
                id: item.edge,
                kind: item.kind,
                proxied: item.proxied,
                selected: item.selected,
                hovered: item.hovered,
                emphasis: item.emphasis,
            };
            let style = callbacks
                .edge_style
                .as_mut()
                .map_or_else(EdgeStyle::default, |resolve| resolve(source, target));
            let default = if item.proxied {
                theme.proxied
            } else {
                match item.kind {
                    EdgeKind::Structural => theme.structural,
                    EdgeKind::Reference => theme.reference,
                    _ => theme.flow,
                }
            };
            let mut start = style.color.unwrap_or(default);
            let mut end = style.target_color.unwrap_or(start);
            let mut width = style.width.unwrap_or(self.appearance.edge_width);
            if presentation.cut_edges.contains(&item.edge) {
                start = theme.cut;
                end = start;
                width += 2.0;
            } else if presentation.drop_preview.is_some_and(|drop| matches!(drop.intent, DropIntent::SpliceEdge { edge, .. } if edge == item.edge)) {
                start = theme.valid;
                end = start;
                width += 2.0;
            } else if item.selected || item.hovered {
                start = blend(start, theme.accent, 0.55);
                end = blend(end, theme.accent, 0.55);
                width += if item.selected { 1.5 } else { 0.8 };
            } else if item.emphasis == NodeEmphasis::Dimmed {
                start = start.gamma_multiply(0.27);
                end = end.gamma_multiply(0.27);
            }
            let dashed = item.proxied || item.kind == EdgeKind::Reference || style.animated;
            let ink = Ink {
                width,
                start,
                end,
                dash: style.dash.unwrap_or(dashed.then_some((8.0, 5.0))),
                phase: if style.animated {
                    self.time * f64::from(style.speed)
                } else {
                    0.0
                },
                markers: [item.source_marker, item.target_marker],
                target_backoff: item.target_marker_backoff_px,
            };
            animated |= self.path(&mut shapes, path, ink) && style.animated;
        }
        (shapes, animated)
    }

    pub fn wire<S: GraphSource + ?Sized>(
        &self,
        painter: &Painter,
        source: &S,
        presentation: &InteractionPresentation,
        callbacks: &mut FlowCanvasCallbacks<'_, S>,
    ) {
        let Some(wire) = presentation.connection_preview.as_ref() else {
            return;
        };
        let Some(path) = wire.path.as_ref() else {
            return;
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
        self.path(
            &mut shapes,
            path,
            Ink {
                width: style.width.unwrap_or(2.0),
                start: color,
                end: if valid.is_some() {
                    color
                } else {
                    style.target_color.unwrap_or(color)
                },
                dash: style.dash.unwrap_or(Some((6.0, 4.0))),
                phase: 0.0,
                markers: [EdgeMarkerKind::None; 2],
                target_backoff: 0.0,
            },
        );
        painter.extend(shapes);
    }

    fn path(&self, shapes: &mut Vec<Shape>, path: &EdgePath, ink: Ink) -> bool {
        if !ink.width.is_finite() || ink.width <= 0.0 {
            return false;
        }
        let Some(options) = EdgeFlattenOptions::new(0.65).for_zoom(self.projection.viewport.zoom)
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
        let dash = ink
            .dash
            .filter(|(on, off)| on.is_finite() && off.is_finite() && *on >= 1.0 && *off >= 1.0);
        let phase = dash.map_or(0.0, |(on, off)| {
            if ink.phase.is_finite() {
                ink.phase.rem_euclid(f64::from(on + off)) as f32
            } else {
                0.0
            }
        });
        let mut distance = 0.0;
        let mut visible = false;
        for &(from, to, length) in &segments {
            let start = distance;
            distance += length;
            let Some((lo, hi)) = clip_segment(from, to, self.clip.expand(ink.width)) else {
                continue;
            };
            visible = true;
            let mut cursor = length * lo;
            let end = (length * hi).min(total - start - ink.target_backoff.max(0.0));
            let gradient = ink.start != ink.end;
            while cursor < end {
                let (draw, run) = if let Some((on, off)) = dash {
                    let progress = (start + cursor - phase).rem_euclid(on + off);
                    if progress < on {
                        (true, on - progress)
                    } else {
                        (false, on + off - progress)
                    }
                } else {
                    (true, end - cursor)
                };
                // Bound the color step even on a long straight segment.
                let run = if gradient && draw {
                    run.min((total / 48.0).max(3.0))
                } else {
                    run
                };
                let next = (cursor + run.max(0.01)).min(end);
                if next <= cursor {
                    break;
                }
                if draw {
                    let color = blend(ink.start, ink.end, (start + (cursor + next) * 0.5) / total);
                    shapes.push(Shape::line_segment(
                        [from.lerp(to, cursor / length), from.lerp(to, next / length)],
                        Stroke::new(ink.width, color),
                    ));
                }
                cursor = next;
            }
        }
        if let Some(&(start, next, _)) = segments.first() {
            visible |= marker(
                shapes,
                self.clip,
                ink.markers[0],
                start,
                start - next,
                ink.start,
            );
        }
        if let Some(&(prev, end, _)) = segments.last() {
            visible |= marker(shapes, self.clip, ink.markers[1], end, end - prev, ink.end);
        }
        visible
    }
}

struct Ink {
    width: f32,
    start: Color32,
    end: Color32,
    dash: Option<(f32, f32)>,
    phase: f64,
    markers: [EdgeMarkerKind; 2],
    target_backoff: f32,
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
) -> bool {
    if kind == EdgeMarkerKind::None || !clip.expand(12.0).contains(tip) {
        return false;
    }
    let unit = direction.normalized();
    let back = tip - unit * 9.0;
    let wing = vec2(-unit.y, unit.x) * 4.0;
    let shape = match kind {
        EdgeMarkerKind::Arrow => {
            Shape::line(vec![back + wing, tip, back - wing], Stroke::new(1.6, color))
        }
        EdgeMarkerKind::ArrowClosed => {
            Shape::convex_polygon(vec![tip, back + wing, back - wing], color, Stroke::NONE)
        }
        EdgeMarkerKind::Circle => Shape::circle_filled(tip - unit * 3.5, 3.5, color),
        EdgeMarkerKind::Diamond => Shape::convex_polygon(
            vec![tip, back + wing, back - unit * 7.0, back - wing],
            color,
            Stroke::NONE,
        ),
        _ => return false,
    };
    shapes.push(shape);
    true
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
            0,
            theme.accent.gamma_multiply(0.15),
            accent,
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
                    6,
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
                    painter.line_segment([a, b], Stroke::new(3.0, theme.valid));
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
                        5,
                        theme.valid.gamma_multiply(0.12),
                        Stroke::new(2.0, theme.valid),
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
                        6,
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
                        6,
                        merge_col.gamma_multiply(0.18),
                        Stroke::new(2.2, merge_col),
                        StrokeKind::Inside,
                    );
                    painter.rect_stroke(
                        rect.shrink(4.0),
                        4,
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
                        7,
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
                Rect::from_center_size(projection.screen(handle.screen_pos), Vec2::splat(7.0)),
                1,
                theme.surface,
                accent,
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
            painter.circle(center, 4.5, fill, accent);
        }
    }
    if appearance.show_reconnect_knobs {
        for knob in &frame.reconnect_knobs {
            painter.circle(
                projection.screen(knob.screen_pos),
                5.0,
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
            theme,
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
        connect_handle(painter, anchor + direction * offset, radius, theme, true);
    }
}

fn connect_handle(painter: &Painter, center: Pos2, radius: f32, theme: CanvasTheme, hot: bool) {
    let (radius, fill, ink) = if hot {
        (radius + 2.0, theme.accent, theme.surface)
    } else {
        (radius, theme.surface, theme.accent)
    };
    painter.circle(center, radius, fill, Stroke::new(1.25, theme.accent));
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
    let painter = painter.with_clip_rect(rect);
    let theme = appearance.theme;
    painter.rect(
        rect,
        5,
        theme.surface,
        Stroke::new(1.0, theme.grid),
        StrokeKind::Inside,
    );
    for (from, to) in scene.edges {
        painter.line_segment(
            [projection.screen(from), projection.screen(to)],
            Stroke::new(0.65, theme.flow.gamma_multiply(0.45)),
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
            0.35
        } else {
            1.0
        };
        let rect = projection.screen_rect(node.rect);
        painter.rect(
            Rect::from_center_size(rect.center(), rect.size().max(Vec2::splat(2.0))),
            1,
            style.fill.unwrap_or(base).gamma_multiply(opacity),
            style.border.map_or(Stroke::NONE, |color| {
                Stroke::new(0.7, color.gamma_multiply(opacity))
            }),
            StrokeKind::Inside,
        );
    }
    painter.rect(
        projection.screen_rect(scene.viewport_rect),
        1,
        theme.accent.gamma_multiply(0.10),
        Stroke::new(1.0, theme.accent),
        StrokeKind::Inside,
    );
}
