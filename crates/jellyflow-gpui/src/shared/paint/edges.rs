use super::{Wire, edge_ink_palette};
use crate::backend::{Bounds, Hsla, Pixels, Window};
use crate::{CanvasAppearance, EdgeStyle};
use jellyflow::{
    CanvasView, EdgeCrossingGap, EdgeInkInput, EdgePaintPlan, InteractionPresentation, ViewEdgeId,
    ViewRect,
};
#[cfg(test)]
use jellyflow::{EdgeKind, EdgeVisualOptions, ViewportTransform, resolve_edge_visual_spec};

fn aggregate(
    groups: &mut jellyflow::TrunkStyleAccumulator<Hsla>,
    plan: &EdgePaintPlan,
    appearance: &CanvasAppearance,
    style: impl Fn(usize, &jellyflow::EdgePaintItem) -> EdgeStyle,
) {
    groups.clear();
    let palette = edge_ink_palette(&appearance.theme);
    for (i, item) in plan
        .resting_edges
        .iter()
        .chain(&plan.elevated_edges)
        .enumerate()
    {
        if item.trunk_group.is_some() {
            groups.record_edge_item(
                item,
                style(i, item),
                palette.base_color(item.kind, item.proxied),
                appearance.edge_stroke_width,
            );
        }
    }
}
#[cfg(test)]
pub(super) fn paint_fork_trunks(
    plan: &EdgePaintPlan,
    appearance: &CanvasAppearance,
    zoom: f32,
    style: impl Fn(usize, &jellyflow::EdgePaintItem) -> EdgeStyle,
    mut paint: impl FnMut(&[jellyflow::SharedTrunkPaintItem], Hsla, f32),
) {
    let mut groups = Default::default();
    aggregate(&mut groups, plan, appearance, style);
    for t in &plan.shared_trunks {
        let input = groups
            .resolve(t, EdgeStyle::default(), zoom, appearance.edge_stroke_width)
            .with_dimmed_edge_opacity(appearance.chrome.dimmed_edge_opacity);
        let mut wire = Wire::resolve(input, &edge_ink_palette(&appearance.theme)).unwrap();
        groups.finish_stem(t, &mut wire.0);
        paint(std::slice::from_ref(t), wire.0.start_color, wire.0.width_px);
    }
}
#[derive(Default)]
pub(in crate::shared) struct ResolvedEdgeStyles {
    // Resting edges, elevated edges, brackets, then shared trunks. Empty without a resolver.
    pub items: Vec<EdgeStyle>,
    pub preview: Option<EdgeStyle>,
}

impl ResolvedEdgeStyles {
    pub(in crate::shared) fn corridor_half_width(
        &self,
        frame: &jellyflow::FramePlan,
        appearance: &CanvasAppearance,
        scratch: &mut super::StrokeBuffers,
    ) -> f32 {
        let plan = &frame.edge_plan;
        let palette = edge_ink_palette(&appearance.theme);
        let zoom = frame.viewport.zoom;
        let width = appearance.edge_stroke_width;
        let style = |i: usize| self.items.get(i).copied().unwrap_or_default();
        let mut max = 0_f32;
        let groups = &mut scratch.groups;
        aggregate(groups, plan, appearance, |i, _| style(i));
        let start =
            plan.resting_edges.len() + plan.elevated_edges.len() + plan.summary_brackets.len();
        for (i, t) in plan.shared_trunks.iter().enumerate() {
            if let Some(mut wire) =
                Wire::resolve(groups.resolve(t, style(start + i), zoom, width), &palette)
            {
                groups.finish_stem(t, &mut wire.0);
                max = max.max(wire.0.corridor_half_width_px());
            }
        }
        for (i, item) in plan
            .resting_edges
            .iter()
            .chain(&plan.elevated_edges)
            .enumerate()
        {
            let input =
                EdgeInkInput::from_edge_item(item, &frame.presentation, style(i), zoom, width);
            if let Some(mut wire) = Wire::resolve(input, &palette) {
                groups.join_leg(item, &mut wire.0);
                max = max.max(wire.0.corridor_half_width_px());
            }
        }
        max
    }
}

