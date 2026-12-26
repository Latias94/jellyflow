//! Pane-local chrome. Paint the backdrop wash beneath wires, then draw the remaining
//! layers above cards. Hosts can request layers independently to insert the drop preview
//! after guides (GPUI) or before group bounds (egui).
use super::{CanvasChromeStyle, expanded};
use crate::{AlignmentAxis, CanvasPoint, FramePlan, HitTarget, NodeId, ViewPoint, ViewRect};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[non_exhaustive]
pub enum OverlayLayer {
    BackdropWash,
    ForegroundWash,
    NodeRings,
    Guides,
    Marquee,
    Lasso,
    Knife,
    GroupResize,
    Handles,
}
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum OverlayPrimitive {
    Wash {
        node: NodeId,
        rect: ViewRect,
        opacity: f32,
    },
    Ring {
        node: NodeId,
        outset: f32,
        rect: ViewRect,
        width: f32,
        opacity: f32,
        focus: bool,
        background: bool,
    },
    Line {
        start: ViewPoint,
        end: ViewPoint,
        width: f32,
        opacity: f32,
    },
    Marquee {
        rect: ViewRect,
        radius: f32,
        width: f32,
    },
    /// Slice into the scene's flat point buffer.
    Polyline {
        start: usize,
        len: usize,
        closed: bool,
    },
    KnifeTip {
        center: ViewPoint,
        radius: f32,
    },
    DashedRect {
        rect: ViewRect,
        opacity: f32,
        dash: (f32, f32),
    },
    Handle {
        target: HitTarget,
        center: ViewPoint,
        radius: f32,
        corner_radius: f32,
        width: f32,
        hot: bool,
        filled: bool,
        opacity: f32,
    },
    Halo {
        center: ViewPoint,
        radius: f32,
        opacity: f32,
        target: HitTarget,
    },
    Plus {
        center: ViewPoint,
        arm: f32,
        opacity: f32,
        hot: bool,
        filled: bool,
    },
}
impl OverlayPrimitive {
    /// Resolve a frame-local card radius in logical pixels. When the host supplied
    /// no hint the adapter can still use its own chrome defaults.
    pub fn node_corner_radius(&self, hits: &crate::FrameHits) -> Option<f32> {
        let (node, outset, rect) = match *self {
            Self::Wash { node, rect, .. } => (node, 0., rect),
            Self::Ring {
                node, outset, rect, ..
            } => (node, outset, rect),
            _ => return None,
        };
        let radius = hits.node_chrome_hint(node)?.corner_radius?;
        radius
            .is_finite()
            .then(|| super::concentric_radius_for_rect(radius, outset, rect))
    }
}
#[derive(Debug, Clone, Default, PartialEq)]
pub struct InteractionOverlayScene {
    pub primitives: Vec<(OverlayLayer, OverlayPrimitive)>,
    pub points: Vec<ViewPoint>,
}
impl InteractionOverlayScene {
    pub fn layer(&self, layer: OverlayLayer) -> impl Iterator<Item = &OverlayPrimitive> {
        let start = self.primitives.partition_point(|(l, _)| *l < layer);
        self.primitives[start..]
            .iter()
            .take_while(move |(l, _)| *l == layer)
            .map(|(_, p)| p)
    }
}

