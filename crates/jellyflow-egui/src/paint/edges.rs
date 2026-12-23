use super::*;

use super::markers::marker;
use jellyflow::{
    EdgeVisualOptions, EdgeVisualRole, prepare_edge_stroke_into, resolve_edge_visual_spec,
    resolve_edge_visual_state, resolve_summary_bracket_visual_state,
};

pub(crate) type LabelBounds = jellyflow::paint::EdgeLabelPassScratch;

pub(crate) struct EdgePainter<'a> {
    pub batch: &'a mut EdgeBatch,
    pub projection: Projection,
    pub clip: Rect,
    pub appearance: CanvasAppearance,
    pub time: f64,
    pub pixels_per_point: f32,
    pub debug_knockouts: Option<Vec<ViewRect>>,
    pub reduce_motion: bool,
}

#[derive(Default)]
pub(crate) struct EdgeBatch {
    shapes: Vec<Shape>,
    walk: jellyflow::StrokeWalkScratch,
    wings: ForkWingAccumulator<Color32>,
    scratch: ribbon::Scratch,
}

impl EdgePainter<'_> {
    pub fn edges<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &CanvasView,
        plan: &EdgePaintPlan,
        presentation: &InteractionPresentation,
        callbacks: &mut FlowCanvasCallbacks<'_, S>,
        labels: &LabelBounds,
    ) -> (Vec<Shape>, bool) {
        let mut animated = false;
        let theme = self.appearance.theme;
        let palette = edge_ink_palette(theme);
        let dim_opacity = dimmed_opacity(&self.appearance);
        let zoom = self.projection.viewport.zoom;
        let default_width = base_width(Some(self.appearance.edge_width), 2.0);
        // Reserve the back layer so even stateful resolvers run only once per branch.
        self.batch
            .shapes
            .resize(plan.fork_trunks.len(), Shape::Noop);
        self.batch.wings.clear();
        for (elevated, edges) in [(false, &plan.resting_edges), (true, &plan.elevated_edges)] {
            for item in edges {
                let Some(path) = plan.path(item, view) else {
                    continue;
                };
                let role = resolve_edge_visual_state(item, presentation);
                let target = EdgeStyleTarget::from_edge_item(item, presentation);
                let authored_edge = target.authored_edge();
                let style = callbacks.resolve_edge_style(source, target, role);
                let input =
                    EdgeInkInput::from_edge_item(item, presentation, style, zoom, default_width)
                        .with_dimmed_edge_opacity(dim_opacity)
                        .with_motion(self.reduce_motion, self.time);
                let Some(ink) = resolve_color32_ink(input, &palette) else {
                    continue;
                };
                let resting_opacity = finite_opacity(style.opacity.unwrap_or(1.0), 1.0)
                    * finite_opacity(item.lod_opacity, 1.0);
                let resting_color = style
                    .color
                    .unwrap_or_else(|| palette.base_color(item.kind, item.proxied))
                    .gamma_multiply(resting_opacity);
                self.batch
                    .wings
                    .record_edge_item(item, resting_color, ink.resting_width_px);
                let bounds = authored_edge.map_or(&[][..], |id| labels.knockouts_for_edge(id));
                animated |= self.path(path.commands, &ink, bounds, plan.crossing_gaps(item));
            }
            for item in &plan.summary_brackets {
                if item.is_elevated() != elevated {
                    continue;
                }
                let target = EdgeStyleTarget::from_summary_bracket(item);
                let role = resolve_summary_bracket_visual_state(item);
                let style = callbacks.resolve_edge_style(source, target, role);
                let input = EdgeInkInput::from_summary_bracket(item, style, zoom, default_width)
                    .with_dimmed_edge_opacity(dim_opacity)
                    .with_motion(self.reduce_motion, self.time);
                if let Some(ink) = resolve_color32_ink(input, &palette)
                    && let Some(path) = plan.bracket_path(item)
                {
                    animated |= self.path(path.commands, &ink, &[], &[]);
                }
            }
        }
        let mut shapes = std::mem::take(&mut self.batch.shapes);
        let mut junctions = FxHashMap::default();
        let trunk_width = resolve_edge_visual_spec(EdgeVisualOptions::new(
            EdgeKind::Structural,
            zoom,
            default_width,
        ))
        .map_or(default_width, |spec| spec.resting_width_px);
        for (slot, trunk) in plan.fork_trunks.iter().enumerate() {
            let key = (trunk.parent, trunk.side);
            let (mut color, width, dimmed) =
                self.batch
                    .wings
                    .resolve(trunk.parent, trunk.side, theme.structural, trunk_width);
            if dimmed {
                color = color.gamma_multiply(dim_opacity);
            }
            let stroke = Stroke::new(width, color);
            let (Some(a), Some(b)) = (
                self.projection.canvas(trunk.start),
                self.projection.canvas(trunk.end),
            ) else {
                continue;
            };
            let clip = self.clip.expand(width + 1.);
            let Some((start, end)) =
                clip_segment_to_rect_f64(view_point(a), view_point(b), screen_clip(clip))
            else {
                continue;
            };
            let [from, to] = [start, end].map(|t| {
                let at = |x: f32, y: f32| egui::lerp(f64::from(x)..=f64::from(y), t) as f32;
                pos2(at(a.x, b.x), at(a.y, b.y))
            });
            if from.distance_sq(to) <= 1e-6 {
                continue;
            }
            let horizontal = matches!(trunk.side, HandlePosition::Left | HandlePosition::Right);
            let stem = horizontal == (a.y == b.y);
            let joint = if stem { b } else { a };
            if color.a() < 255 && clip.contains(joint) {
                let (_, fork) = junctions
                    .entry((key, joint.x.to_bits(), joint.y.to_bits()))
                    .or_insert_with(|| (slot, ribbon::Fork::new(joint, stroke)));
                if stem {
                    fork.stem = Some(from);
                } else {
                    fork.arms.push(to);
                }
            } else {
                shapes[slot] = ribbon::trunk(
                    from,
                    to,
                    stroke,
                    self.pixels_per_point,
                    &mut self.batch.scratch,
                );
            }
        }
        for (slot, fork) in junctions.into_values() {
            shapes[slot] = fork.shape(self.pixels_per_point, &mut self.batch.scratch);
        }
        // Deferred fork slots now have their final colors. Merge the back
        // layer with the first ribbon only if nothing separates them.
        if !plan.fork_trunks.is_empty() {
            shapes.retain(|shape| !matches!(shape, Shape::Noop));
            shapes.dedup_by(|next, previous| {
                if let (Shape::Mesh(next), Shape::Mesh(previous)) = (next, previous)
                    && previous.texture_id == next.texture_id
                    && let Some(previous) = std::sync::Arc::get_mut(previous)
                {
                    previous.append_ref(next);
                    return true;
                }
                false
            });
        }
        (shapes, animated)
    }

    pub fn wire<S: GraphSource + ?Sized>(
        &mut self,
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
        let palette = edge_ink_palette(self.appearance.theme);
        let target = EdgeStyleTarget::ConnectionPreview(wire.clone());
        let role = EdgeVisualRole::Default;
        let style = callbacks.resolve_edge_style(source, target, role);
        let input = EdgeInkInput::from_connection_preview(
            wire,
            style,
            &palette,
            self.projection.viewport.zoom,
            2.0,
        )
        .with_dimmed_edge_opacity(dimmed_opacity(&self.appearance))
        .with_motion(self.reduce_motion, self.time);
        let Some(ink) = resolve_color32_ink(input, &palette) else {
            return false;
        };
        let animated = self.path(&path.commands, &ink, &[], &[]);
        painter.extend(self.batch.shapes.drain(..));
        animated
    }

    fn path(
        &mut self,
        commands: &[PathCommand],
        ink: &ResolvedEdgeInk<Color32>,
        labels: &[ViewRect],
        crossings: &[jellyflow::EdgeCrossingGap],
    ) -> bool {
        let EdgeBatch {
            shapes,
            walk,
            scratch,
            ..
        } = self.batch;
        let Some(prepared) = prepare_edge_stroke_into(
            commands,
            self.projection.viewport,
            crossings,
            labels,
            ink.stroke_prepare_options(),
            walk,
        ) else {
            return false;
        };
        let interval = &prepared.interval;
        let has_visible_geometry = !interval.shaft.is_empty()
            && ribbon::paint(
                shapes,
                self.clip,
                &walk.screen_segments,
                interval,
                scratch,
                ribbon::RibbonPaintStyle {
                    debug_knockouts: self.debug_knockouts.as_mut(),
                    gaps: &walk.gaps,
                    knockouts: &walk.knockouts,
                    pixels_per_point: self.pixels_per_point,
                    ink,
                    origin: self.projection.rect.min,
                },
            );
        let animated = ink.moving && has_visible_geometry;
        for (pose, color, kind, width) in [
            (
                prepared.marker_poses[0],
                ink.source_marker_color,
                ink.source_marker,
                ink.width_px,
            ),
            (
                prepared.marker_poses[1],
                ink.target_marker_color,
                ink.target_marker,
                ink.end_width_px,
            ),
        ] {
            if let Some(mut pose) = pose {
                pose.tip.x += self.projection.rect.min.x;
                pose.tip.y += self.projection.rect.min.y;
                shapes.extend(marker(
                    self.clip,
                    kind,
                    pose,
                    color,
                    ink.marker_fill,
                    width,
                    ink.cap,
                    self.pixels_per_point,
                    scratch,
                ));
            }
        }
        animated
    }
}

