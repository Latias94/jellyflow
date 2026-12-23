use super::*;

use super::markers::marker;
use jellyflow::{
    EdgeStrokeInterval, EdgeVisualOptions, EdgeVisualRole, EdgeVisualSpec,
    halo_total_extra_width_px, resolve_edge_marker_poses, resolve_edge_stroke_interval_with_cap,
    resolve_edge_visual_spec, resolve_edge_visual_state, resolve_summary_bracket_visual_state,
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
                let default = if item.proxied {
                    theme.proxied
                } else {
                    match item.kind {
                        EdgeKind::Structural => theme.structural,
                        EdgeKind::Reference => theme.reference,
                        _ => theme.flow,
                    }
                };
                let mut style = callbacks.resolve_edge_style(source, target, role);
                if item.simplified_lod {
                    style.dash = Some(None);
                }
                let options =
                    EdgeVisualOptions::new(item.kind, zoom, base_width(style.width, default_width))
                        .with_role(role)
                        .with_proxied(item.proxied)
                        .with_hover_progress(item.hover_progress)
                        .with_emphasis_dim(item.emphasis_dim);
                let Some(spec) = self.visual_spec(style, options) else {
                    continue;
                };
                let opacity = finite_opacity(style.opacity.unwrap_or(1.0), 1.0) * item.lod_opacity;
                let resting_color = style.color.unwrap_or(default).gamma_multiply(opacity);
                self.batch
                    .wings
                    .record_edge_item(item, resting_color, spec.resting_width_px);
                let mut ink = self.ink(style, spec, role, default);
                if item.hide_markers {
                    ink.style.source_marker = None;
                    ink.style.target_marker = None;
                } else {
                    ink.markers = [item.source_marker, item.target_marker];
                    ink.target_backoff = item.target_marker_backoff_px;
                }
                let dim = finite_opacity(item.emphasis_dim, 0.0);
                ink.apply_opacity(
                    opacity * egui::lerp(1.0..=dimmed_opacity(&self.appearance), dim),
                );
                let bounds = authored_edge.map_or(&[][..], |id| labels.knockouts_for_edge(id));
                animated |= self.path(
                    path.commands,
                    &ink,
                    bounds,
                    spec.phase_px,
                    item.simplified_lod,
                    plan.crossing_gaps(item),
                );
            }
            for item in &plan.summary_brackets {
                if item.is_elevated() != elevated {
                    continue;
                }
                let target = EdgeStyleTarget::from_summary_bracket(item);
                let role = resolve_summary_bracket_visual_state(item);
                let style = callbacks.resolve_edge_style(source, target, role);
                let options = EdgeVisualOptions::new(
                    EdgeKind::Structural,
                    zoom,
                    base_width(style.width, default_width),
                )
                .with_role(role)
                .with_hover_progress(item.hover_progress)
                .with_emphasis_dim(item.emphasis_dim);
                if let Some(spec) = self.visual_spec(style, options) {
                    let mut ink = self.ink(style, spec, role, theme.structural);
                    ink.apply_opacity(
                        finite_opacity(style.opacity.unwrap_or(1.0), 1.0)
                            * egui::lerp(
                                1.0..=dimmed_opacity(&self.appearance),
                                finite_opacity(item.emphasis_dim, 0.),
                            ),
                    );
                    if let Some(path) = plan.bracket_path(item) {
                        animated |= self.path(path.commands, &ink, &[], spec.phase_px, false, &[]);
                    }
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
                color = color.gamma_multiply(dimmed_opacity(&self.appearance));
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
        let theme = self.appearance.theme;
        let target = EdgeStyleTarget::ConnectionPreview(wire.clone());
        let role = EdgeVisualRole::Default;
        let mut style = callbacks.resolve_edge_style(source, target, role);
        let valid = wire
            .target
            .as_ref()
            .map(|(_, decision)| decision.is_allowed());
        if let Some(valid) = valid {
            style.color = Some(if valid { theme.valid } else { theme.invalid });
            style.target_color = None;
            if !valid {
                style.animated = Some(false);
            }
        }
        let options = EdgeVisualOptions::new(
            wire.kind,
            self.projection.viewport.zoom,
            style.width.unwrap_or(2.0),
        )
        .with_dash(6.0, 4.0);
        let Some(spec) = self.visual_spec(style, options) else {
            return false;
        };
        let mut ink = self.ink(style, spec, role, theme.accent);
        ink.apply_opacity(finite_opacity(style.opacity.unwrap_or(1.0), 1.0));
        let animated = self.path(&path.commands, &ink, &[], spec.phase_px, false, &[]);
        painter.extend(self.batch.shapes.drain(..));
        animated
    }

    fn visual_spec(
        &self,
        style: EdgeStyle,
        mut options: EdgeVisualOptions,
    ) -> Option<EdgeVisualSpec> {
        options.dash = style.dash.or(options.dash);
        options.animated = style.animated.unwrap_or(options.animated);
        options.end_width_px = style.end_width;
        if let Some(speed) = style.speed {
            options.speed_px_per_sec = speed;
        }
        options.elapsed_secs = self.time;
        resolve_edge_visual_spec(options.with_reduce_motion(self.reduce_motion))
    }

    fn ink(
        &self,
        mut style: EdgeStyle,
        spec: EdgeVisualSpec,
        role: EdgeVisualRole,
        default: Color32,
    ) -> Ink {
        let theme = self.appearance.theme;
        let feedback = match role {
            EdgeVisualRole::KnifeCut => Some(theme.cut),
            EdgeVisualRole::SpliceTarget => Some(theme.valid),
            EdgeVisualRole::AttachTarget { .. } => Some(theme.accent),
            _ => None,
        };
        let selected = matches!(role, EdgeVisualRole::Selected | EdgeVisualRole::Hovered);
        let start =
            feedback
                .or(style.color)
                .unwrap_or(if selected { theme.accent } else { default });
        let end = feedback.or(style.target_color).unwrap_or(start);
        if feedback.is_some() {
            style.marker_color = None;
            style.source_marker_color = None;
            style.target_marker_color = None;
        }
        style.animated = Some(spec.moving);
        Ink {
            style,
            start,
            end,
            width: spec.width_px,
            end_width: spec.end_width_px,
            dash: spec.dash,
            halo: style.halo.unwrap_or_else(|| {
                (spec.halo_alpha > 0.0).then(|| {
                    EdgeHalo::new(start)
                        .with_width(spec.halo_width_px)
                        .with_opacity(spec.halo_alpha)
                })
            }),
            marker_fill: theme.background,
            markers: [EdgeMarkerKind::None; 2],
            target_backoff: 0.0,
        }
    }

    fn path(
        &mut self,
        commands: &[PathCommand],
        ink: &Ink,
        labels: &[ViewRect],
        phase: f64,
        simplified: bool,
        crossings: &[jellyflow::EdgeCrossingGap],
    ) -> bool {
        let EdgeBatch {
            shapes,
            walk,
            scratch,
            ..
        } = self.batch;
        let Some(total) = jellyflow::stroke::flatten_edge_path_to_screen_into(
            commands,
            self.projection.viewport,
            if simplified { 2. } else { 0.1 },
            walk,
        ) else {
            return false;
        };
        jellyflow::resolve_crossing_arc_gaps_into(total, crossings, &mut walk.gaps);
        let segments = &walk.screen_segments;
        let source_kind = ink.style.source_marker.unwrap_or(ink.markers[0]);
        let target_kind = ink.style.target_marker.unwrap_or(ink.markers[1]);
        let Some(interval) = ink.stroke_interval(
            total,
            self.projection.viewport.zoom,
            source_kind,
            target_kind,
        ) else {
            return false;
        };
        let has_visible_geometry = !interval.shaft.is_empty()
            && ribbon::paint(
                shapes,
                self.clip,
                segments,
                &interval,
                scratch,
                ribbon::RibbonPaintStyle {
                    debug_knockouts: self.debug_knockouts.as_mut(),
                    gaps: &walk.gaps,
                    pixels_per_point: self.pixels_per_point,
                    ink,
                    phase,
                    labels,
                    origin: self.projection.rect.min,
                    simplified,
                },
            );
        let animated = ink.style.animated.unwrap_or(false)
            && has_visible_geometry
            && (ink.start.a() > 0
                || ink.end.a() > 0
                || ink.halo.is_some_and(|h| {
                    h.color.gamma_multiply(finite_opacity(h.opacity, 1.0)).a() > 0
                        && halo_total_extra_width_px(h.width_px) > 0.
                }));
        if !interval.source_metrics.is_visible() && !interval.target_metrics.is_visible() {
            return animated;
        }
        let target_backoff = if target_kind == EdgeMarkerKind::None {
            0.0
        } else {
            ink.target_backoff.max(0.0)
        };
        let poses = resolve_edge_marker_poses(
            commands,
            segments,
            &interval,
            None,
            self.projection.viewport.zoom,
            (
                ink.style.source_backoff_px.max(0.0),
                ink.style.target_backoff_px.max(0.0) + target_backoff,
            ),
        );
        let cap = ink.style.cap.unwrap_or_default();
        for (pose, color, kind, width) in [
            (
                poses[0],
                ink.style
                    .source_marker_color
                    .or(ink.style.marker_color)
                    .unwrap_or(ink.start),
                source_kind,
                ink.width,
            ),
            (
                poses[1],
                ink.style
                    .target_marker_color
                    .or(ink.style.marker_color)
                    .unwrap_or(ink.end),
                target_kind,
                ink.end_width,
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
                    cap,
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

impl Ink {
    fn stroke_interval(
        &self,
        total: f64,
        zoom: f32,
        source: EdgeMarkerKind,
        target: EdgeMarkerKind,
    ) -> Option<EdgeStrokeInterval> {
        resolve_edge_stroke_interval_with_cap(
            total,
            f64::from(self.style.source_backoff_px),
            f64::from(self.style.target_backoff_px),
            zoom,
            self.style.marker_scale.unwrap_or(1.0),
            source,
            target,
            self.width,
            self.end_width,
            self.style.cap.unwrap_or_default(),
            self.target_backoff,
        )
    }

    fn apply_opacity(&mut self, opacity: f32) {
        self.start = self.start.gamma_multiply(opacity);
        self.end = self.end.gamma_multiply(opacity);
        self.marker_fill = self.marker_fill.gamma_multiply(opacity);
        if let Some(halo) = &mut self.halo {
            halo.color = halo.color.gamma_multiply(opacity);
        }
        for color in [
            &mut self.style.marker_color,
            &mut self.style.source_marker_color,
            &mut self.style.target_marker_color,
        ]
        .into_iter()
        .flatten()
        {
            *color = color.gamma_multiply(opacity);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::StrokeCap;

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
        let mut style = EdgeStyle::default()
            .with_target_marker(EdgeMarkerKind::Bar)
            .with_cap(StrokeCap::Butt);
        style.target_backoff_px = 28.0;
        let ink = Ink {
            style,
            halo: None,
            marker_fill: Color32::TRANSPARENT,
            width: 2.0,
            end_width: 2.0,
            start: Color32::RED,
            end: Color32::RED,
            dash: None,
            markers: [EdgeMarkerKind::None, EdgeMarkerKind::Bar],
            target_backoff: 0.0,
        };
        painter.path(&commands, &ink, &[], 0.0, false, &[]);
        // The shaft mesh is shapes[0], and the backed-off Bar marker is shapes[1].
        assert_eq!(painter.batch.shapes.len(), 2);
        let Shape::Mesh(bar_mesh) = &painter.batch.shapes[1] else {
            panic!("expected Bar marker mesh");
        };
        let mut walk = jellyflow::StrokeWalkScratch::default();
        let total = jellyflow::stroke::flatten_edge_path_to_screen_into(
            &commands,
            painter.projection.viewport,
            0.1,
            &mut walk,
        )
        .unwrap();
        let interval = ink
            .stroke_interval(total, 1.0, EdgeMarkerKind::None, EdgeMarkerKind::Bar)
            .unwrap();
        let expected_pose = resolve_edge_marker_poses(
            &commands,
            &walk.screen_segments,
            &interval,
            None,
            1.0,
            (0.0, 28.0),
        )[1]
        .unwrap();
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
