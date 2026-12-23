use super::{Wire, edge_ink_palette, opacity};
use crate::backend::{Bounds, Hsla, PathBuilder, Pixels, Window};
use crate::{CanvasAppearance, EdgeStyle, StrokeCap};
use jellyflow::{
    CanvasView, EdgeCrossingGap, EdgeInkInput, EdgeKind, EdgePaintItem, EdgePaintPlan,
    EdgeVisualOptions, ForkTrunkPaintItem, ForkWingAccumulator, InteractionPresentation,
    MAX_VISIBLE_DASHES, RibbonScratch, ViewEdgeId, ViewPoint, ViewRect, ViewportTransform,
    resolve_edge_visual_spec, ribbon_outline_polygon_into,
    stroke::ribbon::solve_ribbon_sections_with_scratch, walk_visible_stroke_runs,
};
use rustc_hash::FxHashMap;

use super::stroke::{add_outline, ribbon_builder, screen_length, stroke_clip};

pub(super) fn paint_fork_trunks(
    plan: &EdgePaintPlan,
    appearance: &CanvasAppearance,
    zoom: f32,
    style: impl Fn(usize, &EdgePaintItem) -> EdgeStyle,
    mut paint: impl FnMut(&[ForkTrunkPaintItem], Hsla, f32),
) {
    if plan.fork_trunks.is_empty() {
        return;
    }
    let palette = edge_ink_palette(&appearance.theme);
    // A wing can span both paint layers. Resolve its base stroke before hover and cut feedback.
    let mut wings = ForkWingAccumulator::new();
    for (index, item) in plan
        .resting_edges
        .iter()
        .chain(&plan.elevated_edges)
        .enumerate()
    {
        if !item.has_fork_trunk {
            continue;
        }
        let style = style(index, item);
        let mut color = style
            .color
            .unwrap_or_else(|| palette.base_color(item.kind, item.proxied));
        color.a =
            opacity(color.a) * opacity(style.opacity.unwrap_or(1.0)) * opacity(item.lod_opacity);
        let base_width = style
            .width
            .filter(|w| w.is_finite() && *w > 0.0)
            .unwrap_or(appearance.edge_stroke_width);
        let Some(spec) =
            resolve_edge_visual_spec(EdgeVisualOptions::new(item.kind, zoom, base_width))
        else {
            continue;
        };
        let width = spec.resting_width_px;
        wings.record_edge_item(item, color, width);
    }
    // Composite overlapping caps once per wing, in first appearance order.
    let mut groups = Vec::<Vec<ForkTrunkPaintItem>>::new();
    let mut indices = FxHashMap::default();
    for trunk in &plan.fork_trunks {
        let index = *indices
            .entry((trunk.parent, trunk.side))
            .or_insert_with(|| {
                groups.push(Vec::new());
                groups.len() - 1
            });
        groups[index].push(*trunk);
    }
    for group in groups {
        let (mut color, width, dimmed) = wings.resolve(
            group[0].parent,
            group[0].side,
            appearance.theme.edge_structural,
            resolve_edge_visual_spec(EdgeVisualOptions::new(
                EdgeKind::Structural,
                zoom,
                appearance.edge_stroke_width,
            ))
            .map_or(0.0, |spec| spec.resting_width_px),
        );
        if dimmed {
            color.a *= opacity(appearance.chrome.dimmed_edge_opacity);
        }
        paint(&group, color, width);
    }
}

pub(super) fn fork_path(
    trunks: &[ForkTrunkPaintItem],
    bounds: Bounds<Pixels>,
    viewport: ViewportTransform,
    width: f32,
    scratch: &mut RibbonScratch,
    outline: &mut Vec<ViewPoint>,
) -> PathBuilder {
    let mut builder = ribbon_builder();
    let clip = stroke_clip(bounds, width);
    for trunk in trunks {
        let (Some(a), Some(b)) = (
            viewport.screen_point_for_canvas(trunk.start),
            viewport.screen_point_for_canvas(trunk.end),
        ) else {
            continue;
        };
        let length = screen_length(a, b);
        walk_visible_stroke_runs(
            &[(a, b, length)],
            0.0..length,
            clip,
            &[],
            None,
            0.,
            MAX_VISIBLE_DASHES,
            |run| {
                solve_ribbon_sections_with_scratch(
                    run,
                    StrokeCap::Round,
                    |_| width * 0.5,
                    |sections| {
                        ribbon_outline_polygon_into(sections, outline);
                        add_outline(&mut builder, bounds.origin, outline);
                    },
                    scratch,
                );
            },
        );
    }
    builder
}

#[derive(Default)]
pub(in crate::shared) struct ResolvedEdgeStyles {
    // Resting edges, elevated edges, then brackets. Empty without a resolver.
    pub items: Vec<EdgeStyle>,
    pub preview: Option<EdgeStyle>,
}

pub(in crate::shared) struct EdgePaintContext<'a> {
    pub bounds: Bounds<Pixels>,
    pub view: &'a CanvasView,
    pub plan: &'a EdgePaintPlan,
    pub exiting: &'a [jellyflow::ExitingEdgeItem],
    pub presentation: &'a InteractionPresentation,
    pub appearance: &'a CanvasAppearance,
    pub resolved_styles: &'a ResolvedEdgeStyles,
    pub label_rects: &'a jellyflow::paint::EdgeLabelPassScratch,
    pub scratch: &'a mut super::StrokeBuffers,
    pub edge_anim_phase: f32,
    pub reduce_motion: bool,
}

/// Paints Phase B edges and brackets. Returns whether visible ink requests another animation frame.
pub(in crate::shared) fn paint_edges(context: EdgePaintContext<'_>, window: &mut Window) -> bool {
    let EdgePaintContext {
        bounds,
        view,
        plan,
        exiting,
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
    paint_fork_trunks(
        plan,
        appearance,
        viewport.zoom,
        |index, _| style_at(index),
        |trunks, color, width| {
            if let Ok(path) = fork_path(
                trunks,
                bounds,
                viewport,
                width,
                &mut scratch.ribbon,
                &mut scratch.outline,
            )
            .build()
            {
                window.paint_path(path, color);
            }
        },
    );
    let mut paint = |path: jellyflow::EdgePathView<'_>,
                     input: EdgeInkInput<Hsla>,
                     labels: &[ViewRect],
                     gaps: &[EdgeCrossingGap]| {
        if let Some(wire) = Wire::resolve(
            input
                .with_dimmed_edge_opacity(dim_opacity)
                .with_motion(reduce_motion, f64::from(edge_anim_phase)),
            &palette,
        ) {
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
            if let Some(path) = plan.path(item, view) {
                let labels = match item.view_edge {
                    ViewEdgeId::Authored(id) => label_rects.knockouts_for_edge(id),
                    ViewEdgeId::Structural(_) => &[],
                };
                paint(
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