fn base_width(width: Option<f32>, fallback: f32) -> f32 {
    width
        .filter(|w| w.is_finite() && *w > 0.0)
        .unwrap_or(fallback)
}

fn dimmed_opacity(appearance: &CanvasAppearance) -> f32 {
    finite_opacity(
        appearance.chrome.dimmed_edge_opacity,
        crate::CanvasChromeStyle::egui_defaults().dimmed_edge_opacity,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EdgeStyle, StrokeCap};

    #[test]
    fn backed_off_bar_marker_aligns_with_curved_bezier_tangent() {
        let commands = [
            PathCommand::MoveTo(CanvasPoint::new(0.0, 0.0)),
            PathCommand::CubicTo {
                control1: CanvasPoint::new(20.0, 120.0),
                control2: CanvasPoint::new(60.0, 120.0),
                to: CanvasPoint::new(100.0, 0.0),
            },
        ];
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(400.0, 300.0));
        let mut batch = EdgeBatch::default();
        let mut painter = EdgePainter {
            batch: &mut batch,
            projection: Projection {
                rect,
                viewport: ViewportTransform::default(),
            },
            clip: rect,
            debug_knockouts: None,
            pixels_per_point: 1.0,
            appearance: CanvasAppearance::default(),
            time: 0.0,
            reduce_motion: false,
        };
        let style = EdgeStyle::default()
            .with_color(Color32::RED)
            .with_width(2.0)
            .with_target_marker(EdgeMarkerKind::Bar)
            .with_cap(StrokeCap::Butt)
            .with_endpoint_backoff(0.0, 28.0);
        let palette =
            edge_ink_palette(painter.appearance.theme).with_background(Color32::TRANSPARENT);
        let ink = resolve_color32_ink(EdgeInkInput::new(EdgeKind::Flow, style, 1.0, 2.0), &palette)
            .unwrap();
        painter.path(&commands, &ink, &[], &[]);
        // The shaft mesh is shapes[0], and the backed-off Bar marker is shapes[1].
        assert_eq!(painter.batch.shapes.len(), 2);
        let Shape::Mesh(bar_mesh) = &painter.batch.shapes[1] else {
            panic!("expected Bar marker mesh");
        };
        let mut walk = jellyflow::StrokeWalkScratch::default();
        let prepared = prepare_edge_stroke_into(
            &commands,
            painter.projection.viewport,
            &[],
            &[],
            ink.stroke_prepare_options(),
            &mut walk,
        )
        .unwrap();
        let expected_pose = prepared.marker_poses[1].unwrap();
        let bar_center = bar_mesh.calc_bounds().center();
        let expected_center = pos2(expected_pose.tip.x, expected_pose.tip.y);
        assert!(
            bar_center.distance(expected_center) <= 3.0,
            "bar center {bar_center:?} should sit near backed-off pose {expected_center:?}"
        );
        // The bar's principal axis (farthest pair of core vertices) must be perpendicular to
        // expected_pose.direction (the backed-off curve tangent, not the unbacked endpoint tangent).
        let core: Vec<Pos2> = bar_mesh
            .vertices
            .iter()
            .filter(|v| v.color.a() > 0)
            .map(|v| v.pos)
            .collect();
        let mut max_d2 = 0.0_f32;
        let mut axis = Vec2::ZERO;
        for i in 0..core.len() {
            for j in (i + 1)..core.len() {
                let d = core[j] - core[i];
                let d2 = d.length_sq();
                if d2 > max_d2 {
                    max_d2 = d2;
                    axis = d;
                }
            }
        }
        let axis = axis.normalized();
        let dir = vec2(expected_pose.direction.x, expected_pose.direction.y).normalized();
        assert!(
            axis.dot(dir).abs() < 0.25,
            "bar axis {axis:?} should be perpendicular to backed-off tangent {dir:?}"
        );
    }
}
