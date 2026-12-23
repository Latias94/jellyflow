use super::*;

use super::markers::marker;
use jellyflow::{
    EdgeStrokeInterval, EdgeVisualOptions, EdgeVisualRole, EdgeVisualSpec,
    resolve_edge_stroke_interval_with_cap, resolve_edge_visual_spec, resolve_edge_visual_state,
    resolve_summary_bracket_visual_state, sample_polyline_marker_pose_with_tangent,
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
                let splice = presentation.is_edge_splice_target(item.view_edge);
                let target = EdgeStyleTarget::Edge {
                    view_edge: item.view_edge,
                    source: item.source,
                    target: item.target,
                    effective_source: item.effective_source,
                    effective_target: item.effective_target,
                    branch_depth: item.branch_depth,
                    root_branch: item.root_branch,
                    kind: item.kind,
                    proxied: item.proxied,
                    marked_for_cut: role == EdgeVisualRole::KnifeCut,
                    splice_target: splice,
                    selected: item.selected,
                    hovered: item.hovered,
                    emphasis: item.emphasis,
                };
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
                let opacity = finite_opacity(style.opacity, 1.0) * item.lod_opacity;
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
                let bounds = target
                    .authored_edge()
                    .map_or(&[][..], |id| labels.knockouts_for_edge(id));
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
                let target = EdgeStyleTarget::SummaryBracket {
                    summary_node: item.summary_node,
                    parent: item.parent,
                    branch_depth: item.branch_depth,
                    root_branch: item.root_branch,
                    selected: item.selected,
                    hovered: item.hovered,
                    emphasis: item.emphasis,
                };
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
                        finite_opacity(style.opacity, 1.0)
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
        let target = EdgeStyleTarget::ConnectionPreview {
            from_port: wire.from.anchor.port_id(),
            target_port: wire
                .target
                .as_ref()
                .and_then(|(end, _)| end.anchor.port_id()),
            kind: wire.kind,
        };
        let role = EdgeVisualRole::Default;
        let mut style = callbacks.resolve_edge_style(source, target, role);
        let valid = wire
            .target
            .as_ref()
            .map(|(_, decision)| decision.is_allowed());
        if let Some(valid) = valid {
            style.color = Some(if valid { theme.valid } else { theme.invalid });
            style.target_color = None;
            style.animated &= valid;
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
        ink.apply_opacity(finite_opacity(style.opacity, 1.0));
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
        options.animated = style.animated;
        options.end_width_px = style.end_width;
        options.speed_px_per_sec = style.speed;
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
        style.animated = spec.moving;
        Ink {
            style,
            start,
            end,
            width: spec.width_px,
            end_width: spec.end_width_px,
            dash: spec.dash,
            halo: style.halo.unwrap_or_else(|| {
                (spec.halo_alpha > 0.0).then(|| {
                    EdgeHalo::new(start.gamma_multiply(spec.halo_alpha), spec.halo_width_px)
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
        let start = interval.source_tip_px;
        let end = interval.target_tip_px;
        let source_metrics = interval.source_metrics;
        let target_metrics = interval.target_metrics;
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
        let animated = ink.style.animated
            && has_visible_geometry
            && (ink.start.a() > 0
                || ink.end.a() > 0
                || ink
                    .halo
                    .is_some_and(|h| h.color.a() > 0 && h.width_px.is_finite() && h.width_px > 0.));
        if !source_metrics.is_visible() && !target_metrics.is_visible() {
            return animated;
        }
        for (from_start, tip_dist, color, kind, metrics, width) in [
            (
                true,
                start,
                ink.style
                    .source_marker_color
                    .or(ink.style.marker_color)
                    .unwrap_or(ink.start),
                source_kind,
                source_metrics,
                ink.width,
            ),
            (
                false,
                end,
                ink.style
                    .target_marker_color
                    .or(ink.style.marker_color)
                    .unwrap_or(ink.end),
                target_kind,
                target_metrics,
                ink.end_width,
            ),
        ] {
            if !metrics.is_visible() {
                continue;
            }
            // Keep analytical cubic endpoint directions. The sampler handles degenerate controls.
            let tangent = match (from_start, commands) {
                (
                    true,
                    [
                        PathCommand::MoveTo(p),
                        PathCommand::CubicTo { control1: q, .. },
                        ..,
                    ],
                )
                | (
                    false,
                    [
                        ..,
                        PathCommand::CubicTo {
                            control2: p, to: q, ..
                        },
                    ],
                ) => Some(ViewPoint::new(q.x - p.x, q.y - p.y)),
                _ => None,
            };
            if let Some(mut pose) = sample_polyline_marker_pose_with_tangent(
                segments, start, end, tip_dist, from_start, metrics, tangent,
            ) {
                pose.tip.x += self.projection.rect.min.x;
                pose.tip.y += self.projection.rect.min.y;
                shapes.extend(marker(self.clip, kind, pose, color, ink.marker_fill, width));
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
        crate::CanvasChromeStyle::default().dimmed_edge_opacity,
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
