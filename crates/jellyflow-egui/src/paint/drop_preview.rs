use super::*;

#[allow(clippy::too_many_arguments)]
pub(crate) fn paint<T: GraphSource + ?Sized>(
    painter: &Painter,
    projection: Projection,
    appearance: &CanvasAppearance,
    frame: &FramePlan,
    source: &T,
    label_rect: Option<Rect>,
    scene: &mut jellyflow::paint::DropPreviewScene,
    callbacks: &mut FlowCanvasCallbacks<'_, T>,
) {
    let presentation = &frame.presentation;
    let theme = &appearance.theme;
    use jellyflow::paint::{
        DropPreviewFrameInputs, DropPreviewPrimitive::*, build_drop_preview_primitives,
    };
    if let Some(drop) = presentation.drop_preview {
        let mut faded = painter.clone();
        faded.multiply_opacity(
            frame.drop_preview_opacity * appearance.drop_preview.opacity.clamp(0., 1.),
        );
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
        let labels = appearance.drop_preview_labels;
        let mut options = DropPreviewFrameInputs::egui_defaults();
        options.chrome = appearance.chrome;
        options.attach_label_rect = label_rect.map(|r| projection.local_rect(r));
        let font = FontId::proportional(12.);
        if matches!(drop.intent, DropIntent::DetachBranch { .. }) {
            options.detach_pill_size = (!labels.detach.is_empty()).then(|| {
                let size = painter
                    .layout_no_wrap(labels.detach.to_owned(), font.clone(), theme.surface.ink)
                    .size();
                ViewSize::new(66f32.max(size.x + 16.), 22f32.max(size.y + 6.))
            });
        }
        build_drop_preview_primitives(frame, &appearance.drop_preview, &options, scene);
        for &primitive in &scene.primitives {
            match primitive {
                RingRect {
                    rect,
                    radius,
                    width,
                } => {
                    let (fill, color) = match drop.intent {
                        DropIntent::AsChild { .. } => {
                            (theme.drop.insert.gamma_multiply(0.12), theme.drop.insert)
                        }
                        DropIntent::MergeInto { .. }
                            if appearance.drop_preview.double_merge_ring && width < 2. =>
                        {
                            (
                                Color32::TRANSPARENT,
                                theme.drop.merge_stroke.gamma_multiply(0.85),
                            )
                        }
                        DropIntent::MergeInto { .. } => {
                            (theme.drop.merge_fill, theme.drop.merge_stroke)
                        }
                        DropIntent::AttachToEdge { .. } => {
                            (theme.drop.attach.gamma_multiply(0.12), theme.drop.attach)
                        }
                        _ => (theme.drop.container_fill, theme.drop.container_stroke),
                    };
                    painter.rect(
                        projection.screen_rect(rect),
                        radius,
                        fill,
                        Stroke::new(width, color),
                        StrokeKind::Inside,
                    );
                }
                LineWithCaps {
                    start,
                    end,
                    width,
                    start_radius,
                    end_radius,
                } => {
                    let points = [start, end].map(|p| projection.screen(p));
                    painter.line_segment(points, Stroke::new(width, theme.drop.insert));
                    for (point, radius) in points.into_iter().zip([start_radius, end_radius]) {
                        if radius > 0. {
                            painter.circle_filled(point, radius, theme.drop.insert);
                        }
                    }
                }
                Circle {
                    center,
                    radius,
                    width,
                } => {
                    let (fill, color) = match drop.intent {
                        DropIntent::Canvas { .. } => {
                            (theme.drop.external_fill, theme.drop.external_stroke)
                        }
                        DropIntent::DetachBranch { .. } => {
                            (Color32::TRANSPARENT, theme.drop.attach)
                        }
                        DropIntent::AttachToEdge { .. } if width == 0. => {
                            (theme.drop.attach, Color32::TRANSPARENT)
                        }
                        DropIntent::AttachToEdge { .. } if radius > 5. => {
                            (theme.drop.attach, theme.surface.card)
                        }
                        DropIntent::AttachToEdge { .. } => {
                            (Color32::TRANSPARENT, theme.surface.background)
                        }
                        DropIntent::SpliceEdge { .. } => (theme.surface.card, theme.drop.splice),
                        _ => (theme.surface.card, theme.drop.insert),
                    };
                    painter.circle(
                        projection.screen(center),
                        radius,
                        fill,
                        Stroke::new(width, color),
                    );
                }
                Crosshair { center, arm, width } => {
                    let p = projection.screen(center);
                    for delta in [Vec2::X, Vec2::Y] {
                        painter.line_segment(
                            [p - delta * arm, p + delta * arm],
                            Stroke::new(width, theme.drop.splice),
                        );
                    }
                }
                BadgeSlot {
                    rect,
                    active,
                    side,
                    radius,
                } => {
                    let rect = projection.screen_rect(rect);
                    let (fill, width, color) = match (side, active) {
                        (None, _) => (theme.surface.card, 1.5, theme.drop.insert),
                        (_, true) => (
                            theme.drop.insert.gamma_multiply(0.16),
                            1.8,
                            theme.drop.insert,
                        ),
                        (_, false) => (
                            theme.surface.card.gamma_multiply(0.9),
                            1.2,
                            theme.drop.insert.gamma_multiply(0.55),
                        ),
                    };
                    painter.rect(
                        rect,
                        radius,
                        fill,
                        Stroke::new(width, color),
                        StrokeKind::Inside,
                    );
                    let galley = (!labels.child.is_empty())
                        .then(|| {
                            painter.layout_no_wrap(labels.child.to_owned(), font.clone(), color)
                        })
                        .filter(|galley| {
                            galley.size().x + 8.0 <= rect.width()
                                && galley.size().y <= rect.height()
                        });
                    if let Some(galley) = galley {
                        painter.galley(rect.center() - galley.size() * 0.5, galley, color);
                    } else {
                        painter.text(
                            rect.center(),
                            Align2::CENTER_CENTER,
                            "+",
                            font.clone(),
                            color,
                        );
                    }
                }
                DashedRect {
                    rect,
                    radius,
                    width,
                } => {
                    let screen_rect = projection.screen_rect(rect);
                    let (fill, stroke) = if matches!(drop.intent, DropIntent::DetachBranch { .. }) {
                        (theme.drop.attach.gamma_multiply(0.16), theme.drop.attach)
                    } else {
                        (theme.drop.container_fill, theme.drop.container_stroke)
                    };
                    painter.rect_filled(screen_rect, radius, fill);
                    let points = rounded_rect_outline(screen_rect, radius);
                    super::interaction::dashed_line(
                        painter,
                        &points,
                        Stroke::new(width, stroke),
                        (5.0, 4.0),
                    );
                }
                SolidRect { rect, radius } => {
                    painter.rect_filled(projection.screen_rect(rect), radius, theme.drop.attach);
                }
                PillAnchor { rect, radius } => {
                    let rect = projection.screen_rect(rect);
                    painter.rect(
                        rect,
                        radius,
                        theme.surface.card,
                        Stroke::new(1.5, theme.drop.attach),
                        StrokeKind::Inside,
                    );
                    if !labels.detach.is_empty() {
                        painter.text(
                            rect.center(),
                            Align2::CENTER_CENTER,
                            labels.detach,
                            font.clone(),
                            theme.surface.ink,
                        );
                    }
                }
                _ => {}
            }
        }
    }
}

