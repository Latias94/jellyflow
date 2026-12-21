use super::{Wire, opacity, positive};
use crate::backend::{Bounds, Hsla, PathBuilder, Pixels, Window};
use crate::{CanvasAppearance, EdgeHalo, EdgeStyle, StrokeCap};
use jellyflow::{
    CanvasView, EdgeId, EdgeKind, EdgeMarkerKind, EdgePaintItem, EdgePaintPlan, EdgePath,
    EdgeVisualRole, ForkTrunkPaintItem, ForkWingAccumulator, InteractionPresentation,
    MAX_STROKE_WIDTH_PX, MAX_VISIBLE_DASHES, NodeEmphasis, NodeId, SummaryBracketPaintItem,
    ViewEdgeId, ViewRect, ViewportTransform, resolve_edge_visual_state, ribbon_outline_polygon,
    solve_ribbon_sections, walk_visible_stroke_runs,
};
use rustc_hash::FxHashMap;

use super::stroke::{add_outline, ribbon_builder, screen_length, stroke_clip};

pub(super) fn default_edge_width(appearance: &CanvasAppearance, zoom: f32) -> f32 {
    let width = positive(Some(appearance.edge_stroke_width)).unwrap_or(2.0);
    (width * zoom.sqrt()).clamp(1.25, 4.5)
}

fn scaled_width(width: f32, zoom: f32) -> f32 {
    (width * zoom.sqrt()).clamp(f32::MIN_POSITIVE, MAX_STROKE_WIDTH_PX)
}

fn edge_base_width(style: EdgeStyle, zoom: f32, fallback: f32) -> f32 {
    positive(style.stroke_width).map_or(fallback, |width| scaled_width(width, zoom))
}

fn resting_width(kind: EdgeKind, width: f32) -> f32 {
    if kind == EdgeKind::Structural {
        (width * 1.15).min(MAX_STROKE_WIDTH_PX)
    } else {
        width
    }
}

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
    base_width: f32,
    style: impl Fn(&EdgePaintItem) -> EdgeStyle,
    mut paint: impl FnMut(&[ForkTrunkPaintItem], Hsla, f32),
) {
    if plan.fork_trunks.is_empty() {
        return;
    }
    // A wing can span both paint layers. Resolve its base stroke before hover and cut feedback.
    let mut wings = ForkWingAccumulator::new();
    for item in plan.resting_edges.iter().chain(&plan.elevated_edges) {
        if !item.has_fork_trunk {
            continue;
        }
        let style = style(item);
        let mut color = style
            .stroke_color
            .unwrap_or_else(|| base_color(item.kind, item.proxied, appearance));
        color.a = opacity(color.a) * opacity(style.opacity);
        let width = resting_width(item.kind, edge_base_width(style, zoom, base_width));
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
            resting_width(EdgeKind::Structural, base_width),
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
                solve_ribbon_sections(
                    run,
                    StrokeCap::Round,
                    |_| width * 0.5,
                    |sections| {
                        add_outline(
                            &mut builder,
                            bounds.origin,
                            &ribbon_outline_polygon(sections),
                        );
                    },
                );
            },
        );
    }
    builder
}

#[derive(Default)]
pub(in crate::shared) struct ResolvedEdgeStyles {
    pub edges: FxHashMap<ViewEdgeId, EdgeStyle>,
    pub brackets: FxHashMap<NodeId, EdgeStyle>,
    pub preview: Option<EdgeStyle>,
}