pub(in crate::shared) struct EdgePaintContext<'a> {
    pub bounds: Bounds<Pixels>,
    pub view: &'a CanvasView,
    pub plan: &'a EdgePaintPlan,
    pub exiting_trunks: &'a [jellyflow::ExitingTrunkItem],
    pub exiting: &'a [jellyflow::ExitingEdgeItem],
    pub presentation: &'a InteractionPresentation,
    pub appearance: &'a CanvasAppearance,
    pub resolved_styles: &'a ResolvedEdgeStyles,
    pub label_rects: &'a jellyflow::paint::EdgeLabelPassScratch,
    pub scratch: &'a mut super::StrokeBuffers,
    pub edge_anim_phase: f32,
    pub reduce_motion: bool,
}

pub(super) fn adjacent_legs(plan: &EdgePaintPlan, index: usize) -> &[jellyflow::EdgePaintItem] {
    if index + 1 != plan.shared_trunks.len() {
        return &[];
    }
    let group = plan.shared_trunks[index].group;
    let len = plan
        .resting_edges
        .iter()
        .take_while(|e| e.trunk_group == Some(group))
        .count();
    &plan.resting_edges[..len]
}

/// Paints Phase B edges and brackets. Returns whether visible ink requests another animation frame.
pub(in crate::shared) fn paint_edges(context: EdgePaintContext<'_>, window: &mut Window) -> bool {
    let EdgePaintContext {
        bounds,
        view,
        plan,
        exiting,
        exiting_trunks,
        presentation,
        appearance,
        resolved_styles,
        label_rects,
        scratch,
        edge_anim_phase,
        reduce_motion,
    } = context;
    let viewport = view.viewport();
    if !viewport.is_valid() {
        return false;
    }
    let mut any_animated = false;

    let style_at = |index: usize| {
        resolved_styles
            .items
            .get(index)
            .copied()
            .unwrap_or_default()
    };

    let palette = edge_ink_palette(&appearance.theme);
    let dim_opacity = appearance.chrome.dimmed_edge_opacity;
    let mut groups = std::mem::take(&mut scratch.groups);
    groups.retain_exits(exiting_trunks);
    for ghost in exiting_trunks {
        let input = groups
            .exiting_input(ghost, viewport.zoom, appearance.edge_stroke_width)
            .with_dimmed_edge_opacity(dim_opacity);
        if let Some(mut wire) = Wire::resolve(input, &palette) {
            groups.finish_stem(&ghost.trunk, &mut wire.0);
            wire.0.tapered = true;
            wire.paint_commands(
                bounds,
                viewport,
                ghost.commands(),
                (&[], &[]),
                scratch,
                window,
            );
        }
    }
    for edge in exiting {
        let input =
            EdgeInkInput::from_exiting_edge(edge, viewport.zoom, appearance.edge_stroke_width)
                .with_dimmed_edge_opacity(dim_opacity);
        if let Some(wire) = Wire::resolve(input, &palette) {
            wire.paint(
                bounds,
                viewport,
                edge.path.as_ref().into(),
                (&[], &[]),
                scratch,
                window,
            );
        }
    }

    aggregate(&mut groups, plan, appearance, |i, _| style_at(i));
    let trunk_start =
        plan.resting_edges.len() + plan.elevated_edges.len() + plan.summary_brackets.len();
    // Only the last trunk and a contiguous prefix of the resting layer are
    // adjacent in painter order. Never lift a leg over intervening ink.
    let mut batched = 0;
    for (i, t) in plan.shared_trunks.iter().enumerate() {
        let adjacent = adjacent_legs(plan, i);
        let input = groups
            .resolve(
                t,
                style_at(trunk_start + i),
                viewport.zoom,
                appearance.edge_stroke_width,
            )
            .with_dimmed_edge_opacity(dim_opacity)
            .with_motion(reduce_motion, f64::from(edge_anim_phase));
        if let Some(mut wire) = Wire::resolve(input, &palette)
            && let Some(commands) = plan.trunk_commands(t)
        {
            groups.finish_stem(t, &mut wire.0);
            // Submit every arm to the same nonzero fill, including translucent tees.
            wire.0.tapered = true;
            if wire.0.start_color.a < 1. && !wire.0.has_gradient && !adjacent.is_empty() {
                scratch.composite = Some(super::stroke::ribbon_builder());
            }
            any_animated |= wire.paint_commands(
                bounds,
                viewport,
                commands,
                (&[], plan.trunk_crossing_gaps(t)),
                scratch,
                window,
            ) && wire.0.moving;
            if scratch.composite.is_some() {
                for (index, item) in adjacent.iter().enumerate() {
                    let input = EdgeInkInput::from_edge_item(
                        item,
                        presentation,
                        style_at(index),
                        viewport.zoom,
                        appearance.edge_stroke_width,
                    )
                    .with_dimmed_edge_opacity(dim_opacity)
                    .with_motion(reduce_motion, f64::from(edge_anim_phase));
                    let Some(mut leg) = Wire::resolve(input, &palette) else {
                        break;
                    };
                    if leg.0.start_color != wire.0.start_color
                        || leg.0.has_gradient
                        || leg.0.halo.is_some()
                    {
                        break;
                    }
                    let Some(path) = plan.path(item, view) else {
                        break;
                    };
                    groups.join_leg(item, &mut leg.0);
                    let labels = item
                        .authored_edge()
                        .map_or(&[][..], |id| label_rects.knockouts_for_edge(id));
                    any_animated |= leg.paint(
                        bounds,
                        viewport,
                        path,
                        (labels, plan.crossing_gaps(item)),
                        scratch,
                        window,
                    ) && leg.0.moving;
                    batched += 1;
                }
                if let Some(builder) = scratch.composite.take()
                    && let Ok(path) = builder.build()
                {
                    window.paint_path(path, wire.0.start_color);
                }
            }
        }
    }
    let mut paint = |item: Option<&jellyflow::EdgePaintItem>,
                     path: jellyflow::EdgePathView<'_>,
                     input: EdgeInkInput<Hsla>,
                     labels: &[ViewRect],
                     gaps: &[EdgeCrossingGap]| {
        if let Some(mut wire) = Wire::resolve(
            input
                .with_dimmed_edge_opacity(dim_opacity)
                .with_motion(reduce_motion, f64::from(edge_anim_phase)),
            &palette,
        ) {
            if let Some(item) = item {
                groups.join_leg(item, &mut wire.0);
            }
            any_animated |= wire.paint(bounds, viewport, path, (labels, gaps), scratch, window)
                && wire.0.moving;
        }
    };
    let elevated_start = plan.resting_edges.len();
    let bracket_start = elevated_start + plan.elevated_edges.len();
    for (elevated, offset, edges) in [
        (false, 0, &plan.resting_edges),
        (true, elevated_start, &plan.elevated_edges),
    ] {
        for (index, item) in edges.iter().enumerate() {
            if !elevated && index < batched {
                continue;
            }
            if let Some(path) = plan.path(item, view) {
                let labels = match item.view_edge {
                    ViewEdgeId::Authored(id) => label_rects.knockouts_for_edge(id),
                    ViewEdgeId::Structural(_) => &[],
                };
                paint(
                    Some(item),
                    path,
                    EdgeInkInput::from_edge_item(
                        item,
                        presentation,
                        style_at(offset + index),
                        viewport.zoom,
                        appearance.edge_stroke_width,
                    ),
                    labels,
                    plan.crossing_gaps(item),
                );
            }
        }
        for (index, item) in plan.summary_brackets.iter().enumerate() {
            if item.is_elevated() == elevated
                && let Some(path) = plan.bracket_path(item)
            {
                paint(
                    None,
                    path,
                    EdgeInkInput::from_summary_bracket(
                        item,
                        style_at(bracket_start + index),
                        viewport.zoom,
                        appearance.edge_stroke_width,
                    ),
                    &[],
                    &[],
                );
            }
        }
    }
    scratch.groups = groups;
    any_animated
}

