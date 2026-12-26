use super::*;

use jellyflow::paint::{InteractionOverlayScene, OverlayLayer as L, OverlayPrimitive as P};

pub(crate) fn interaction(
    painter: &Painter,
    projection: Projection,
    theme: CanvasTheme,
    scene: &InteractionOverlayScene,
    crossings: &mut Vec<f32>,
    backdrop: bool,
    drop_preview: impl FnOnce(),
) {
    let mut preview = Some(drop_preview);
    for &(layer, primitive) in &scene.primitives {
        if (layer == L::BackdropWash) != backdrop {
            continue;
        }
        if layer >= L::GroupResize
            && let Some(paint) = preview.take()
        {
            paint();
        }
        let screen = |p| projection.screen(p);
        match primitive {
            P::Wash { rect, opacity, .. } => {
                painter.rect_filled(
                    projection.screen_rect(rect),
                    5,
                    theme.background.gamma_multiply(opacity),
                );
            }
            P::Ring {
                rect,
                width,
                opacity,
                focus,
                background,
                ..
            } => {
                let color = if background {
                    theme.background
                } else {
                    theme.accent
                };
                painter.rect_stroke(
                    projection.screen_rect(rect),
                    if background {
                        5
                    } else if focus {
                        7
                    } else {
                        6
                    },
                    Stroke::new(width, color.gamma_multiply(opacity)),
                    StrokeKind::Outside,
                );
            }
            P::Line {
                start,
                end,
                width,
                opacity,
            } => {
                let color = if layer == L::Handles {
                    theme.surface
                } else {
                    theme.accent
                };
                painter.line_segment(
                    [screen(start), screen(end)],
                    Stroke::new(width, color.gamma_multiply(opacity)),
                );
            }
            P::Marquee {
                rect,
                radius,
                width,
            } => {
                painter.rect(
                    projection.screen_rect(rect),
                    radius,
                    theme.accent.gamma_multiply(0.15),
                    Stroke::new(width, theme.accent),
                    StrokeKind::Inside,
                );
            }
            P::Polyline { start, len, closed } => {
                let points = &scene.points[start..start + len];
                let path = points.iter().copied().map(screen).collect::<Vec<_>>();
                if layer == L::Knife {
                    painter.add(Shape::line(
                        path.clone(),
                        Stroke::new(7., theme.cut.gamma_multiply(0.25)),
                    ));
                    dashed_line(painter, &path, Stroke::new(2.2, theme.cut), (7., 5.));
                } else if closed {
                    let mut mesh = egui::Mesh::default();
                    jellyflow::paint::walk_even_odd_scanlines(
                        points,
                        projection.local_rect(painter.clip_rect()),
                        painter.pixels_per_point(),
                        crossings,
                        |row| {
                            mesh.add_colored_rect(
                                projection.screen_rect(row),
                                theme.accent.gamma_multiply(0.12),
                            )
                        },
                    );
                    if !mesh.is_empty() {
                        painter.add(Shape::mesh(mesh));
                    }
                    painter.add(Shape::closed_line(path, Stroke::new(1.75, theme.accent)));
                } else {
                    painter.add(Shape::line(path, Stroke::new(1.75, theme.accent)));
                }
            }
            P::KnifeTip { center, radius } => {
                painter.circle_filled(screen(center), radius, theme.cut);
            }
            P::DashedRect {
                rect,
                opacity,
                dash,
            } => {
                let rect = projection.screen_rect(rect);
                dashed_line(
                    painter,
                    &[
                        rect.left_top(),
                        rect.right_top(),
                        rect.right_bottom(),
                        rect.left_bottom(),
                        rect.left_top(),
                    ],
                    Stroke::new(1., theme.accent.gamma_multiply(opacity)),
                    dash,
                );
            }
            P::Handle {
                target,
                center,
                radius,
                corner_radius,
                width,
                hot,
                filled,
                opacity,
                ..
            } => {
                let (fill, border) = if filled || hot {
                    (theme.accent, theme.surface)
                } else {
                    (theme.surface, theme.accent)
                };
                let fill = fill.gamma_multiply(opacity);
                let stroke = Stroke::new(width, border.gamma_multiply(opacity));
                if matches!(target, HitTarget::Resize(..) | HitTarget::GroupResize(_)) {
                    painter.rect(
                        Rect::from_center_size(screen(center), Vec2::splat(2. * radius)),
                        corner_radius,
                        fill,
                        stroke,
                        StrokeKind::Inside,
                    );
                } else {
                    painter.circle(
                        screen(center),
                        (radius - width * 0.5).max(0.0),
                        fill,
                        stroke,
                    );
                }
            }
            P::Halo {
                center,
                radius,
                opacity,
                target,
            } => {
                let color = if matches!(target, HitTarget::Bend(_)) {
                    theme.surface
                } else {
                    theme.accent
                };
                painter.circle_filled(screen(center), radius, color.gamma_multiply(opacity));
            }
            P::Plus {
                center,
                arm,
                opacity,
                hot,
                filled,
            } => {
                let color = if filled || hot {
                    theme.surface
                } else {
                    theme.accent
                };
                let p = screen(center);
                for d in [Vec2::X, Vec2::Y] {
                    painter.line_segment(
                        [p - d * arm, p + d * arm],
                        Stroke::new(1.5, color.gamma_multiply(opacity)),
                    );
                }
            }
            _ => {}
        }
    }
    if let Some(paint) = preview {
        paint();
    }
}

