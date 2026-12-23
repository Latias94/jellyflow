use super::{Wire, opacity, positive};
use crate::backend::{Bounds, Hsla, PathBuilder, Pixels, Window};
use crate::{CanvasAppearance, EdgeHalo, EdgeStyle, StrokeCap};
use jellyflow::{
    CanvasView, EdgeCrossingGap, EdgeKind, EdgeMarkerKind, EdgePaintItem, EdgePaintPlan,
    EdgeVisualOptions, EdgeVisualRole, ForkTrunkPaintItem, ForkWingAccumulator,
    InteractionPresentation, MAX_VISIBLE_DASHES, RibbonScratch, SummaryBracketPaintItem,
    ViewEdgeId, ViewPoint, ViewRect, ViewportTransform, resolve_edge_visual_spec,
    resolve_edge_visual_state, resolve_summary_bracket_visual_state, ribbon_outline_polygon_into,
    stroke::ribbon::solve_ribbon_sections_with_scratch, walk_visible_stroke_runs,
};
use rustc_hash::FxHashMap;

use super::stroke::{add_outline, ribbon_builder, screen_length, stroke_clip};

fn base_color(kind: EdgeKind, proxied: bool, appearance: &CanvasAppearance) -> Hsla {
    let theme = &appearance.theme;
    if proxied {
        return theme.edge_proxied;
    }
    match kind {
        EdgeKind::Structural => theme.edge_structural,
        EdgeKind::Flow => theme.edge_flow,
        EdgeKind::Reference => theme.edge_reference,
    }
}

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
            .unwrap_or_else(|| base_color(item.kind, item.proxied, appearance));
        color.a =
            opacity(color.a) * opacity(style.opacity.unwrap_or(1.0)) * opacity(item.lod_opacity);
        let Some(spec) = resolve_edge_visual_spec(EdgeVisualOptions::new(
            item.kind,
            zoom,
            style.width.unwrap_or(appearance.edge_stroke_width),
        )) else {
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

    for edge in exiting {
        let (wire, _) = styled_wire(
            StrokeState {
                kind: edge.kind,
                ..Default::default()
            },
            EdgeStyle::default().with_opacity(edge.opacity),
            appearance,
            viewport.zoom,
            true,
            0.,
        );
        wire.paint(
            bounds,
            viewport,
            edge.path.as_ref().into(),
            (&[], &[]),
            scratch,
            window,
        );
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
                     state,
                     style,
                     labels: &[ViewRect],
                     gaps: &[EdgeCrossingGap]| {
        let (wire, animated) = styled_wire(
            state,
            style,
            appearance,
            viewport.zoom,
            reduce_motion,
            edge_anim_phase,
        );
        any_animated |=
            wire.paint(bounds, viewport, path, (labels, gaps), scratch, window) && animated;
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
                    StrokeState::edge(item, presentation),
                    style_at(offset + index),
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
                    StrokeState::bracket(item),
                    style_at(bracket_start + index),
                    &[],
                    &[],
                );
            }
        }
    }
    any_animated
}

#[derive(Default)]
pub(super) struct StrokeState {
    kind: EdgeKind,
    proxied: bool,
    role: EdgeVisualRole,
    source_marker: EdgeMarkerKind,
    target_marker: EdgeMarkerKind,
    target_marker_backoff_px: f32,
    simplified_lod: bool,
    hide_markers: bool,
    lod_opacity: Option<f32>,
    optical: Option<(f32, f32)>,
}

impl StrokeState {
    pub(super) fn edge(item: &EdgePaintItem, presentation: &InteractionPresentation) -> Self {
        Self {
            kind: item.kind,
            proxied: item.proxied,
            role: resolve_edge_visual_state(item, presentation),
            source_marker: item.source_marker,
            target_marker: item.target_marker,
            target_marker_backoff_px: item.target_marker_backoff_px,
            simplified_lod: item.simplified_lod,
            hide_markers: item.hide_markers,
            lod_opacity: Some(item.lod_opacity),
            optical: Some((item.hover_progress, item.emphasis_dim)),
        }
    }

    pub(super) fn bracket(item: &SummaryBracketPaintItem) -> Self {
        Self {
            kind: EdgeKind::Structural,
            role: resolve_summary_bracket_visual_state(item),
            optical: Some((item.hover_progress, item.emphasis_dim)),
            ..Self::default()
        }
    }
}