#[cfg(test)]
pub(super) fn resolve_test_wire(
    input: EdgeInkInput<Hsla>,
    appearance: &CanvasAppearance,
) -> (Wire, bool) {
    let palette = edge_ink_palette(&appearance.theme);
    let wire = Wire::resolve(
        input.with_dimmed_edge_opacity(appearance.chrome.dimmed_edge_opacity),
        &palette,
    )
    .expect("valid edge ink");
    let moving = wire.0.moving;
    (wire, moving)
}

#[test]
fn implicit_dashes_require_motion_but_authored_and_reference_dashes_survive() {
    use jellyflow::EdgeVisualRole;
    let appearance = CanvasAppearance::default();
    let resolve = |kind, role, style| {
        let input = EdgeInkInput::new(kind, style, 1., appearance.edge_stroke_width)
            .with_role(role)
            .with_motion(false, 1.);
        let (wire, animated) = resolve_test_wire(input, &appearance);
        (wire.0.dash, animated)
    };
    let moving = EdgeStyle::default().with_animated(true).with_speed(20.);
    assert_eq!(
        resolve(EdgeKind::Flow, EdgeVisualRole::Default, moving),
        (Some(jellyflow::DEFAULT_ANIMATED_DASH_PATTERN), true)
    );
    for (role, style) in [
        (
            EdgeVisualRole::Default,
            moving.with_animated(true).with_speed(0.),
        ),
        (EdgeVisualRole::Dimmed, moving),
        (EdgeVisualRole::KnifeCut, moving),
    ] {
        assert_eq!(resolve(EdgeKind::Flow, role, style), (None, false));
        assert_eq!(
            resolve(EdgeKind::Flow, role, style.with_dash(6., 3.)),
            (Some((6., 3.)), false)
        );
        assert_eq!(
            resolve(EdgeKind::Reference, role, style),
            (Some((7., 5.)), false)
        );
    }
}

