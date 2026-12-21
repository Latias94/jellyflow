use super::*;

use super::markers::marker;
use jellyflow::{
    EdgeStrokeInterval, EdgeVisualRole, StrokeCap, resolve_edge_stroke_interval,
    resolve_edge_visual_state, sample_polyline_marker_pose_with_tangent,
};

pub(crate) type LabelBounds = FxHashMap<jellyflow::EdgeId, Vec<ViewRect>>;

pub(crate) struct EdgePainter {
    pub projection: Projection,
    pub clip: Rect,
    pub appearance: CanvasAppearance,
    pub time: f64,
    pub reduce_motion: bool,
}

impl EdgePainter {
    pub fn edges<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        view: &CanvasView,
        plan: &EdgePaintPlan,
        presentation: &InteractionPresentation,
        callbacks: &mut FlowCanvasCallbacks<'_, S>,
        labels: &LabelBounds,
    ) -> (Vec<Shape>, bool) {
        let mut shapes = Vec::new();
        let mut animated = false;
        let theme = self.appearance.theme;
        let zoom = self.projection.viewport.zoom;
        let default_width = base_width(Some(self.appearance.edge_width), 2.0);
        let mut resolve = |target, default_color, dash| {
            let style = callbacks
                .edge_style
                .as_mut()
                .map_or_else(EdgeStyle::default, |resolve| resolve(source, target));
            let start = style.color.unwrap_or(default_color);
            let width = base_width(style.width, default_width);
            Ink {
                style,
                start,
                end: style.target_color.unwrap_or(start),
                width: scaled_width(width, zoom),
                end_width: scaled_width(base_width(style.end_width, width), zoom),
                dash,
                halo: style.halo.flatten(),
                marker_fill: theme.background,
                markers: [EdgeMarkerKind::None; 2],
                target_backoff: 0.0,
            }
        };
        // Reserve the back layer so even stateful resolvers run only once per branch.
        shapes.resize(plan.fork_trunks.len(), Shape::Noop);
        let mut wings = ForkWingAccumulator::new();
        for (elevated, edges) in [(false, &plan.resting_edges), (true, &plan.elevated_edges)] {
            for item in edges {
                let Some(path) = item.path.path(view) else {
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
                let mut ink = resolve(
                    target,
                    default,
                    if item.proxied {
                        Some((4., 4.))
                    } else if item.kind == EdgeKind::Reference {
                        Some((7., 5.))
                    } else {
                        None
                    },
                );
                ink.markers = [item.source_marker, item.target_marker];
                ink.target_backoff = item.target_marker_backoff_px;
                wings.record_edge_item(item, ink.start, ink.width);
                ink.apply_state(&self.appearance, role);
                let bounds = target
                    .authored_edge()
                    .and_then(|id| labels.get(&id))
                    .map_or(&[][..], Vec::as_slice);
                animated |= self.path(&mut shapes, path, ink, bounds);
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
                let mut ink = resolve(target, theme.structural, None);
                let role = if item.selected {
                    EdgeVisualRole::Selected
                } else if item.hovered {
                    EdgeVisualRole::Hovered
                } else {
                    match item.emphasis {
                        NodeEmphasis::Highlighted => EdgeVisualRole::Emphasized,
                        NodeEmphasis::Dimmed => EdgeVisualRole::Dimmed,
                        _ => EdgeVisualRole::Default,
                    }
                };
                ink.apply_state(&self.appearance, role);
                animated |= self.path(&mut shapes, &item.path, ink, &[]);
            }
        }
        let mut junctions = FxHashMap::default();
        for (slot, trunk) in plan.fork_trunks.iter().enumerate() {
            let key = (trunk.parent, trunk.side);
            let (mut color, width, dimmed) = wings.resolve(
                trunk.parent,
                trunk.side,
                theme.structural,
                scaled_width(default_width, zoom),
            );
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
                shapes[slot] = ribbon::trunk(from, to, stroke);
            }
        }
        for (slot, fork) in junctions.into_values() {
            shapes[slot] = fork.shape();
        }
        shapes.retain(|shape| !matches!(shape, Shape::Noop));
        (shapes, animated)
    }

    pub fn wire<S: GraphSource + ?Sized>(
        &self,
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
        let target = EdgeStyleTarget::Wire {
            from_port: wire.from.anchor.port_id(),
            target_port: wire
                .target
                .as_ref()
                .and_then(|(end, _)| end.anchor.port_id()),
            kind: wire.kind,
        };
        let style = callbacks
            .edge_style
            .as_mut()
            .map_or_else(EdgeStyle::default, |resolve| resolve(source, target));
        let valid = wire
            .target
            .as_ref()
            .map(|(_, decision)| decision.is_allowed());
        let color = match valid {
            Some(true) => theme.valid,
            Some(false) => theme.invalid,
            None => style.color.unwrap_or(theme.accent),
        };
        let mut shapes = Vec::new();
        let zoom = self.projection.viewport.zoom;
        let width = base_width(style.width, 2.0);
        let animated = self.path(
            &mut shapes,
            path,
            Ink {
                style,
                halo: style.halo.flatten(),
                marker_fill: theme.background,
                end_width: scaled_width(base_width(style.end_width, width), zoom),
                width: scaled_width(width, zoom),
                start: color,
                end: if valid.is_some() {
                    color
                } else {
                    style.target_color.unwrap_or(color)
                },
                dash: Some((6.0, 4.0)),
                markers: [EdgeMarkerKind::None; 2],
                target_backoff: 0.0,
            },
            &[],
        );
        painter.extend(shapes);
        animated
    }

    /// Paints the stroke and markers, returning whether the visible shaft needs another frame.
    fn path(
        &self,
        shapes: &mut Vec<Shape>,
        path: &EdgePath,
        mut ink: Ink,
        labels: &[ViewRect],
    ) -> bool {
        if !ink.width.is_finite()
            || !ink.end_width.is_finite()
            || ink.width.max(ink.end_width) <= 0.0
        {
            return false;
        }
        ink.width = ink.width.min(MAX_STROKE_WIDTH_PX);
        ink.end_width = ink.end_width.min(MAX_STROKE_WIDTH_PX);
        let Some(options) = EdgeFlattenOptions::new(0.1).for_zoom(self.projection.viewport.zoom)
        else {
            return false;
        };
        let Ok(flat) = flatten_edge_path(path, options) else {
            return false;
        };
        let segments: Vec<_> = flat
            .segments
            .iter()
            .filter_map(|segment| {
                let from = self.projection.canvas(segment.from)?;
                let to = self.projection.canvas(segment.to)?;
                let segment = stroke_segment(from, to);
                (segment.2 > 0.001 && segment.2.is_finite()).then_some(segment)
            })
            .collect();
        let total: f64 = segments.iter().map(|segment| segment.2).sum();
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
        let moving = ink.resolve_motion(self.reduce_motion);
        let phase = if moving {
            self.time * f64::from(ink.style.speed)
        } else {
            0.
        };
        let has_visible_geometry = !interval.shaft.is_empty()
            && ribbon::paint(
                shapes,
                self.clip,
                &segments,
                &ink,
                &interval,
                phase,
                labels,
                self.projection.rect.min,
            );
        let animated = moving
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
            let tangent = if from_start {
                path.source_tangent()
            } else {
                path.target_tangent()
            };
            if let Some(pose) = sample_polyline_marker_pose_with_tangent(
                &segments,
                start,
                end,
                tip_dist,
                from_start,
                metrics,
                tangent.map(|t| ViewPoint::new(t.x, t.y)),
            ) {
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

fn scaled_width(width: f32, zoom: f32) -> f32 {
    (width * zoom.sqrt()).clamp(1.0, MAX_STROKE_WIDTH_PX)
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
        let mut end_trim = f64::from(self.style.target_backoff_px.max(0.0));
        if target != EdgeMarkerKind::None {
            end_trim += f64::from(self.target_backoff.max(0.0));
        }
        let mut interval = resolve_edge_stroke_interval(
            total,
            f64::from(self.style.source_backoff_px.max(0.0)),
            end_trim,
            zoom,
            self.style.marker_scale.unwrap_or(1.0),
            source,
            target,
        )?;
        if self.style.line_cap.unwrap_or_default() != StrokeCap::Butt {
            let start_radius = f64::from(self.width) * 0.5;
            let radius_delta = f64::from(self.end_width - self.width) * 0.5;
            let slope = radius_delta / total;
            // Solve for the cap radius at the trimmed point, including any taper.
            let cap_trim = |distance: f64, inward_slope: f64| {
                let radius = start_radius + radius_delta * interval.progress(distance);
                radius / (1.0_f64 - inward_slope).max(f64::EPSILON)
            };
            let mut shaft = interval.shaft.clone();
            if matches!(source, EdgeMarkerKind::Bar | EdgeMarkerKind::Arrow)
                && interval.source_metrics.is_visible()
            {
                shaft.start = (shaft.start + cap_trim(shaft.start, slope)).min(shaft.end);
            }
            if matches!(target, EdgeMarkerKind::Bar | EdgeMarkerKind::Arrow)
                && interval.target_metrics.is_visible()
            {
                shaft.end = (shaft.end - cap_trim(shaft.end, -slope)).max(shaft.start);
            }
            interval.shaft = shaft;
        }
        Some(interval)
    }

    fn resolve_motion(&mut self, reduce_motion: bool) -> bool {
        let moving = self.style.animated
            && !reduce_motion
            && self.style.speed.is_finite()
            && self.style.speed.abs() > 1e-3;
        self.dash = self
            .style
            .dash
            .unwrap_or_else(|| {
                self.dash
                    .or(moving.then_some(DEFAULT_ANIMATED_DASH_PATTERN))
            })
            .and_then(sanitize_dash_pattern);
        moving && self.dash.is_some()
    }

    fn apply_state(&mut self, appearance: &CanvasAppearance, role: EdgeVisualRole) {
        use EdgeVisualRole::*;
        self.style.animated &= role.allows_dash_animation();
        let theme = appearance.theme;
        let (factor, halo_alpha) = match role {
            KnifeCut | SpliceTarget | AttachTarget { .. } => {
                let color = match role {
                    KnifeCut => theme.cut,
                    SpliceTarget => theme.valid,
                    _ => theme.accent,
                };
                self.start = color;
                self.end = color;
                self.style.marker_color = None;
                self.style.source_marker_color = None;
                self.style.target_marker_color = None;
                (1.55, 0.28)
            }
            Selected | Hovered => {
                if self.style.color.is_none() {
                    self.start = theme.accent;
                }
                if self.style.target_color.is_none() {
                    self.end = self.start;
                }
                (if role == Selected { 1.45 } else { 1.25 }, 0.24)
            }
            Emphasized => (1.15, 0.14),
            Dimmed => (1., 0.),
            _ => return,
        };
        self.width *= factor;
        self.end_width *= factor;
        if halo_alpha > 0. && self.style.halo.is_none() {
            self.halo = Some(EdgeHalo::new(self.start.gamma_multiply(halo_alpha), 5.5));
        }
        if role == Dimmed {
            let opacity = dimmed_opacity(appearance);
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
}