fn rounded_rect_outline(rect: Rect, radius: f32) -> Vec<Pos2> {
    let max_r = (rect.width().min(rect.height()) * 0.5).max(0.0);
    let r = if radius.is_finite() && max_r.is_finite() {
        radius.clamp(0.0, max_r)
    } else {
        0.0
    };
    if r <= 0.5 {
        return vec![
            rect.left_top(),
            rect.right_top(),
            rect.right_bottom(),
            rect.left_bottom(),
            rect.left_top(),
        ];
    }
    const STEPS: usize = 6;
    let corners = [
        (
            pos2(rect.right() - r, rect.top() + r),
            -std::f32::consts::FRAC_PI_2,
            0.0,
        ),
        (
            pos2(rect.right() - r, rect.bottom() - r),
            0.0,
            std::f32::consts::FRAC_PI_2,
        ),
        (
            pos2(rect.left() + r, rect.bottom() - r),
            std::f32::consts::FRAC_PI_2,
            std::f32::consts::PI,
        ),
        (
            pos2(rect.left() + r, rect.top() + r),
            std::f32::consts::PI,
            3.0 * std::f32::consts::FRAC_PI_2,
        ),
    ];
    let mut points = Vec::<Pos2>::with_capacity(4 * (STEPS + 1) + 1);
    for (center, start, end) in corners {
        for i in 0..=STEPS {
            let angle = start + (end - start) * (i as f32 / STEPS as f32);
            let p = pos2(center.x + r * angle.cos(), center.y + r * angle.sin());
            if points.last().is_none_or(|prev| prev.distance_sq(p) > 1e-4) {
                points.push(p);
            }
        }
    }
    if let Some(&first) = points.first()
        && points
            .last()
            .is_none_or(|prev| prev.distance_sq(first) > 1e-4)
    {
        points.push(first);
    }
    points
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounded_rect_outline_guards_inverted_rects_nonfinite_radii_and_duplicate_closure() {
        // Inverted rect (negative width/height) must not panic in clamp().
        let inverted = Rect::from_min_max(pos2(40.0, 40.0), pos2(10.0, 20.0));
        let pts = rounded_rect_outline(inverted, 8.0);
        assert_eq!(pts.len(), 5);

        // Non-finite radius or infinite rect falls back to sharp corners cleanly.
        let normal = Rect::from_min_size(pos2(0.0, 0.0), egui::vec2(28.0, 28.0));
        assert_eq!(rounded_rect_outline(normal, f32::NAN).len(), 5);
        assert_eq!(rounded_rect_outline(Rect::EVERYTHING, 10.0).len(), 5);

        // Circular rect (radius == half side) closes cleanly without duplicating the closing vertex.
        let circle = rounded_rect_outline(normal, 14.0);
        assert!(circle.len() > 8);
        let n = circle.len();
        assert!(
            circle[n - 1].distance_sq(circle[n - 2]) > 1e-4,
            "duplicate closing vertex at end of circular outline: {:?}",
            &circle[n - 2..]
        );
    }
}