#[test]
fn resolved_marker_kinds_control_port_backoff_and_shaft_cap_trim() {
    use jellyflow::EdgeMarkerKind;
    let appearance = CanvasAppearance::default();
    let resolve = |target| {
        let style = EdgeStyle::default()
            .with_taper(24.0, 8.0)
            .with_source_marker(EdgeMarkerKind::Bar)
            .with_target_marker(target)
            .with_endpoint_backoff(0.0, 3.0);
        let input = EdgeInkInput::new(EdgeKind::Flow, style, 1.0, appearance.edge_stroke_width)
            .with_markers(EdgeMarkerKind::None, EdgeMarkerKind::Arrow, 2.5);
        resolve_test_wire(input, &appearance).0
    };
    let wire = resolve(EdgeMarkerKind::None);
    let interval = wire.stroke_interval(100.0, 1.0).unwrap();
    assert_eq!(interval.target_tip_px, 97.0);
    assert_eq!(interval.shaft.end, 97.0);

    let wire = resolve(EdgeMarkerKind::Arrow);
    let interval = wire.stroke_interval(100.0, 1.0).unwrap();
    assert_eq!(interval.target_tip_px, 94.5);
    let start = interval.shaft.start;
    let end = interval.shaft.end;
    let source_cap = start - f64::from(wire.radius_at(start, &interval, 0.0));
    let target_cap = end + f64::from(wire.radius_at(end, &interval, 0.0));
    assert!((source_cap - 1.5).abs() < 0.001);
    assert!((target_cap - 93.0).abs() < 0.001);
}

