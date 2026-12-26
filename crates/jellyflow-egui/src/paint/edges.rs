use super::*;

use super::markers::marker;
use jellyflow::{EdgeCrossingPolicy, prepare_edge_stroke_into};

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
    pub(crate) corridor_half_width: f32,
    bridge: Vec<PathCommand>,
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
    pub fn exits<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        frame: &FramePlan,
        callbacks: &mut FlowCanvasCallbacks<'_, S>,
    ) -> Vec<Shape> {
        let zoom = frame.viewport.zoom;
        let width = self.appearance.edge_width;
        let palette = &self.appearance.theme.edges;
        self.batch.groups.retain_frame_exits(frame);
        for item in &frame.exiting_trunks {
            let style =
                callbacks.resolve_edge_style(source, EdgeStyleTarget::ExitingTrunk { item });
            let input = self
                .batch
                .groups
                .exiting_trunk_input(item, style, zoom, width)
                .with_dimmed_edge_opacity(dimmed_opacity(self.appearance));
            if let Some(mut ink) = resolve_color32_ink(
                input.with_emphasis_mode(self.appearance.edge_emphasis),
                palette,
            ) {
                self.batch.groups.finish_stem(&item.trunk, &mut ink);
                self.path(item.commands(), &ink, &[], &[]);
            }
        }
        for item in &frame.exiting_edges {
            let style = callbacks.resolve_edge_style(source, EdgeStyleTarget::ExitingEdge { item });
            let input = self
                .batch
                .groups
                .exiting_edge_input(item, style, zoom, width)
                .with_dimmed_edge_opacity(dimmed_opacity(self.appearance));
            if let Some(ink) = resolve_color32_ink(
                input.with_emphasis_mode(self.appearance.edge_emphasis),
                palette,
            ) {
                self.path(&item.path.commands, &ink, &[], &[]);
            }
        }
        std::mem::take(&mut self.batch.shapes)
    }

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
        let palette = &self.appearance.theme.edges;
        let dim_opacity = dimmed_opacity(self.appearance);
        let zoom = self.projection.viewport.zoom;
        let default_width = base_width(Some(self.appearance.edge_width), 2.0);
        self.batch.corridor_half_width = 0.;
        self.batch.styles.clear();
        self.batch.groups.clear();
        for item in plan.resting_edges.iter().chain(&plan.elevated_edges) {
            let style = callbacks
                .resolve_edge_style(source, EdgeStyleTarget::from_edge_item(item, presentation));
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
            let style = callbacks.resolve_edge_style(source, EdgeStyleTarget::from_trunk(t));
            let input = self
                .batch
                .groups
                .resolve(t, style, zoom, default_width)
                .with_dimmed_edge_opacity(dim_opacity)
                .with_motion(self.reduce_motion, self.time);
            let Some(mut ink) = resolve_color32_ink(
                input.with_emphasis_mode(self.appearance.edge_emphasis),
                palette,
            ) else {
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
                let Some(mut ink) = resolve_color32_ink(
                    input.with_emphasis_mode(self.appearance.edge_emphasis),
                    palette,
                ) else {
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

                let style = callbacks.resolve_edge_style(source, target);
                let input = EdgeInkInput::from_summary_bracket(item, style, zoom, default_width)
                    .with_dimmed_edge_opacity(dim_opacity)
                    .with_motion(self.reduce_motion, self.time);
                if let Some(ink) = resolve_color32_ink(
                    input.with_emphasis_mode(self.appearance.edge_emphasis),
                    palette,
                ) && let Some(path) = plan.bracket_path(item)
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
        let palette = &self.appearance.theme.edges;
        let target = EdgeStyleTarget::from_connection_preview(wire);

        let style = callbacks.resolve_edge_style(source, target);
        let input = EdgeInkInput::from_connection_preview(
            wire,
            style,
            palette,
            self.projection.viewport.zoom,
            self.appearance.edge_width,
        )
        .with_dimmed_edge_opacity(dimmed_opacity(self.appearance))
        .with_motion(self.reduce_motion, self.time);
        let Some(ink) = resolve_color32_ink(
            input.with_emphasis_mode(self.appearance.edge_emphasis),
            palette,
        ) else {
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
        let (commands, crossings) =
            if raised && bridge_path(commands, crossings, self.projection.viewport, walk, bridge) {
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
        scratch.prepare_halo(halo, &mut walk.gaps, prepared.total_length_px);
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

/// Substitute a raised cubic in each crossing interval before dash, taper and
/// knockout preparation. Preserve disconnected arms of orthogonal forks.
fn bridge_path(
    commands: &[PathCommand],
    crossings: &[jellyflow::EdgeCrossingGap],
    viewport: ViewportTransform,
    walk: &mut jellyflow::StrokeWalkScratch,
    out: &mut Vec<PathCommand>,
) -> bool {
    let Some(total) = jellyflow::flatten_edge_path_to_screen_into(commands, viewport, 0.1, walk)
    else {
        return false;
    };
    jellyflow::resolve_path_crossing_gaps_into(
        &walk.subpath_starts,
        total,
        crossings,
        &mut walk.gaps,
    );
    out.clear();
    let mut distance = 0.;
    let mut gaps = walk
        .gaps
        .iter()
        .filter(|r| r.start > 0. && r.end < total)
        .peekable();
    let mut previous = None;
    let mut start = None;
    let mut moves = walk.subpath_starts.iter().peekable();
    for (index, &(a, b, len)) in walk.screen_segments.iter().enumerate() {
        if moves.next_if(|m| m.0 == index).is_some() {
            previous = None;
        }
        if len <= 0. {
            continue;
        }
        let end = distance + len;
        let point = |d: f64| {
            let t = ((d - distance) / len).clamp(0., 1.);
            let mix = |x: f32, y: f32| (f64::from(x) * (1. - t) + f64::from(y) * t) as f32;
            viewport.canvas_point_at_screen(ViewPoint::new(mix(a.x, b.x), mix(a.y, b.y)))
        };
        if previous != Some(a) {
            if start.is_some() {
                return false;
            }
            let Some(p) = point(distance) else {
                return false;
            };
            out.push(PathCommand::MoveTo(p));
        }
        while let Some(gap) = gaps.peek() {
            if gap.start >= end {
                break;
            }
            if start.is_none() {
                let Some(p) = point(gap.start) else {
                    return false;
                };
                out.push(PathCommand::LineTo(p));
                start = Some(p);
            }
            if gap.end > end {
                break;
            }
            let from = start.take().unwrap();
            let Some(to) = point(gap.end) else {
                return false;
            };
            let (dx, dy) = (to.x - from.x, to.y - from.y);
            let scale = if dx < 0. || (dx == 0. && dy < 0.) {
                -0.66
            } else {
                0.66
            };
            let offset = |p: CanvasPoint| CanvasPoint::new(p.x + dy * scale, p.y - dx * scale);
            out.push(PathCommand::CubicTo {
                control1: offset(from),
                control2: offset(to),
                to,
            });
            gaps.next();
        }
        if start.is_none() {
            let Some(p) = point(end) else { return false };
            out.push(PathCommand::LineTo(p));
        }
        previous = Some(b);
        distance = end;
    }
    !out.is_empty() && start.is_none()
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
        assert!(bridge_path(
            &commands,
            &[gap],
            ViewportTransform::default(),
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
