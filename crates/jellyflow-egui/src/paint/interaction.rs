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
    let mut glyph = theme.surface;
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
            P::Line { start, end, width } => {
                painter.line_segment(
                    [screen(start), screen(end)],
                    Stroke::new(
                        width,
                        if layer == L::Handles {
                            theme.surface
                        } else {
                            theme.accent
                        },
                    ),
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
                filled,
                opacity,
                ..
            } => {
                glyph = if filled { theme.surface } else { theme.accent };
                let fill =
                    if filled { theme.accent } else { theme.surface }.gamma_multiply(opacity);
                let stroke = Stroke::new(width, theme.accent.gamma_multiply(opacity));
                if matches!(target, HitTarget::Resize(..) | HitTarget::GroupResize(_)) {
                    painter.rect(
                        Rect::from_center_size(screen(center), Vec2::splat(2. * radius)),
                        corner_radius,
                        fill,
                        stroke,
                        StrokeKind::Inside,
                    );
                } else {
                    let inset = if matches!(target, HitTarget::Bend(_)) {
                        width * 0.5
                    } else {
                        0.
                    };
                    painter.circle(screen(center), radius - inset, fill, stroke);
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
                ..
            } => {
                let color = glyph;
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
    let mut shapes = Vec::with_capacity(frame.exiting_edges.len() + frame.exiting_nodes.len());
    for item in &frame.exiting_edges {
        let Some(options) = EdgeFlattenOptions::new(0.25).for_zoom(frame.viewport.zoom) else {
            continue;
        };
        let Ok(path) = flatten_edge_path(&item.path, options) else {
            continue;
        };
        let color = match item.kind {
            EdgeKind::Structural => theme.structural,
            EdgeKind::Reference => theme.reference,
            _ => theme.flow,
        };
        let Some(spec) = jellyflow::resolve_edge_visual_spec(jellyflow::EdgeVisualOptions::new(
            item.kind,
            frame.viewport.zoom,
            appearance.edge_width,
        )) else {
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
                Stroke::new(spec.width_px, color.gamma_multiply(item.opacity)),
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
pub(crate) struct IndicatorScratch {
    items: Vec<jellyflow::OffscreenIndicatorItem>,
    sizes: Vec<ViewSize>,
    obstacles: Vec<ViewRect>,
    galleys: Vec<Option<std::sync::Arc<egui::Galley>>>,
    pills: Vec<Indicator>,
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
    occluders: &[ViewRect],
    font: FontId,
    hits: &mut jellyflow::FrameHits,
    scratch: &'a mut IndicatorScratch,
) -> std::vec::Drain<'a, Indicator> {
    let IndicatorScratch {
        items,
        sizes,
        obstacles,
        galleys,
        pills,
    } = scratch;
    pills.clear();
    items.clear();
    sizes.clear();
    obstacles.clear();
    galleys.clear();
    let clip = painter.clip_rect().intersect(safe);
    if !clip.is_positive() || frame.offscreen_indicators().is_empty() {
        return pills.drain(..);
    }
    items.extend_from_slice(frame.offscreen_indicators());
    obstacles.extend(
        frame
            .foreground_nodes
            .iter()
            .filter(|n| !n.is_container || n.container_collapsed)
            .map(jellyflow::NodeLayoutItem::screen_rect),
    );
    obstacles.extend(frame.minimap_projection.map(|m| m.panel_rect));
    obstacles.extend_from_slice(occluders);
    for item in items.iter() {
        let count = (item.count > 1).then(|| {
            painter.layout_no_wrap(item.count.to_string(), font.clone(), Color32::PLACEHOLDER)
        });
        let mut size = item.screen_rect.size;
        if let Some(label) = &count {
            size.width = size.width.max(label.size().x + 30.);
            size.height = size.height.max(label.size().y + 6.);
        }
        sizes.push(size);
        galleys.push(count);
    }
    jellyflow::place_offscreen_indicators(projection.local_rect(clip), items, sizes, obstacles);
    for (item, count) in items.drain(..).zip(galleys.drain(..)) {
        let bounds = item.screen_rect;
        let rect = projection.screen_rect(bounds);
        let visible = rect.intersect(clip);
        if !visible.is_positive() {
            continue;
        }
        hits.push_offscreen_indicator(item.representative, projection.local_rect(visible));
        pills.push(Indicator {
            item,
            representative: item.representative,
            rect,
            clip,
            direction: vec2(item.direction.x, item.direction.y),
            selected: item.includes_selected,
            count,
        });
    }
    pills.drain(..)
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
    ) {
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
                formatter.offscreen_indicator_label(&self.item),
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
    }
}