pub(super) fn styled_wire(
    item: StrokeState,
    mut custom_style: EdgeStyle,
    appearance: &CanvasAppearance,
    zoom: f32,
    reduce_motion: bool,
    edge_anim_phase: f32,
) -> (Wire, bool) {
    let theme = &appearance.theme;
    let mut options = EdgeVisualOptions::new(
        item.kind,
        zoom,
        custom_style.width.unwrap_or(appearance.edge_stroke_width),
    )
    .with_role(item.role)
    .with_proxied(item.proxied)
    .with_reduce_motion(reduce_motion);
    if let Some((hover, dim)) = item.optical {
        options = options.with_hover_progress(hover).with_emphasis_dim(dim);
    }
    options.end_width_px = custom_style.end_width;
    options.dash = if item.simplified_lod {
        Some(None)
    } else {
        custom_style.dash
    };
    options.animated = custom_style.animated.unwrap_or(false) && !item.simplified_lod;
    options.speed_px_per_sec = custom_style.speed.unwrap_or(36.0);
    options.elapsed_secs = f64::from(edge_anim_phase);
    let spec = resolve_edge_visual_spec(options).unwrap_or_else(|| {
        let mut fallback = EdgeVisualOptions::default();
        fallback.kind = item.kind;
        fallback.role = item.role;
        fallback.proxied = item.proxied;
        fallback.dash = options.dash;
        fallback.animated = options.animated;
        fallback.speed_px_per_sec = options.speed_px_per_sec;
        fallback.elapsed_secs = options.elapsed_secs;
        fallback.reduce_motion = reduce_motion;
        resolve_edge_visual_spec(fallback).expect("valid default visual spec")
    });
    let base_opacity =
        opacity(custom_style.opacity.unwrap_or(1.0)) * opacity(item.lod_opacity.unwrap_or(1.0));
    let dim = item.optical.map_or(
        f32::from(item.role == EdgeVisualRole::Dimmed),
        |(_, dim)| opacity(dim),
    );
    custom_style.opacity =
        Some(base_opacity * ((1. - dim) + dim * opacity(appearance.chrome.dimmed_edge_opacity)));
    let feedback = match item.role {
        EdgeVisualRole::KnifeCut => Some(theme.cut_edge),
        EdgeVisualRole::SpliceTarget => Some(theme.drop_splice),
        EdgeVisualRole::AttachTarget { .. } => Some(theme.drop_attach),
        _ => None,
    };
    let color = feedback
        .or(custom_style.color)
        .unwrap_or_else(|| match item.role {
            EdgeVisualRole::Selected => theme.edge_selected,
            EdgeVisualRole::Hovered => theme.edge_hover,
            _ => base_color(item.kind, item.proxied, appearance),
        });
    let target_color = custom_style.target_color.filter(|_| feedback.is_none());
    if feedback.is_some() {
        custom_style.marker_color = None;
        custom_style.source_marker_color = None;
        custom_style.target_marker_color = None;
    }
    let halo = (spec.halo_alpha > 0.0).then_some(
        EdgeHalo::new(Hsla {
            a: opacity(color.a) * spec.halo_alpha,
            ..color
        })
        .with_width(spec.halo_width_px),
    );
    if item.simplified_lod {
        custom_style = custom_style.with_solid().with_animated(false);
    }
    let wire = Wire {
        style: custom_style,
        bg_fill: theme.background,
        color,
        target: target_color,
        width: spec.width_px,
        end_width: positive(custom_style.end_width).map(|_| spec.end_width_px),
        halo,
        dash: spec.dash,
        phase: 0.,
        source_marker: item.source_marker,
        target_marker: item.target_marker,
        target_marker_backoff: item.target_marker_backoff_px,
        hide_markers: item.hide_markers,
        simplified: item.simplified_lod,
    };
    wire.finalize_ink(spec.moving, spec.phase_px)
}

#[test]
fn implicit_dashes_require_motion_but_authored_and_reference_dashes_survive() {
    let appearance = CanvasAppearance::default();
    let resolve = |kind, role, style| {
        let state = StrokeState {
            kind,
            role,
            ..Default::default()
        };
        let (wire, animated) = styled_wire(state, style, &appearance, 1., false, 1.);
        (wire.dash, animated)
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
    let appearance = CanvasAppearance::default();
    let resolve = |target| {
        styled_wire(
            StrokeState {
                target_marker: EdgeMarkerKind::Arrow,
                target_marker_backoff_px: 2.5,
                ..StrokeState::default()
            },
            EdgeStyle::default()
                .with_taper(24.0, 8.0)
                .with_source_marker(EdgeMarkerKind::Bar)
                .with_target_marker(target)
                .with_endpoint_backoff(0.0, 3.0),
            &appearance,
            1.0,
            false,
            0.0,
        )
        .0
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
                            let (wire, animated) = styled_wire(
                                StrokeState {
                                    kind,
                                    role,
                                    proxied,
                                    ..Default::default()
                                },
                                style,
                                &appearance,
                                zoom,
                                reduce_motion,
                                0.375,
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
                                (wire.width, wire.end_width),
                                (spec.width_px, Some(spec.end_width_px))
                            );
                            assert_eq!(
                                (wire.dash, wire.phase, animated),
                                (spec.dash, spec.phase_px, spec.moving)
                            );
                            assert_eq!(
                                wire.halo().map_or(0., |halo| halo.width_px),
                                spec.halo_width_px
                            );
                            if reduce_motion && kind == EdgeKind::Flow && !proxied && dash.is_none()
                            {
                                assert_eq!((wire.dash, wire.phase, animated), (None, 0., false));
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
        CanvasEngine, CanvasPoint, CanvasProfile, Edge, EdgeLodPolicy, Graph, Node, Selection,
        ViewSize,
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
        let (wire, animated) = styled_wire(
            StrokeState::edge(item, &frame.presentation),
            style,
            &CanvasAppearance::default(),
            frame.viewport.zoom,
            false,
            0.5,
        );
        assert_eq!(wire.color.a, color.a * 0.5 * item.lod_opacity);
        if selected {
            assert_eq!(wire.dash, Some((6., 3.)));
            assert!(animated);
            assert_eq!(wire.target_marker, EdgeMarkerKind::Arrow);
        } else {
            assert_eq!(item.lod_opacity, 0.45);
            assert_eq!((wire.dash, wire.phase, animated), (None, 0., false));
            assert_eq!(
                (wire.source_marker, wire.target_marker),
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
