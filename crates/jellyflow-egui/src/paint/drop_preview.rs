use super::*;

#[allow(clippy::too_many_arguments)]
pub(crate) fn paint<T: GraphSource + ?Sized>(
    painter: &Painter,
    projection: Projection,
    appearance: CanvasAppearance,
    frame: &FramePlan,
    source: &T,
    label_rect: Option<Rect>,
    scene: &mut jellyflow::paint::DropPreviewScene,
    callbacks: &mut FlowCanvasCallbacks<'_, T>,
) {
    let presentation = &frame.presentation;
    let theme = appearance.theme;
    use jellyflow::paint::{
        DropPreviewOptions, DropPreviewPrimitive::*, build_drop_preview_primitives,
    };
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
        let labels = appearance.drop_preview_labels;
        let mut options = DropPreviewOptions::egui_defaults();
        options.chrome = appearance.chrome;
        options.attach_label_rect = label_rect.map(|r| projection.local_rect(r));
        let font = FontId::proportional(12.);
        if matches!(drop.intent, DropIntent::DetachBranch { .. }) && !labels.detach.is_empty() {
            let size = painter
                .layout_no_wrap(labels.detach.to_owned(), font.clone(), theme.text)
                .size();
            options.detach_pill_size = Some(ViewSize::new(
                66f32.max(size.x + 16.),
                22f32.max(size.y + 6.),
            ));
        }
        build_drop_preview_primitives(frame, &options, scene);
        for &primitive in &scene.primitives {
            match primitive {
                RingRect {
                    rect,
                    radius,
                    width,
                } => {
                    let (fill, color) = match drop.intent {
                        DropIntent::AsChild { .. } => {
                            (theme.valid.gamma_multiply(0.12), theme.valid)
                        }
                        DropIntent::MergeInto { .. } if width < 2. => {
                            (Color32::TRANSPARENT, theme.invalid.gamma_multiply(0.85))
                        }
                        DropIntent::MergeInto { .. } => {
                            (theme.invalid.gamma_multiply(0.18), theme.invalid)
                        }
                        _ => (theme.accent.gamma_multiply(0.12), theme.accent),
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
                    painter.line_segment(points, Stroke::new(width, theme.valid));
                    for (point, radius) in points.into_iter().zip([start_radius, end_radius]) {
                        if radius > 0. {
                            painter.circle_filled(point, radius, theme.valid);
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
                            (theme.valid.gamma_multiply(0.16), theme.valid)
                        }
                        DropIntent::DetachBranch { .. } => (Color32::TRANSPARENT, theme.accent),
                        DropIntent::AttachToEdge { .. } if radius > 5. => {
                            (theme.accent, theme.surface)
                        }
                        DropIntent::AttachToEdge { .. } => (Color32::TRANSPARENT, theme.background),
                        _ => (theme.surface, theme.valid),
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
                            Stroke::new(width, theme.valid),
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
                        (None, _) => (theme.surface, 1.5, theme.valid),
                        (_, true) => (theme.valid.gamma_multiply(0.16), 1.8, theme.valid),
                        (_, false) => (
                            theme.surface.gamma_multiply(0.9),
                            1.2,
                            theme.valid.gamma_multiply(0.55),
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
                PillAnchor { rect, radius } => {
                    let rect = projection.screen_rect(rect);
                    painter.rect(
                        rect,
                        radius,
                        theme.surface,
                        Stroke::new(1.5, theme.accent),
                        StrokeKind::Inside,
                    );
                    if !labels.detach.is_empty() {
                        painter.text(
                            rect.center(),
                            Align2::CENTER_CENTER,
                            labels.detach,
                            font.clone(),
                            theme.text,
                        );
                    }
                }
                _ => {}
            }
        }
    }
}
