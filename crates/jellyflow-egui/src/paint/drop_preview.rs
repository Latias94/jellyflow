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
        let branch_color = if matches!(drop.intent, DropIntent::AsChild { .. }) {
            theme.drop.attach
        } else {
            theme.drop.insert
        };
        let mut outline = Vec::new();
        for &primitive in &scene.primitives {
            match primitive {
                RingRect {
                    rect,
                    radius,
                    width,
                } => {
                    let (fill, color) = match drop.intent {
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
                        DropIntent::AsChild { .. } | DropIntent::AttachToEdge { .. } => {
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
                    painter.line_segment(points, Stroke::new(width, branch_color));
                    for (point, radius) in points.into_iter().zip([start_radius, end_radius]) {
                        if radius > 0. {
                            painter.circle_filled(point, radius, branch_color);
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
                        _ => (theme.surface.card, branch_color),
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
                        (None, _) => (theme.surface.card, 1.5, branch_color),
                        (_, true) => (branch_color.gamma_multiply(0.16), 1.8, branch_color),
                        (_, false) => (
                            theme.surface.card.gamma_multiply(0.9),
                            1.2,
                            branch_color.gamma_multiply(0.55),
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
                    jellyflow::rounded_rect_outline_into(rect, radius, &mut outline);
                    let points: Vec<_> = outline.iter().map(|&p| projection.screen(p)).collect();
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn child_rings_badges_and_stubs_use_attach_but_sibling_lines_use_insert() {
        use jellyflow::{BranchSide, CanvasRect, CanvasSize, DropPreview, Graph, NodeId};
        let parent = NodeId::from_u64(1);
        let bounds = CanvasRect::new(CanvasPoint::new(50., 60.), CanvasSize::new(80., 40.));
        let mut appearance = CanvasAppearance::default();
        appearance.theme.drop.attach = Color32::GOLD;
        appearance.theme.drop.insert = Color32::BLUE;
        let mut frame = FramePlan::default();
        frame.viewport_size = ViewSize::new(400., 300.);
        frame.drop_preview_opacity = 1.;
        let child = DropPreview::new(
            DropIntent::AsChild {
                parent,
                side: BranchSide::Right,
            },
            Some(parent),
            Some(bounds),
        );
        let mut badge = child;
        badge.badge_rect = Some(bounds);
        let sibling = DropPreview::new(
            DropIntent::InsertSibling {
                side: None,
                parent: Some(parent),
                before_node: None,
                after_node: None,
                sibling_order: 0,
                indicator_start: bounds.origin,
                indicator_end: CanvasPoint::new(130., 60.),
            },
            None,
            None,
        );
        let mut out = egui::Context::default().run_ui(Default::default(), |ui| {
            let mut draw = |_: &mut egui::Ui, _: &Graph, _: &mut crate::NodeRenderContext<'_>| {};
            for preview in [child, badge, sibling] {
                frame.presentation.drop_preview = Some(preview);
                paint(
                    ui.painter(),
                    Projection {
                        rect: ui.max_rect(),
                        viewport: frame.viewport,
                    },
                    &appearance,
                    &frame,
                    &Graph::new(),
                    None,
                    &mut Default::default(),
                    &mut FlowCanvasCallbacks::new(&mut draw),
                );
            }
        });
        out.textures_delta.clear();
        let mut lines = Vec::new();
        let mut caps = Vec::new();
        let mut rings = Vec::new();
        for shape in out.shapes {
            match shape.shape {
                Shape::LineSegment { stroke, .. } => lines.push(stroke.color),
                Shape::Circle(c) => caps.push(c.fill),
                Shape::Rect(r) if r.stroke.width > 0. => rings.push(r.stroke.color),
                _ => {}
            }
        }
        assert_eq!(lines, [Color32::GOLD, Color32::BLUE]);
        assert_eq!(caps, [Color32::GOLD, Color32::BLUE, Color32::BLUE]);
        assert_eq!(rings, [Color32::GOLD; 3]);
    }

    #[test]
    fn rounded_rect_outline_guards_inverted_rects_nonfinite_radii_and_duplicate_closure() {
        let mut circle = Vec::new();
        let rect = |size| ViewRect::new(ViewPoint::default(), ViewSize::new(size, size));
        for (bounds, radius) in [
            (rect(-20.), 8.),
            (rect(28.), f32::NAN),
            (rect(f32::INFINITY), 10.),
        ] {
            jellyflow::rounded_rect_outline_into(bounds, radius, &mut circle);
            assert_eq!(circle.len(), 5);
        }
        jellyflow::rounded_rect_outline_into(rect(28.), 14., &mut circle);
        assert_eq!(circle.first(), circle.last());
        assert!(circle.len() > 8);
        let n = circle.len();
        assert!(
            circle[n - 1].distance_to(circle[n - 2]) > 0.01,
            "duplicate closing vertex at end of circular outline: {:?}",
            &circle[n - 2..]
        );
    }
}
