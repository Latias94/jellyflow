use super::*;

pub(crate) fn interaction(
    painter: &Painter,
    projection: Projection,
    appearance: CanvasAppearance,
    frame: &FramePlan,
    hovered: HitTarget,
    connection: ConnectionPolicy,
    drop_preview: impl FnOnce(),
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
    drop_preview();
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
    for handle in &frame.bend_handles {
        let center = projection.screen(handle.screen_pos);
        let radius = chrome.bend_handle_radius * scale(HitTarget::Bend(handle.edge));
        if !radius.is_finite() || radius <= 0.0 {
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
            chrome.reconnect_knob_radius * scale(HitTarget::Reconnect(knob.edge, knob.endpoint)),
            theme.surface,
            accent,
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