/// Paints Phase B resting and elevated edges and brackets using pre-resolved styles.
///
/// Returns `true` strictly when at least one edge that actually intersects the painted viewport
/// bounds requests flow animation with a finite non-zero speed.
#[allow(clippy::too_many_arguments)]
pub(in crate::shared) fn paint_edges(
    bounds: Bounds<Pixels>,
    view: &CanvasView,
    plan: &EdgePaintPlan,
    presentation: &InteractionPresentation,
    appearance: &CanvasAppearance,
    resolved_styles: &ResolvedEdgeStyles,
    label_rects: &FxHashMap<EdgeId, Vec<ViewRect>>,
    edge_anim_phase: f32,
    window: &mut Window,
) -> bool {
    let viewport = view.viewport();
    if !viewport.is_valid() {
        return false;
    }
    let base_width = default_edge_width(appearance, viewport.zoom);
    let mut any_animated = false;

    let style = |item: &EdgePaintItem| {
        resolved_styles
            .edges
            .get(&item.view_edge)
            .copied()
            .unwrap_or_default()
    };
    paint_fork_trunks(
        plan,
        appearance,
        viewport.zoom,
        base_width,
        style,
        |trunks, color, width| {
            if let Ok(path) = fork_path(trunks, bounds, viewport, width).build() {
                window.paint_path(path, color);
            }
        },
    );
    let mut paint = |path: &EdgePath, state, style, labels: &[ViewRect]| {
        let (wire, animated) = styled_wire(
            state,
            style,
            appearance,
            viewport.zoom,
            base_width,
            edge_anim_phase,
        );
        any_animated |= wire.paint(bounds, viewport, path, labels, window) && animated;
    };
    for (elevated, edges) in [(false, &plan.resting_edges), (true, &plan.elevated_edges)] {
        for item in edges {
            if let Some(path) = item.path.path(view) {
                let labels = match item.view_edge {
                    ViewEdgeId::Authored(id) => {
                        label_rects.get(&id).map(Vec::as_slice).unwrap_or_default()
                    }
                    ViewEdgeId::Structural(_) => &[],
                };
                paint(
                    path,
                    StrokeState::edge(item, presentation),
                    style(item),
                    labels,
                );
            }
        }
        for item in &plan.summary_brackets {
            if item.is_elevated() == elevated {
                let style = resolved_styles
                    .brackets
                    .get(&item.summary_node)
                    .copied()
                    .unwrap_or_default();
                paint(&item.path, StrokeState::bracket(item), style, &[]);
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
        }
    }

    pub(super) fn bracket(item: &SummaryBracketPaintItem) -> Self {
        Self {
            kind: EdgeKind::Structural,
            role: if item.selected {
                EdgeVisualRole::Selected
            } else if item.hovered {
                EdgeVisualRole::Hovered
            } else {
                match item.emphasis {
                    NodeEmphasis::Highlighted => EdgeVisualRole::Emphasized,
                    NodeEmphasis::Dimmed => EdgeVisualRole::Dimmed,
                    _ => EdgeVisualRole::Default,
                }
            },
            ..Self::default()
        }
    }
}

pub(super) fn styled_wire(
    item: StrokeState,
    mut custom_style: EdgeStyle,
    appearance: &CanvasAppearance,
    zoom: f32,
    base_width: f32,
    edge_anim_phase: f32,
) -> (Wire, bool) {
    let theme = &appearance.theme;
    let taper = positive(custom_style.end_width);
    let edge_base_width = edge_base_width(custom_style, zoom, base_width);
    let (feedback, stroke_width, halo_alpha) = match item.role {
        EdgeVisualRole::KnifeCut => (Some(theme.cut_edge), edge_base_width * 1.55, 0.28),
        EdgeVisualRole::SpliceTarget => (Some(theme.drop_splice), edge_base_width * 1.55, 0.28),
        EdgeVisualRole::AttachTarget { .. } => {
            (Some(theme.drop_attach), edge_base_width * 1.65, 0.32)
        }
        EdgeVisualRole::Selected => (None, edge_base_width * 1.45, 0.22),
        EdgeVisualRole::Hovered => (None, edge_base_width * 1.25, 0.22),
        EdgeVisualRole::Emphasized => (None, edge_base_width * 1.15, 0.14),
        EdgeVisualRole::Dimmed => {
            custom_style.opacity =
                opacity(custom_style.opacity) * opacity(appearance.chrome.dimmed_edge_opacity);
            (None, (edge_base_width * 0.85).max(1.), 0.)
        }
        _ => (None, resting_width(item.kind, edge_base_width), 0.),
    };
    let color = feedback
        .or(custom_style.stroke_color)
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
    let halo = (halo_alpha > 0.0).then_some(EdgeHalo::new(
        Hsla {
            a: opacity(color.a) * halo_alpha,
            ..color
        },
        5.5,
    ));
    let default_dash = if item.proxied {
        Some((4.0_f32, 4.0_f32))
    } else if item.kind == EdgeKind::Reference {
        Some((7.0_f32, 5.0_f32))
    } else {
        None
    };
    let wire = Wire {
        style: custom_style,
        bg_fill: theme.background,
        color,
        target: target_color,
        width: stroke_width.min(MAX_STROKE_WIDTH_PX),
        end_width: taper.map(|w| {
            (scaled_width(w, zoom) * (stroke_width / edge_base_width)).min(MAX_STROKE_WIDTH_PX)
        }),
        halo,
        dash: default_dash,
        phase: 0.,
        source_marker: item.source_marker,
        target_marker: item.target_marker,
        target_marker_backoff: item.target_marker_backoff_px,
    };
    wire.resolve(item.role.allows_dash_animation(), edge_anim_phase)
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
        let (wire, animated) = styled_wire(state, style, &appearance, 1., 2., 1.);
        (wire.dash, animated)
    };
    let moving = EdgeStyle::default().with_animated(20.);
    assert_eq!(
        resolve(EdgeKind::Flow, EdgeVisualRole::Default, moving),
        (Some(jellyflow::DEFAULT_ANIMATED_DASH_PATTERN), true)
    );
    for (role, style) in [
        (EdgeVisualRole::Default, moving.with_animated(0.)),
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
            2.0,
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
