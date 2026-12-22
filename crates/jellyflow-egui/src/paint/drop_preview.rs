use super::*;

pub(crate) fn paint<T: GraphSource + ?Sized>(
    painter: &Painter,
    projection: Projection,
    appearance: CanvasAppearance,
    frame: &FramePlan,
    source: &T,
    label_rect: Option<Rect>,
    callbacks: &mut FlowCanvasCallbacks<'_, T>,
) {
    let presentation = &frame.presentation;
    let theme = appearance.theme;
    let chrome = appearance.chrome;
    if let Some(drop) = presentation.drop_preview {
        let mut faded = painter.clone();
        faded.multiply_opacity(frame.drop_preview_opacity);
        let painter = &faded;
        if let Some(custom) = callbacks.drop_preview_painter.as_mut()
            && custom(
                painter,
                source,
                crate::DropPreviewContext {
                    preview: drop,
                    viewport: frame.viewport,
                    rect: projection.rect,
                    label_rect,
                },
            )
        {
            return;
        }
        if let Some(rect) = label_rect {
            painter.rect(
                rect.expand(2.),
                rect.height() * 0.5,
                theme.accent.gamma_multiply(0.12),
                Stroke::new(2., theme.accent),
                StrokeKind::Inside,
            );
        }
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
                    appearance.drop_preview_labels.child,
                    FontId::proportional(12.0),
                    border_color,
                );
                painted_side_badge = true;
            }
        }
        match drop.intent {
            DropIntent::Canvas { pos } => {
                if let Some(point) = projection.canvas(pos) {
                    painter.circle(
                        point,
                        6.0,
                        theme.valid.gamma_multiply(0.16),
                        Stroke::new(1.5, theme.valid),
                    );
                }
            }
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
                    let badge = projection.clamp_to_canvas(
                        Rect::from_center_size(pos2(point.x, y), vec2(66.0, 22.0)),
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
                        appearance.drop_preview_labels.detach,
                        FontId::proportional(12.0),
                        theme.text,
                    );
                }
            }
            DropIntent::AttachToEdge { position, .. } => {
                if let Some(point) = label_rect
                    .map(|r| r.right_top())
                    .or_else(|| projection.canvas(position))
                {
                    let center = projection
                        .clamp_to_canvas(Rect::from_center_size(point, Vec2::splat(20.)), 1.)
                        .center();
                    painter.circle(center, 9., theme.accent, Stroke::new(1.5, theme.surface));
                    // Two linked rings distinguish attachment from inserting a node.
                    for offset in [-2.25, 2.25] {
                        painter.circle_stroke(
                            center + vec2(offset, -offset),
                            3.75,
                            Stroke::new(1.6, theme.background),
                        );
                    }
                }
            }
            DropIntent::SpliceEdge { canvas_pos, .. } => {
                if let Some(point) = projection.canvas(canvas_pos) {
                    painter.circle(point, 7.0, theme.surface, Stroke::new(2.0, theme.valid));
                    for delta in [Vec2::X, Vec2::Y] {
                        painter.line_segment(
                            [point - delta * 3., point + delta * 3.],
                            Stroke::new(1.5, theme.valid),
                        );
                    }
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
                            jellyflow::BranchSide::Left => {
                                (rect.left(), rect.left() - DEFAULT_AS_CHILD_STUB_PX)
                            }
                            _ => (rect.right(), rect.right() + DEFAULT_AS_CHILD_STUB_PX),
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
                        appearance.drop_preview_labels.child,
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
}
