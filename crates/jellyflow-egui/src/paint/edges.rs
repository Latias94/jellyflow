use super::*;

use super::markers::marker;
use jellyflow::{
    EdgeCrossingPolicy, EdgeInkPlan, EdgeInkPlanOptions, EdgePaintOrderItem,
    build_bridge_path_into, prepare_edge_stroke_into,
};

pub(crate) type LabelBounds = jellyflow::paint::EdgeLabelPassScratch;

pub(crate) struct EdgePainter<'a> {
    pub batch: &'a mut EdgeBatch,
    pub projection: Projection,
    pub clip: Rect,
    pub appearance: &'a CanvasAppearance,
    pub crossings: EdgeCrossingPolicy,
    pub time: f64,
    pub pixels_per_point: f32,
    pub debug_knockouts: Option<Vec<ViewRect>>,
    pub reduce_motion: bool,
}

#[derive(Default)]
pub(crate) struct EdgeBatch {
    pub(crate) ink_plan: EdgeInkPlan<Color32>,
    bridge: Vec<PathCommand>,
    shapes: Vec<Shape>,
    walk: jellyflow::StrokeWalkScratch,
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
    pub fn resolve<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        frame: &FramePlan,
        callbacks: &mut FlowCanvasCallbacks<'_, S>,
    ) {
        let options = EdgeInkPlanOptions::default()
            .with_default_width_px(self.appearance.edge_width)
            .with_emphasis_mode(self.appearance.edge_emphasis)
            .with_dimmed_edge_opacity(dimmed_opacity(self.appearance))
            .with_motion(self.reduce_motion, self.time);
        self.batch.ink_plan.resolve_frame_into(
            frame,
            &self.appearance.theme.edges,
            options,
            |c, a| c.gamma_multiply(a),
            |c| c.a() > 0,
            |target| callbacks.resolve_edge_style(source, target),
        );
    }

    pub fn exits(&mut self, frame: &FramePlan) -> Vec<Shape> {
        for (i, item) in frame.exiting_trunks.iter().enumerate() {
            if let Some(&ink) = self.batch.ink_plan.exiting_trunk(i) {
                self.path(item.commands(), &ink, &[], &[]);
            }
        }
        for (i, item) in frame.exiting_edges.iter().enumerate() {
            if let Some(&ink) = self.batch.ink_plan.exiting_edge(i) {
                self.path(&item.path.commands, &ink, &[], &[]);
            }
        }
        std::mem::take(&mut self.batch.shapes)
    }

    pub fn edges(
        &mut self,
        view: &CanvasView,
        plan: &EdgePaintPlan,
        labels: &LabelBounds,
    ) -> (Vec<Shape>, bool) {
        use EdgePaintOrderItem::*;
        let mut animated = false;
        for layer in plan.draw_order() {
            let inks = &self.batch.ink_plan;
            let (item, ink) = match layer {
                SharedTrunk(i) => {
                    if let Some(&ink) = inks.shared_trunk(i) {
                        animated |= self.trunk(plan, i, ink);
                    }
                    continue;
                }
                RestingEdge(i) => (&plan.resting_edges[i], inks.resting_edge(i)),
                ElevatedEdge(i) => (&plan.elevated_edges[i], inks.elevated_edge(i)),
                RestingBracket(i) | ElevatedBracket(i) => {
                    if let Some(&ink) = inks.summary_bracket(i)
                        && let Some(path) = plan.bracket_path(&plan.summary_brackets[i])
                    {
                        animated |= self.path(path.commands, &ink, &[], &[]);
                    }
                    continue;
                }
            };
            if let Some(&ink) = ink
                && let Some(path) = plan.path(item, view)
            {
                let bounds = item
                    .authored_edge()
                    .map_or(&[][..], |id| labels.knockouts_for_edge(id));
                animated |= self.path(path.commands, &ink, bounds, plan.crossing_gaps(item));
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

    fn trunk(&mut self, plan: &EdgePaintPlan, i: usize, mut ink: ResolvedEdgeInk<Color32>) -> bool {
        let t = &plan.shared_trunks[i];
        let Some(commands) = plan.trunk_commands(t) else {
            return false;
        };
        let mut animated = false;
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
        animated
    }

    pub fn wire(&mut self, painter: &Painter, presentation: &InteractionPresentation) -> bool {
        let Some(wire) = presentation.connection_preview.as_ref() else {
            return false;
        };
        let Some(path) = wire.path.as_ref() else {
            return false;
        };
        let Some(&ink) = self.batch.ink_plan.connection_preview() else {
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
            bridge,
            walk,
            scratch,
            ..
        } = self.batch;
        let halo =
            matches!(self.crossings, EdgeCrossingPolicy::Halo { .. }) && !crossings.is_empty();
        let raised =
            matches!(self.crossings, EdgeCrossingPolicy::Bridge { .. }) && !crossings.is_empty();
        let (commands, crossings) = if raised
            && build_bridge_path_into(commands, self.projection.viewport, crossings, walk, bridge)
        {
            (bridge.as_slice(), &[][..])
        } else {
            (commands, crossings)
        };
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
        jellyflow::prepare_crossing_fades_into(
            halo,
            &mut walk.gaps,
            &mut scratch.fades,
            &mut scratch.stops,
        );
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
    fn bridge_starts_on_the_correct_leg_even_at_a_coincident_move() {
        let point = |x| CanvasPoint::new(x, 0.);
        let commands = [
            PathCommand::MoveTo(point(0.)),
            PathCommand::LineTo(point(50.)),
            PathCommand::MoveTo(point(50.)),
            PathCommand::LineTo(point(100.)),
        ];
        let mut walk = jellyflow::StrokeWalkScratch::default();
        let mut bridge = Vec::new();
        let gap = jellyflow::EdgeCrossingGap::new(point(51.), 0.51, 16.);
        assert!(build_bridge_path_into(
            &commands,
            ViewportTransform::default(),
            &[gap],
            &mut walk,
            &mut bridge
        ));
        assert_eq!(walk.gaps[0].start, 50.);
        assert_eq!(&bridge[..3], &commands[..3]);
        assert!(matches!(bridge[4], PathCommand::CubicTo { to, .. } if (to.x - 59.).abs() < 0.01));
    }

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
            appearance: &CanvasAppearance::default(),
            crossings: Default::default(),
            time: 0.0,
            reduce_motion: false,
        };
        let style = EdgeStyle::default()
            .with_color(Color32::RED)
            .with_width(2.0)
            .with_target_marker(EdgeMarkerKind::Bar)
            .with_cap(StrokeCap::Butt)
            .with_endpoint_backoff(0.0, 28.0);
        let palette = painter
            .appearance
            .theme
            .edges
            .with_background(Color32::TRANSPARENT);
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
