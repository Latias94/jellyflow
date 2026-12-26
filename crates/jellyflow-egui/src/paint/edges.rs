use super::*;

use super::markers::marker;
use jellyflow::{
    EdgeVisualRole, prepare_edge_stroke_into, resolve_edge_visual_state,
    resolve_summary_bracket_visual_state,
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
    pub(crate) corridor_half_width: f32,
    pub(crate) exiting_trunks: Vec<jellyflow::ExitingTrunkItem>,
    shapes: Vec<Shape>,
    walk: jellyflow::StrokeWalkScratch,
    groups: TrunkStyleAccumulator<Color32>,
    styles: Vec<crate::EdgeStyle>,
    arms: Vec<Pos2>,
    scratch: ribbon::Scratch,
}

pub(super) fn can_paint_tee(ink: &ResolvedEdgeInk<Color32>) -> bool {
    ink.start_color.a() < 255
        && ink.dash.is_none()
        && ink.cap == jellyflow::StrokeCap::Round
        && ink.halo.is_none()
        && !ink.has_gradient
        && ink.width_px == ink.end_width_px
        && ink.source_marker == EdgeMarkerKind::None
        && ink.target_marker == EdgeMarkerKind::None
        && ink.source_backoff_px == 0.
        && ink.target_backoff_px == 0.
        && ink.target_marker_backoff_px == 0.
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
        self.batch.groups.retain_exits(&self.batch.exiting_trunks);
        for index in 0..self.batch.exiting_trunks.len() {
            let ghost = self.batch.exiting_trunks[index];
            let input = self
                .batch
                .groups
                .exiting_input(&ghost, zoom, default_width)
                .with_dimmed_edge_opacity(dim_opacity);
            if let Some(mut ink) = resolve_color32_ink(input, &palette) {
                self.batch.groups.finish_stem(&ghost.trunk, &mut ink);
                self.path(ghost.commands(), &ink, &[], &[]);
            }
        }
        self.batch.corridor_half_width = 0.;
        self.batch.styles.clear();
        self.batch.groups.clear();
        for item in plan.resting_edges.iter().chain(&plan.elevated_edges) {
            let role = resolve_edge_visual_state(item, presentation);
            let style = callbacks.resolve_edge_style(
                source,
                EdgeStyleTarget::from_edge_item(item, presentation),
                role,
            );
            self.batch.styles.push(style);
            self.batch.groups.record_edge_item(
                item,
                style,
                palette.base_color(item.kind, item.proxied),
                default_width,
            );
        }
        for t in &plan.shared_trunks {
            let Some(commands) = plan.trunk_commands(t) else {
                continue;
            };
            let style = callbacks.resolve_edge_style(
                source,
                EdgeStyleTarget::from_trunk(t),
                EdgeVisualRole::Default,
            );
            let input = self
                .batch
                .groups
                .resolve(t, style, zoom, default_width)
                .with_dimmed_edge_opacity(dim_opacity)
                .with_motion(self.reduce_motion, self.time);
            let Some(mut ink) = resolve_color32_ink(input, &palette) else {
                continue;
            };
            self.batch.groups.finish_stem(t, &mut ink);
            self.batch.corridor_half_width = self
                .batch
                .corridor_half_width
                .max(ink.corridor_half_width_px());
            let gaps = plan.trunk_crossing_gaps(t);
            if let jellyflow::TrunkGeometryKind::OrthogonalFork { junction } = t.geometry
                && can_paint_tee(&ink)
                && gaps.is_empty()
                && let Some(joint) = self.projection.canvas(junction)
                && self.clip.expand(ink.width_px).contains(joint)
            {
                let mut fork = ribbon::Fork::new(joint, Stroke::new(ink.width_px, ink.start_color));
                fork.arms = std::mem::take(&mut self.batch.arms);
                fork.arms.clear();
                for pair in commands.as_chunks::<2>().0 {
                    if let [PathCommand::MoveTo(a), PathCommand::LineTo(b)] = pair {
                        if *b == junction {
                            fork.stem = self.projection.canvas(*a);
                        } else if let Some(end) = self.projection.canvas(*b) {
                            fork.arms.push(end);
                        }
                    }
                }
                self.batch
                    .shapes
                    .push(fork.shape(self.pixels_per_point, &mut self.batch.scratch));
                self.batch.arms = fork.arms;
            } else if matches!(
                t.geometry,
                jellyflow::TrunkGeometryKind::OrthogonalFork { .. }
            ) && gaps.is_empty()
                && ink.dash.is_none()
                && !ink.has_gradient
                && ink.target_marker == EdgeMarkerKind::None
                && ink.target_backoff_px == 0.
            {
                // Preserve separate caps and sections at coincident subpath endpoints.
                for arm in commands.as_chunks::<2>().0 {
                    animated |= self.path(arm, &ink, &[], &[]);
                    ink.source_marker = EdgeMarkerKind::None;
                    ink.source_backoff_px = 0.;
                }
            } else {
                animated |= self.path(commands, &ink, &[], gaps);
            }
        }
        let mut index = 0;
        for (elevated, edges) in [(false, &plan.resting_edges), (true, &plan.elevated_edges)] {
            for item in edges {
                let style = self.batch.styles[index];
                index += 1;
                let Some(path) = plan.path(item, view) else {
                    continue;
                };
                let input =
                    EdgeInkInput::from_edge_item(item, presentation, style, zoom, default_width)
                        .with_dimmed_edge_opacity(dim_opacity)
                        .with_motion(self.reduce_motion, self.time);
                let Some(mut ink) = resolve_color32_ink(input, &palette) else {
                    continue;
                };
                self.batch.groups.join_leg(item, &mut ink);
                self.batch.corridor_half_width = self
                    .batch
                    .corridor_half_width
                    .max(ink.corridor_half_width_px());
                let bounds = item
                    .authored_edge()
                    .map_or(&[][..], |id| labels.knockouts_for_edge(id));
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
        if !plan.shared_trunks.is_empty() {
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