#[test]
fn edge_visual_contract_matches_core_across_roles_zooms_dashes_and_motion() {
    use jellyflow::EdgeVisualRole;
    let appearance = CanvasAppearance::default();
    for kind in [EdgeKind::Structural, EdgeKind::Flow, EdgeKind::Reference] {
        for role in [
            EdgeVisualRole::Default,
            EdgeVisualRole::KnifeCut,
            EdgeVisualRole::SpliceTarget,
            EdgeVisualRole::AttachTarget {
                label_slot: Some(1),
            },
            EdgeVisualRole::Selected,
            EdgeVisualRole::Hovered,
            EdgeVisualRole::Emphasized,
            EdgeVisualRole::Dimmed,
        ] {
            for zoom in [0.04, 0.3, 1.0, 8.0] {
                for reduce_motion in [false, true] {
                    for proxied in [false, true] {
                        for dash in [None, Some(Some((6., 3.))), Some(None)] {
                            let mut style = EdgeStyle::default()
                                .with_taper(5., 1.8)
                                .with_animated(true)
                                .with_speed(36.);
                            style.dash = dash;
                            let (wire, animated) = resolve_test_wire(
                                EdgeInkInput::new(kind, style, zoom, appearance.edge_stroke_width)
                                    .with_role(role)
                                    .with_proxied(proxied)
                                    .with_motion(reduce_motion, 0.375),
                                &appearance,
                            );
                            let mut options = EdgeVisualOptions::new(kind, zoom, 5.)
                                .with_role(role)
                                .with_proxied(proxied)
                                .with_end_width(1.8)
                                .with_animation(36., 0.375)
                                .with_reduce_motion(reduce_motion);
                            options.dash = dash;
                            let spec = resolve_edge_visual_spec(options).unwrap();
                            assert_eq!(
                                (wire.0.width_px, wire.0.tapered, wire.0.end_width_px),
                                (spec.width_px, true, spec.end_width_px)
                            );
                            assert_eq!(
                                (wire.0.dash, wire.0.phase_px, animated),
                                (spec.dash, spec.phase_px, spec.moving)
                            );
                            assert_eq!(wire.0.halo_extra_width_px(), spec.halo_width_px);
                            if reduce_motion && kind == EdgeKind::Flow && !proxied && dash.is_none()
                            {
                                assert_eq!(
                                    (wire.0.dash, wire.0.phase_px, animated),
                                    (None, 0., false)
                                );
                            }
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn adaptive_lod_controls_markers_opacity_simplification_and_animation() {
    use jellyflow::{
        CanvasEngine, CanvasPoint, CanvasProfile, Edge, EdgeLodPolicy, EdgeMarkerKind, Graph, Node,
        Selection, ViewSize,
    };
    let mut graph: Graph = Graph::new();
    let source = graph.add_node(Node::new("source", CanvasPoint::new(80., 80.), ()));
    let target = graph.add_node(Node::new("target", CanvasPoint::new(480., 180.), ()));
    let edge = graph.add_edge(Edge::between_nodes(source, target));
    for selected in [false, true] {
        let mut profile = CanvasProfile::default();
        profile.scene.edge_lod_policy = EdgeLodPolicy::adaptive();
        let mut engine = CanvasEngine::new(profile);
        engine.set_viewport(ViewportTransform::new(CanvasPoint::default(), 0.2).unwrap());
        if selected {
            let mut selection = Selection::default();
            selection.edges.insert(edge);
            engine.set_selection(&graph, selection);
        }
        let mount = engine.begin_frame(&graph, ViewSize::new(900., 640.));
        let frame = engine.finish_frame(&graph, mount, []);
        let item = frame
            .edge_plan
            .resting_edges
            .iter()
            .chain(&frame.edge_plan.elevated_edges)
            .next()
            .unwrap();
        assert_eq!(
            (item.simplified_lod, item.hide_markers),
            (!selected, !selected)
        );
        let color = crate::backend::hsla(0.4, 0.7, 0.5, 0.8);
        let style = EdgeStyle::default()
            .with_color(color)
            .with_opacity(0.5)
            .with_source_marker(EdgeMarkerKind::Bar)
            .with_target_marker(EdgeMarkerKind::Arrow)
            .with_dash(6., 3.)
            .with_animated(true);
        let appearance = CanvasAppearance::default();
        let (wire, animated) = resolve_test_wire(
            EdgeInkInput::from_edge_item(
                item,
                &frame.presentation,
                style,
                frame.viewport.zoom,
                appearance.edge_stroke_width,
            )
            .with_motion(false, 0.5),
            &appearance,
        );
        assert_eq!(wire.0.start_color.a, color.a * 0.5 * item.lod_opacity);
        if selected {
            assert_eq!(wire.0.dash, Some((6., 3.)));
            assert!(animated);
            assert_eq!(wire.0.target_marker, EdgeMarkerKind::Arrow);
        } else {
            assert_eq!(item.lod_opacity, 0.45);
            assert_eq!((wire.0.dash, wire.0.phase_px, animated), (None, 0., false));
            assert_eq!(
                (wire.0.source_marker, wire.0.target_marker),
                (EdgeMarkerKind::None, EdgeMarkerKind::None)
            );
            let original = frame.edge_plan.path(item, engine.view()).unwrap();
            let fine = super::stroke::screen_segments(frame.viewport, original).unwrap();
            let coarse =
                super::stroke::screen_segments_with_error(frame.viewport, original, 2.0).unwrap();
            assert!(!coarse.is_empty() && coarse.len() <= fine.len());
        }
    }
}