pub fn build_interaction_overlay_primitives(
    frame: &FramePlan,
    chrome: &CanvasChromeStyle,
    out: &mut InteractionOverlayScene,
) {
    use OverlayLayer as L;
    use OverlayPrimitive::*;
    let p = &frame.presentation;
    let v = &mut out.primitives;
    v.clear();
    out.points.clear();
    let owner = frame
        .connect_handles()
        .first()
        .or(frame.active_connect_handle.as_ref())
        .map(|h| h.node);
    let mut progress = 0.;
    for (nodes, layer) in [
        (&frame.backdrop_nodes, L::BackdropWash),
        (&frame.foreground_nodes, L::ForegroundWash),
    ] {
        for n in nodes {
            if owner == Some(n.id) {
                progress = if n.hover_handle_progress.is_finite() {
                    n.hover_handle_progress.clamp(0., 1.)
                } else {
                    0.
                };
            }
            if n.emphasis_dim > 0. {
                v.push((
                    layer,
                    Wash {
                        node: n.id,
                        rect: n.screen_rect(),
                        opacity: chrome.overlay.emphasis_wash_opacity * n.emphasis_dim,
                    },
                ));
            }
        }
    }
    for n in frame.backdrop_nodes.iter().chain(&frame.foreground_nodes) {
        let node = n.id;
        let rect = n.screen_rect();
        let lift = n.drag_elevation;
        let opacity = (chrome.overlay.hover_ring_opacity * n.hover_progress
            + chrome.overlay.lift_ring_opacity * lift)
            * (1. - n.emphasis_dim);
        if opacity > 0.
            && !(chrome.overlay.focus_replaces_hover && frame.keyboard_focus_visible && n.selected)
        {
            v.push((
                L::NodeRings,
                Ring {
                    node,
                    outset: 1. + 2. * lift,
                    rect: expanded(rect, 1. + 2. * lift),
                    width: 1. + lift,
                    opacity,
                    focus: false,
                    background: false,
                },
            ));
        }
        if frame.keyboard_focus_visible && n.selected {
            for ((pad, width), background) in
                chrome.overlay.focus_rings.into_iter().zip([true, false])
            {
                v.push((
                    L::NodeRings,
                    Ring {
                        node,
                        outset: pad,
                        rect: expanded(rect, pad),
                        width,
                        opacity: 1.,
                        focus: true,
                        background,
                    },
                ));
            }
        }
    }
    let project = |point| frame.viewport.screen_point_for_canvas(point);
    let mut line = |start, end| {
        v.push((
            L::Guides,
            Line {
                start,
                end,
                width: 1.,
                opacity: 1.,
            },
        ))
    };
    for g in &p.alignment_guides {
        if let Some(q) = project(CanvasPoint::new(g.coordinate, g.coordinate)) {
            match g.axis {
                AlignmentAxis::Horizontal => line(
                    ViewPoint::new(0., q.y),
                    ViewPoint::new(frame.viewport_size.width, q.y),
                ),
                AlignmentAxis::Vertical => line(
                    ViewPoint::new(q.x, 0.),
                    ViewPoint::new(q.x, frame.viewport_size.height),
                ),
            }
        }
    }
    for g in &p.spacing_guides {
        let (dx, dy) = match g.axis {
            AlignmentAxis::Horizontal => (0., 3.),
            AlignmentAxis::Vertical => (3., 0.),
        };
        for (a, b) in [g.span_a, g.span_b] {
            if let (Some(a), Some(b)) = (project(a), project(b)) {
                line(a, b);
                for q in [a, b] {
                    line(
                        ViewPoint::new(q.x - dx, q.y - dy),
                        ViewPoint::new(q.x + dx, q.y + dy),
                    );
                }
            }
        }
    }
    if let Some(rect) = p.marquee_rect.and_then(|r| r.to_view_rect(frame.viewport)) {
        v.push((
            L::Marquee,
            Marquee {
                rect,
                radius: chrome.marquee_corner_radius,
                width: chrome.marquee_border_width,
            },
        ));
    }
    for (layer, points) in [(L::Lasso, &p.lasso_polygon), (L::Knife, &p.cut_polyline)] {
        let start = out.points.len();
        out.points
            .extend(points.iter().copied().filter_map(project));
        let len = out.points.len() - start;
        if len >= 2 {
            v.push((
                layer,
                Polyline {
                    start,
                    len,
                    closed: layer == L::Lasso && len >= 3,
                },
            ));
            if layer == L::Knife {
                v.push((
                    layer,
                    KnifeTip {
                        center: out.points[start + len - 1],
                        radius: 4.,
                    },
                ));
            }
        }
    }
    if let Some(rect) = frame.group_resize_bounds {
        v.push((
            L::GroupResize,
            DashedRect {
                rect,
                opacity: if p.group_resize.is_some() {
                    0.9
                } else {
                    chrome.overlay.group_rest_opacity
                },
                dash: (5., 4.),
            },
        ));
    }
    let active = p
        .group_resize
        .as_ref()
        .map(|r| HitTarget::GroupResize(r.handle))
        .or_else(|| p.resizing_node.map(|r| HitTarget::Resize(r.node, r.handle)))
        .or_else(|| p.bending_edge.map(|b| HitTarget::Bend(b.edge)))
        .or(p.pressed_handle);
    let mut handle =
        |target, center: ViewPoint, base: f32, filled: bool, forced: bool, raw: f32| {
            let pressed = forced || active == Some(target);
            let hot = pressed || p.hovered_target == target;
            let hover = if pressed {
                1.
            } else if raw.is_finite() {
                raw.clamp(0., 1.)
            } else {
                0.
            };
            let progressive = matches!(target, HitTarget::Connect(..))
                && chrome.connect_handle_visual_style
                    == crate::ConnectHandleVisualStyle::Progressive;
            let radius = base
                * if progressive {
                    0.875 + hover
                } else if matches!(
                    target,
                    HitTarget::Connect(..) | HitTarget::StructuralBranch(_)
                ) {
                    if hot {
                        chrome.handle_hover_scale.max(0.)
                    } else {
                        1.
                    }
                } else {
                    1. + (chrome.handle_hover_scale.max(0.) - 1.) * hover
                };
            if !center.is_finite() || !radius.is_finite() || radius <= 0. {
                return;
            }
            let connect = matches!(target, HitTarget::Connect(..));
            let opacity = if progressive && !forced {
                (0.48 + 0.52 * hover.clamp(0., 1.)) * (0.65 + 0.35 * progress.clamp(0., 1.))
            } else if connect && !forced && !chrome.overlay.connect_halo {
                0.65 + 0.35 * progress
            } else {
                1.
            };
            let (corner_radius, width) = match target {
                HitTarget::Resize(..) | HitTarget::GroupResize(_) => (
                    chrome.resize_handle_corner_radius,
                    chrome.resize_handle_border_width,
                ),
                HitTarget::Bend(_) => {
                    v.push((
                        L::Handles,
                        Halo {
                            center,
                            radius: radius + 2.,
                            opacity: 1.,
                            target,
                        },
                    ));
                    (radius, 1.5)
                }
                HitTarget::Connect(..) => {
                    let halo_progress = if progressive { hover } else { progress };
                    if chrome.overlay.connect_halo && halo_progress > 0. {
                        v.push((
                            L::Handles,
                            Halo {
                                center,
                                radius: radius + 3. * halo_progress,
                                opacity: 0.16 * halo_progress,
                                target,
                            },
                        ));
                    }
                    (radius, chrome.connect_handle_border_width)
                }
                _ => (radius, chrome.overlay.reconnect_border_width),
            };
            let handle_filled =
                filled || (progressive && hover > 0.) || (connect && hot) || active == Some(target);
            v.push((
                L::Handles,
                Handle {
                    target,
                    center,
                    radius,
                    corner_radius: corner_radius.clamp(0., radius),
                    width: width.max(0.).min(radius),
                    hot,
                    filled: handle_filled,
                    opacity,
                },
            ));
            if let HitTarget::Connect(_, side) = target {
                let alpha = match chrome.connect_handle_visual_style {
                    crate::ConnectHandleVisualStyle::Progressive
                        if chrome.connect_handle_hover_glyph != crate::ConnectHandleGlyph::None =>
                    {
                        hover
                    }
                    crate::ConnectHandleVisualStyle::AlwaysPlus
                        if chrome.connect_handle_hover_glyph != crate::ConnectHandleGlyph::None =>
                    {
                        1.
                    }
                    _ => 0.,
                };
                if alpha <= 0. {
                    return;
                }
                let arm = radius * 0.55;
                if progressive
                    && chrome.connect_handle_hover_glyph
                        == crate::ConnectHandleGlyph::DirectionalArrow
                {
                    let (x, y) = match side {
                        crate::HandlePosition::Left => (-1., 0.),
                        crate::HandlePosition::Right => (1., 0.),
                        crate::HandlePosition::Top => (0., -1.),
                        crate::HandlePosition::Bottom => (0., 1.),
                    };
                    let point = |u: f32, w: f32| {
                        ViewPoint::new(
                            center.x + arm * (u * x - w * y),
                            center.y + arm * (u * y + w * x),
                        )
                    };
                    for start in [point(-1., 0.), point(0., -0.85), point(0., 0.85)] {
                        v.push((
                            L::Handles,
                            Line {
                                start,
                                end: point(1., 0.),
                                width: 1.5,
                                opacity: opacity * alpha,
                            },
                        ));
                    }
                } else {
                    v.push((
                        L::Handles,
                        Plus {
                            center,
                            arm,
                            opacity: opacity * alpha,
                            hot,
                            filled: handle_filled,
                        },
                    ));
                }
            }
        };
    for h in frame.resize_handles() {
        handle(
            HitTarget::Resize(h.node, h.handle),
            h.screen_pos,
            chrome.resize_handle_radius,
            false,
            false,
            h.hover_progress,
        );
    }
    for h in frame.group_resize_handles() {
        handle(
            HitTarget::GroupResize(h.handle),
            h.screen_pos,
            chrome.resize_handle_radius,
            false,
            false,
            h.hover_progress,
        );
    }
    for h in frame.bend_handles() {
        handle(
            HitTarget::Bend(h.edge),
            h.screen_pos,
            chrome.bend_handle_radius,
            h.has_custom_center,
            false,
            h.hover_progress,
        );
    }
    for &(child, pos) in frame.branch_reconnect_knobs() {
        handle(
            HitTarget::StructuralBranch(child),
            pos,
            chrome.reconnect_knob_radius,
            false,
            false,
            0.,
        );
    }
    for h in frame.reconnect_knobs() {
        handle(
            HitTarget::Reconnect(h.edge, h.endpoint),
            h.screen_pos,
            chrome.reconnect_knob_radius,
            false,
            false,
            h.hover_progress,
        );
    }
    for (handles, forced) in [
        (frame.connect_handles(), false),
        (frame.active_connect_handle.as_slice(), true),
    ] {
        for h in handles {
            handle(
                HitTarget::Connect(h.node, h.side),
                h.screen_pos,
                h.radius_px,
                false,
                forced,
                h.hover_progress,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        CanvasEngine, CanvasInput, CanvasProfile, CanvasSize, ConnectHandleGlyph,
        ConnectHandleVisualStyle, Graph, GraphStore, InputContext, MotionProfile, Node,
        PointerButton, PointerSample, ViewSize,
    };

    #[test]
    fn progressive_connect_handle_glyph_supports_arrow_and_none() {
        let mut graph: Graph = Graph::new();
        let node = graph.add_node(
            Node::new("A", CanvasPoint::new(200.0, 200.0), ())
                .with_fixed_size(CanvasSize::new(140.0, 80.0)),
        );
        let mut store = GraphStore::new(graph);
        let mut profile = CanvasProfile::default().with_motion(MotionProfile::snappy());
        profile.connection.node_connect_handle_visibility =
            crate::NodeConnectHandleVisibility::HoveredOrSelected;
        profile.connection.small_card_retreat_extent_px = 0.0;
        let mut engine = CanvasEngine::new(profile);
        engine.select_node(&store, Some(node));

        let viewport = ViewSize::new(800.0, 600.0);
        let m0 = engine.begin_frame(&store, viewport);
        let f0 = engine.finish_frame(&store, m0, []);
        let handle = f0.connect_handles()[0];

        // Resting Progressive handles stay calm: hollow, translucent, no halo, no glyph.
        let mut rest_scene = InteractionOverlayScene::default();
        let rest_chrome = CanvasChromeStyle::gpui_defaults()
            .with_connect_handle_visual_style(ConnectHandleVisualStyle::Progressive);
        build_interaction_overlay_primitives(&f0, &rest_chrome, &mut rest_scene);
        let rest_handle = rest_scene
            .layer(OverlayLayer::Handles)
            .find_map(|p| match *p {
                OverlayPrimitive::Handle {
                    target,
                    filled,
                    opacity,
                    hot,
                    ..
                } if target == HitTarget::Connect(handle.node, handle.side) => {
                    Some((filled, opacity, hot))
                }
                _ => None,
            })
            .expect("resting progressive connect handle primitive");
        assert!(!rest_handle.0, "resting progressive handle must be hollow");
        assert!(!rest_handle.2, "resting progressive handle must not be hot");
        assert!(
            rest_handle.1 < 0.6,
            "resting progressive handle should use calm opacity, got {}",
            rest_handle.1
        );
        assert_eq!(
            rest_scene
                .layer(OverlayLayer::Handles)
                .filter(|p| matches!(
                    p,
                    OverlayPrimitive::Halo {
                        target: HitTarget::Connect(..),
                        ..
                    } | OverlayPrimitive::Plus { .. }
                ))
                .count(),
            0
        );

        engine.dispatch(
            &mut store,
            CanvasInput::PointerMove(PointerSample::new(
                handle.screen_pos,
                PointerButton::Left,
                Default::default(),
                viewport,
                1.0,
                1,
            )),
            InputContext::default(),
        );
        let m1 = engine.begin_frame(&store, viewport);
        let _ = engine.finish_frame(&store, m1, []);
        engine.tick(&store, 0.05);
        let m2 = engine.begin_frame(&store, viewport);
        let hovered_frame = engine.finish_frame(&store, m2, []);
        assert!(hovered_frame.connect_handles()[0].hover_progress > 0.0);

        let mut scene = InteractionOverlayScene::default();
        let arrow_chrome = CanvasChromeStyle::gpui_defaults()
            .with_connect_handle_visual_style(ConnectHandleVisualStyle::Progressive)
            .with_connect_handle_hover_glyph(ConnectHandleGlyph::DirectionalArrow);
        build_interaction_overlay_primitives(&hovered_frame, &arrow_chrome, &mut scene);
        assert_eq!(
            scene
                .layer(OverlayLayer::Handles)
                .filter(|p| matches!(p, OverlayPrimitive::Line { .. }))
                .count(),
            3
        );
        assert_eq!(
            scene
                .layer(OverlayLayer::Handles)
                .filter(|p| matches!(p, OverlayPrimitive::Plus { .. }))
                .count(),
            0
        );

        let no_glyph_chrome = CanvasChromeStyle::gpui_defaults()
            .with_connect_handle_visual_style(ConnectHandleVisualStyle::Progressive)
            .with_connect_handle_hover_glyph(ConnectHandleGlyph::None);
        build_interaction_overlay_primitives(&hovered_frame, &no_glyph_chrome, &mut scene);
        assert_eq!(
            scene
                .layer(OverlayLayer::Handles)
                .filter(|p| matches!(
                    p,
                    OverlayPrimitive::Plus { .. } | OverlayPrimitive::Line { .. }
                ))
                .count(),
            0
        );
        // Handle itself still expands cleanly on hover even with ConnectHandleGlyph::None.
        let hovered_radius = scene
            .layer(OverlayLayer::Handles)
            .find_map(|p| match *p {
                OverlayPrimitive::Handle { target, radius, .. }
                    if target == HitTarget::Connect(handle.node, handle.side) =>
                {
                    Some(radius)
                }
                _ => None,
            })
            .expect("hovered connect handle primitive");
        assert!(hovered_radius > handle.radius_px * 0.875);

        // AlwaysPlus with ConnectHandleGlyph::None emits no glyph, and DotOnly never emits a glyph.
        for chrome in [
            CanvasChromeStyle::gpui_defaults()
                .with_connect_handle_visual_style(ConnectHandleVisualStyle::AlwaysPlus)
                .with_connect_handle_hover_glyph(ConnectHandleGlyph::None),
            CanvasChromeStyle::gpui_defaults()
                .with_connect_handle_visual_style(ConnectHandleVisualStyle::DotOnly)
                .with_connect_handle_hover_glyph(ConnectHandleGlyph::Plus),
        ] {
            build_interaction_overlay_primitives(&hovered_frame, &chrome, &mut scene);
            assert_eq!(
                scene
                    .layer(OverlayLayer::Handles)
                    .filter(|p| matches!(
                        p,
                        OverlayPrimitive::Plus { .. } | OverlayPrimitive::Line { .. }
                    ))
                    .count(),
                0
            );
        }
    }
}
