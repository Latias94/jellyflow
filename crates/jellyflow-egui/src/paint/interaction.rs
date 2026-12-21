use super::*;

pub(crate) fn interaction(
    painter: &Painter,
    projection: Projection,
    appearance: CanvasAppearance,
    frame: &FramePlan,
    hovered: HitTarget,
    drop_preview: impl FnOnce(),
) {
    let presentation = &frame.presentation;
    let theme = appearance.theme;
    let chrome = appearance.chrome;
    let active_group_handle = presentation
        .group_resize
        .as_ref()
        .map(|resize| HitTarget::GroupResize(resize.handle));
    let hot = |target| hovered == target || active_group_handle == Some(target);
    let scale = |target| {
        if hot(target) {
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
    for guide in &presentation.spacing_guides {
        let tick = match guide.axis {
            AlignmentAxis::Horizontal => vec2(0.0, 3.0),
            AlignmentAxis::Vertical => vec2(3.0, 0.0),
            _ => continue,
        };
        for (start, end) in [guide.span_a, guide.span_b] {
            if let (Some(start), Some(end)) = (projection.canvas(start), projection.canvas(end)) {
                painter.line_segment([start, end], accent);
                painter.line_segment([start - tick, start + tick], accent);
                painter.line_segment([end - tick, end + tick], accent);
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
    if lasso.len() >= 3 {
        fill_lasso(painter, &lasso, theme.accent.gamma_multiply(0.12));
        painter.add(Shape::closed_line(lasso, Stroke::new(1.75, theme.accent)));
    } else if lasso.len() == 2 {
        painter.add(Shape::line(lasso, Stroke::new(1.75, theme.accent)));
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
        dashed_line(painter, &knife, Stroke::new(2.2, theme.cut), (7.0, 5.0));
        if let Some(&tip) = knife.last() {
            painter.circle_filled(tip, 4.0, theme.cut);
        }
    }
    drop_preview();
    if let Some(bounds) = frame.group_resize_bounds {
        let opacity = if presentation.group_resize.is_some() {
            0.9
        } else {
            0.6
        };
        let rect = projection.screen_rect(bounds);
        let corners = [
            rect.left_top(),
            rect.right_top(),
            rect.right_bottom(),
            rect.left_bottom(),
            rect.left_top(),
        ];
        dashed_line(
            painter,
            &corners,
            Stroke::new(1.0, theme.accent.gamma_multiply(opacity)),
            (5.0, 4.0),
        );
    }
    let resize_handle = |screen_pos, target| {
        let diameter = 2.0 * chrome.resize_handle_radius * scale(target);
        let center = projection.screen(screen_pos);
        if !center.is_finite() || !diameter.is_finite() || diameter <= 0.0 {
            return;
        }
        let fill = if active_group_handle == Some(target) {
            theme.accent
        } else {
            theme.surface
        };
        painter.rect(
            Rect::from_center_size(center, Vec2::splat(diameter)),
            chrome.resize_handle_corner_radius,
            fill,
            Stroke::new(
                chrome
                    .resize_handle_border_width
                    .max(0.0)
                    .min(diameter * 0.5),
                theme.accent,
            ),
            StrokeKind::Inside,
        );
    };
    for handle in &frame.resize_handles {
        resize_handle(
            handle.screen_pos,
            HitTarget::Resize(handle.node, handle.handle),
        );
    }
    for handle in &frame.group_resize_handles {
        resize_handle(handle.screen_pos, HitTarget::GroupResize(handle.handle));
    }
    for handle in &frame.bend_handles {
        let center = projection.screen(handle.screen_pos);
        let radius = chrome.bend_handle_radius * scale(HitTarget::Bend(handle.edge));
        if !center.is_finite() || !radius.is_finite() || radius <= 0.0 {
            continue;
        }
        painter.circle_filled(center, radius + 2.0, theme.surface);
        let fill = if handle.has_custom_center {
            theme.accent
        } else {
            theme.surface
        };
        let border = 1.5_f32.min(radius);
        painter.circle(
            center,
            radius - border * 0.5,
            fill,
            Stroke::new(border, theme.accent),
        );
    }
    let reconnect_knob = |pos, target| {
        let center = projection.screen(pos);
        let radius = chrome.reconnect_knob_radius * scale(target);
        if center.is_finite() && radius.is_finite() && radius > 0.0 {
            painter.circle(center, radius, theme.surface, accent);
        }
    };
    for &(child, pos) in &frame.branch_reconnect_knobs {
        reconnect_knob(pos, HitTarget::StructuralBranch(child));
    }
    for knob in &frame.reconnect_knobs {
        reconnect_knob(
            knob.screen_pos,
            HitTarget::Reconnect(knob.edge, knob.endpoint),
        );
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
    if let Some(handle) = frame.active_connect_handle {
        connect_handle(
            painter,
            projection.screen(handle.screen_pos),
            handle.radius_px,
            appearance,
            true,
        );
    }
}

fn dashed_line(painter: &Painter, points: &[Pos2], stroke: Stroke, dash: (f32, f32)) {
    let segments: Vec<_> = points
        .windows(2)
        .map(|pair| stroke_segment(pair[0], pair[1]))
        .collect();
    walk_visible_stroke_runs(
        &segments,
        0.0..f64::INFINITY,
        screen_clip(painter.clip_rect().expand(stroke.width)),
        &[],
        Some(dash),
        0.0,
        MAX_VISIBLE_DASHES,
        |run| {
            let points = run.iter().map(|s| pos2(s.point.x, s.point.y)).collect();
            painter.add(Shape::line(points, stroke));
        },
    );
}

fn fill_lasso(painter: &Painter, points: &[Pos2], color: Color32) {
    let bounds = Rect::from_points(points).intersect(painter.clip_rect());
    if !bounds.is_finite() || !bounds.is_positive() {
        return;
    }
    // Even-odd fill handles concave and self-intersecting gestures. Bound the work to the clip.
    let rows = (bounds.height() * painter.pixels_per_point())
        .ceil()
        .clamp(1.0, 1024.0) as usize;
    let edges = points
        .iter()
        .copied()
        .zip(points.iter().copied().cycle().skip(1));
    let mut mesh = egui::Mesh::default();
    let mut crossings = Vec::new();
    for row in 0..rows {
        let top = egui::lerp(bounds.y_range(), row as f32 / rows as f32);
        let bottom = egui::lerp(bounds.y_range(), (row + 1) as f32 / rows as f32);
        let y = top.midpoint(bottom);
        crossings.clear();
        for (a, b) in edges.clone() {
            if (a.y > y) != (b.y > y) {
                let t = (f64::from(y) - f64::from(a.y)) / (f64::from(b.y) - f64::from(a.y));
                crossings.push(egui::lerp(f64::from(a.x)..=f64::from(b.x), t) as f32);
            }
        }
        crossings.sort_unstable_by(f32::total_cmp);
        for &[left, right] in crossings.as_chunks::<2>().0 {
            let left = left.max(bounds.left());
            let right = right.min(bounds.right());
            if right > left {
                mesh.add_colored_rect(
                    Rect::from_min_max(pos2(left, top), pos2(right, bottom)),
                    color,
                );
            }
        }
    }
    if !mesh.is_empty() {
        painter.add(Shape::mesh(mesh));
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
    if !center.is_finite() || !radius.is_finite() || radius <= 0.0 {
        return;
    }
    painter.circle(
        center,
        radius,
        fill,
        Stroke::new(
            chrome.connect_handle_border_width.max(0.0).min(radius),
            theme.accent,
        ),
    );
    if !chrome.connect_handle_show_plus {
        return;
    }
    for axis in [Vec2::X, Vec2::Y] {
        let cross = axis * radius * 0.55;
        painter.line_segment([center - cross, center + cross], Stroke::new(1.0, ink));
    }
}