pub(super) fn dashed_line(painter: &Painter, points: &[Pos2], stroke: Stroke, dash: (f32, f32)) {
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

pub(crate) fn exiting(
    projection: Projection,
    appearance: CanvasAppearance,
    frame: &FramePlan,
) -> Shape {
    let theme = appearance.theme;
    let palette = edge_ink_palette(theme);
    let mut shapes = Vec::with_capacity(frame.exiting_edges.len() + frame.exiting_nodes.len());
    for item in &frame.exiting_edges {
        let Some(options) = EdgeFlattenOptions::new(0.25).for_zoom(frame.viewport.zoom) else {
            continue;
        };
        let Ok(path) = flatten_edge_path(&item.path, options) else {
            continue;
        };
        let input =
            EdgeInkInput::from_exiting_edge(item, frame.viewport.zoom, appearance.edge_width);
        let Some(ink) = resolve_color32_ink(input, &palette) else {
            continue;
        };
        let points: Vec<_> = path
            .segments
            .first()
            .map(|s| s.from)
            .into_iter()
            .chain(path.segments.iter().map(|s| s.to))
            .filter_map(|p| projection.canvas(p))
            .collect();
        if points.len() >= 2 {
            shapes.push(Shape::line(
                points,
                Stroke::new(ink.width_px, ink.start_color),
            ));
        }
    }
    for item in &frame.exiting_nodes {
        let rect = projection.screen_rect(item.scaled_screen_rect());
        let tint = if item.is_container {
            theme.structural
        } else {
            theme.accent
        };
        shapes.push(Shape::rect_filled(
            rect,
            6,
            blend(theme.surface, tint, 0.12).gamma_multiply(item.opacity),
        ));
        shapes.push(Shape::rect_stroke(
            rect,
            6,
            Stroke::new(1.5, tint.gamma_multiply(item.opacity)),
            StrokeKind::Inside,
        ));
    }
    Shape::Vec(shapes)
}

#[derive(Default)]
pub(crate) struct IndicatorBuffers {
    placed: Vec<jellyflow::OffscreenIndicatorItem>,
    obstacles: Vec<ViewRect>,
    measured: Vec<jellyflow::ViewSize>,
    galleys: Vec<Option<std::sync::Arc<egui::Galley>>>,
    visible: Vec<Indicator>,
}
pub(crate) struct Indicator {
    item: jellyflow::OffscreenIndicatorItem,
    representative: jellyflow::NodeId,
    rect: Rect,
    clip: Rect,
    direction: Vec2,
    selected: bool,
    count: Option<std::sync::Arc<egui::Galley>>,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn indicators<'a>(
    painter: &Painter,
    projection: Projection,
    frame: &FramePlan,
    safe: Rect,
    font: FontId,
    hits: &mut jellyflow::FrameHits,
    chrome: &[ViewRect],
    buffers: &'a mut IndicatorBuffers,
) -> std::vec::Drain<'a, Indicator> {
    let IndicatorBuffers {
        placed,
        obstacles,
        measured,
        galleys,
        visible,
    } = buffers;
    measured.clear();
    galleys.clear();
    visible.clear();
    let clip = painter.clip_rect().intersect(safe);
    hits.use_native_indicators();
    let raw = frame.offscreen_indicators();
    if !clip.is_positive() || raw.is_empty() {
        for item in raw {
            hits.suppress_offscreen_indicator(item.representative);
        }
        placed.clear();
        obstacles.clear();
        return visible.drain(..);
    }
    for item in raw {
        let count = (item.count > 1).then(|| {
            painter.layout_no_wrap(item.count.to_string(), font.clone(), Color32::PLACEHOLDER)
        });
        let mut size = item.screen_rect.size;
        if let Some(label) = &count {
            size.width = size.width.max(label.size().x + 30.);
            size.height = size.height.max(label.size().y + 6.);
        }
        measured.push(size);
        galleys.push(count);
    }
    frame.place_offscreen_indicators_with_hits_into(
        projection.local_rect(clip),
        measured,
        hits,
        chrome,
        placed,
        obstacles,
    );
    visible.extend(
        placed
            .drain(..)
            .zip(galleys.drain(..))
            .filter_map(|(item, count)| {
                let rect = projection.screen_rect(item.screen_rect);
                if !clip.contains_rect(rect) || !frame.publish_indicator_bounds(hits, &item, chrome)
                {
                    hits.suppress_offscreen_indicator(item.representative);
                    return None;
                }

                Some(Indicator {
                    item,
                    representative: item.representative,
                    rect,
                    clip,
                    direction: vec2(item.direction.x, item.direction.y),
                    selected: item.includes_selected,
                    count,
                })
            }),
    );
    visible.drain(..)
}

impl Indicator {
    pub(crate) fn paint(
        self,
        ui: &mut egui::Ui,
        painter: &Painter,
        canvas: egui::Id,
        theme: CanvasTheme,
        hovered: HitTarget,
        formatter: &dyn jellyflow::CanvasA11yFormatter,
    ) -> Option<(jellyflow::OffscreenIndicatorItem, egui::Id)> {
        let rect = self.rect;
        // Reserve native clicks over interactive children underneath the pill.
        let response = ui.interact(
            rect.intersect(self.clip),
            canvas.with(("indicator", self.representative)),
            egui::Sense::click(),
        );
        response.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::Role::Button,
                true,
                formatter.format(jellyflow::CanvasA11yElement::OffscreenIndicator(&self.item)),
            )
        });
        let painter = painter.with_clip_rect(self.clip);
        let hot = hovered == HitTarget::OffscreenIndicator(self.representative);
        let ink = if hot || self.selected {
            theme.accent
        } else {
            theme.text
        };
        let fill = if hot {
            blend(theme.surface, theme.accent, 0.18)
        } else {
            theme.surface
        };
        painter.rect(
            rect,
            rect.height() * 0.5,
            fill,
            Stroke::new(if hot || self.selected { 2. } else { 1. }, ink),
            StrokeKind::Inside,
        );
        let extra = self.count.as_ref().map_or(0., |g| g.size().x + 5.);
        let arrow = rect.center() - vec2(extra * 0.5, 0.);
        let base = arrow - self.direction * 2.;
        let wing = self.direction.rot90() * 4.;
        painter.add(Shape::line(
            vec![base + wing, arrow + self.direction * 3., base - wing],
            Stroke::new(2., ink),
        ));
        if let Some(galley) = self.count {
            painter.galley(
                pos2(arrow.x + 10., arrow.y - galley.size().y * 0.5),
                galley,
                ink,
            );
        }
        // Core already owns pointer-up. Only synthetic clicks belong to this widget.
        (response.clicked() && !response.clicked_by(egui::PointerButton::Primary))
            .then_some((self.item, response.id))
    }
}
