//! Custom Shader Graph node card renderer (Full / Compact / Overview LOD, deterministic port
//! slot ordering, live port compatibility highlighting/dimming, rounded-corner-safe headers &
//! inset compact bars, inline ColorRamp & plasma previews, Reroute knot dots, Comment Groups)
//! and typed per-edge / two-tone cast gradient `EdgeStyleResolver`.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::base::input::{Input, InputState};
use gpui_kit::{
    Div, Entity, FontWeight, Hsla, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, Styled as _, div, hsla, prelude::FluentBuilder as _, px,
};
use jellyflow::{EdgeAnchor, HandlePosition, NodeLod, PortDirection, PortId};
use jellyflow_gpui_kit::{
    EdgeStyle, EdgeStyleResolver, EdgeStyleTarget, NodeRenderContext, NodeRenderer,
    edge_style_resolver, node_renderer_mut,
};

use crate::model::{
    PortType, ShaderNode, ShaderNodeKind, ShaderStore, rgb_to_hsla, sample_color_ramp_rgb,
};

/// Shared flag controlling whether Shader Graph wires animate marching-dash flow pulses.
pub type AnimateFlowCell = Rc<Cell<bool>>;

/// Builds the typed per-edge and live-wire style resolver:
/// - Matching port types draw in the socket's signature data-type color.
/// - Implicit type conversions (`Float -> Vec3`, `Vec4 -> Vec3`, etc.) draw as smooth two-tone
///   source→target color gradients!
/// - When `animate_flow` is toggled ON, wires smoothly march flow pulses along the signal path;
///   when OFF, Jellyflow returns immediately to zero idle frame ticks.
#[must_use]
pub fn build_shader_edge_style_resolver(
    animate_flow: AnimateFlowCell,
) -> EdgeStyleResolver<ShaderStore> {
    edge_style_resolver(move |store: &Entity<ShaderStore>, target, cx| {
        let graph = store.read(cx).graph();
        let animate = animate_flow.get();
        match target {
            EdgeStyleTarget::Edge {
                view_edge: jellyflow::ViewEdgeId::Authored(edge),
                selected,
                hovered,
                ..
            } => {
                let Some(e) = graph.edges.get(edge) else {
                    return EdgeStyle::default();
                };
                let src_ty = match e.source_anchor {
                    EdgeAnchor::Port(pid) => graph.ports.get(&pid).map(|p| p.data.ty),
                    _ => None,
                };
                let dst_ty = match e.target_anchor {
                    EdgeAnchor::Port(pid) => graph.ports.get(&pid).map(|p| p.data.ty),
                    _ => None,
                };
                let mut style = match (src_ty, dst_ty) {
                    (Some(s), Some(t)) if s != t => {
                        EdgeStyle::default().with_gradient(s.color(), t.color())
                    }
                    (Some(s), _) => EdgeStyle::default().with_color(s.color()),
                    (None, Some(t)) => EdgeStyle::default().with_color(t.color()),
                    (None, None) => EdgeStyle::default(),
                };
                let width = if *selected {
                    2.8
                } else if *hovered {
                    2.6
                } else {
                    2.3
                };
                style = style.with_width(width);
                if animate {
                    style = style
                        .with_dashed(10.0, 6.0)
                        .with_animated(true)
                        .with_speed(46.0);
                }
                style
            }
            EdgeStyleTarget::ConnectionPreview(conn) => {
                let origin_ty = match conn.from.anchor {
                    EdgeAnchor::Port(pid) => graph.ports.get(&pid).map(|p| p.data.ty),
                    _ => None,
                };
                let mut style = EdgeStyle::default().with_width(2.8);
                if let Some(ty) = origin_ty {
                    style = style.with_color(ty.color());
                }
                style
            }
            _ => EdgeStyle::default(),
        }
    })
}

/// Builds the custom GPUI node renderer for Shader Graph cards, Reroute knots, and Comment Groups.
#[must_use]
pub fn build_shader_node_renderer(rename_input: Entity<InputState>) -> NodeRenderer<ShaderStore> {
    node_renderer_mut(move |store: &Entity<ShaderStore>, ctx, _window, cx| {
        let graph = store.read(cx).graph();
        let Some(node) = graph.nodes.get(&ctx.id()) else {
            return div().into_any_element();
        };

        ctx.set_accessible_label(node.data.title.clone());
        let editor = ctx.is_editing().then_some(&rename_input);
        if node.data.is_comment_group() {
            return render_comment_group(
                &node.data,
                node.data
                    .display_subtitle(store.read(cx), ctx.id())
                    .into_owned(),
                ctx,
                editor,
            );
        }
        if let ShaderNodeKind::Reroute(ty) = node.data.kind {
            let ports: Vec<(PortId, PortDirection)> = graph
                .ports
                .values()
                .filter(|p| p.node == ctx.id())
                .map(|p| (p.id, p.direction))
                .collect();
            return render_reroute_knot(&node.data, ty, &ports, ctx, editor);
        }

        match ctx.item.lod {
            NodeLod::Overview => render_overview_node(&node.data, ctx),
            NodeLod::Compact => render_compact_node(&node.data, ctx, editor),
            NodeLod::Full => {
                let mut inputs: Vec<(u16, PortId, String, PortType)> = Vec::new();
                let mut outputs: Vec<(u16, PortId, String, PortType)> = Vec::new();
                for p in graph.ports.values().filter(|p| p.node == ctx.id()) {
                    match p.direction {
                        PortDirection::In => {
                            inputs.push((p.data.slot, p.id, p.data.label.clone(), p.data.ty));
                        }
                        PortDirection::Out => {
                            outputs.push((p.data.slot, p.id, p.data.label.clone(), p.data.ty));
                        }
                    }
                }
                // Deterministic slot-based ordering matching vertical lane layout.
                inputs.sort_by_key(|&(slot, pid, _, _)| (slot, pid));
                outputs.sort_by_key(|&(slot, pid, _, _)| (slot, pid));
                render_full_shader_node(&node.data, &inputs, &outputs, ctx, editor)
            }
        }
    })
}

fn node_opacity(ctx: &NodeRenderContext) -> f32 {
    if ctx.is_editing() {
        1.0
    } else if ctx.emphasis() == jellyflow::NodeEmphasis::Dimmed {
        if ctx.is_muted() { 0.22 } else { 0.32 }
    } else if ctx.is_muted() {
        0.45
    } else {
        1.0
    }
}

fn title_field(data: &ShaderNode, editor: Option<&Entity<InputState>>, font_size: f32) -> Div {
    let field = div()
        .flex_1()
        .min_w_0()
        .text_size(px(font_size))
        .text_color(hsla(0.60, 0.12, 0.94, 1.0));
    if let Some(editor) = editor {
        field
            .h(px((font_size + 5.0).max(17.0)))
            .px(px(4.0))
            .rounded(px(3.0))
            .bg(hsla(0.62, 0.23, 0.09, 1.0))
            .border_1()
            .border_color(hsla(0.54, 0.64, 0.53, 0.95))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(Input::new(editor))
    } else {
        field
            .font_weight(FontWeight::SEMIBOLD)
            .truncate()
            .child(data.title.clone())
    }
}

fn state_badge(label: &'static str, accent: Hsla, z: f32) -> Div {
    div()
        .flex_none()
        .px(px(4.0 * z))
        .py(px(z))
        .rounded_full()
        .bg(hsla(accent.h, 0.42, 0.16, 1.0))
        .text_size(px((8.0 * z).max(7.0)))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(accent)
        .whitespace_nowrap()
        .child(label)
}

fn bypass_badge(z: f32) -> Div {
    state_badge("BYPASS", hsla(0.11, 0.93, 0.72, 1.0), z)
}

fn lock_badge(z: f32) -> Div {
    state_badge("LOCK", hsla(0.60, 0.27, 0.79, 1.0), z)
}

fn render_comment_group(
    data: &ShaderNode,
    subtitle: String,
    ctx: &NodeRenderContext,
    editor: Option<&Entity<InputState>>,
) -> gpui_kit::AnyElement {
    let w = ctx.item.screen_size.width.max(40.0);
    let h = ctx.item.screen_size.height.max(40.0);
    let z = ctx.zoom.clamp(0.42, 1.45);
    let radius = 12.0 * z;
    let inner_top_radius = (radius - 1.0).max(0.0);
    let is_surface = data.title.contains("Surface") || data.title.contains("Shading");
    let (bg, header_bg, border) = if is_surface {
        (
            hsla(0.73, 0.26, 0.13, 0.42),
            hsla(0.73, 0.34, 0.20, 0.62),
            if ctx.item.selected {
                hsla(0.73, 0.88, 0.72, 0.92)
            } else {
                hsla(0.73, 0.38, 0.38, 0.55)
            },
        )
    } else {
        (
            hsla(0.56, 0.28, 0.12, 0.42),
            hsla(0.56, 0.36, 0.18, 0.62),
            if ctx.item.selected {
                hsla(0.53, 0.88, 0.62, 0.92)
            } else {
                hsla(0.56, 0.38, 0.36, 0.55)
            },
        )
    };

    div()
        .w(px(w))
        .h(px(h))
        .rounded(px(radius))
        .bg(bg)
        .border_1()
        .border_color(border)
        .opacity(node_opacity(ctx))
        .overflow_hidden()
        .flex()
        .flex_col()
        .child(
            div()
                .w_full()
                .px(px(12.0 * z))
                .py(px(6.0 * z))
                .rounded_t(px(inner_top_radius))
                .bg(header_bg)
                .border_b_1()
                .border_color(border)
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0 * z))
                .overflow_hidden()
                .child(title_field(
                    data,
                    editor,
                    if editor.is_some() {
                        (11.5 * z).max(9.0)
                    } else {
                        (11.5 * z).max(6.5)
                    },
                ))
                .when(ctx.is_muted(), |row| row.child(bypass_badge(z)))
                .when(ctx.is_locked(), |row| row.child(lock_badge(z)))
                .when(
                    editor.is_none() && ctx.zoom >= 0.55 && !subtitle.is_empty(),
                    |row| {
                        row.child(
                            div()
                                .text_size(px((9.5 * z).max(7.5)))
                                .text_color(hsla(0.60, 0.14, 0.70, 0.82))
                                .whitespace_nowrap()
                                .child(subtitle),
                        )
                    },
                ),
        )
        .into_any_element()
}

fn render_reroute_knot(
    data: &ShaderNode,
    ty: PortType,
    ports: &[(PortId, PortDirection)],
    ctx: &NodeRenderContext,
    editor: Option<&Entity<InputState>>,
) -> gpui_kit::AnyElement {
    let diameter = ctx.item.screen_size.width.max(12.0);
    let col = ty.color();
    let in_port = ports
        .iter()
        .find(|(_, d)| *d == PortDirection::In)
        .map(|(id, _)| *id);
    let out_port = ports
        .iter()
        .find(|(_, d)| *d == PortDirection::Out)
        .map(|(id, _)| *id);

    // Check BOTH ports so dragging forward from an output OR backward from an input highlights
    // compatible Reroute knots accurately (and only dims when every checked port is incompatible).
    let in_compat = in_port.and_then(|pid| ctx.port_compatibility(pid));
    let out_compat = out_port.and_then(|pid| ctx.port_compatibility(pid));
    let any_valid = in_compat == Some(true) || out_compat == Some(true);
    let any_checked = in_compat.is_some() || out_compat.is_some();
    let dimmed = any_checked && !any_valid;
    let port_hovered = in_port
        .into_iter()
        .chain(out_port)
        .any(|id| ctx.is_port_hovered(id));
    let glow = any_valid || port_hovered || ctx.item.selected || ctx.item.hovered;

    let border_col = if glow {
        hsla(0.0, 0.0, 1.0, 0.96)
    } else {
        hsla(0.62, 0.20, 0.12, 0.95)
    };
    let dot_size = (diameter * 0.45).max(4.0);

    let mut root = div()
        .relative()
        .w(px(diameter))
        .h(px(diameter))
        .rounded_full()
        .bg(col)
        .border_2()
        .border_color(border_col)
        .flex()
        .items_center()
        .justify_between()
        .opacity(if dimmed { 0.26 } else { node_opacity(ctx) })
        .when(ctx.is_muted() && editor.is_none(), |knot| {
            knot.child(
                div()
                    .absolute()
                    .bottom(px(diameter + 1.0))
                    .child(bypass_badge(0.9)),
            )
        })
        .when_some(editor, |knot, editor| {
            knot.child(
                div()
                    .absolute()
                    .left(px(diameter + 6.0))
                    .w(px(148.0))
                    .flex()
                    .child(title_field(data, Some(editor), 11.0)),
            )
        });

    if let Some(pid) = in_port {
        root = root.child(ctx.track_port(
            pid,
            HandlePosition::Left,
            div().w(px(dot_size)).h(px(dot_size)),
        ));
    }
    if let Some(pid) = out_port {
        root = root.child(ctx.track_port(
            pid,
            HandlePosition::Right,
            div().w(px(dot_size)).h(px(dot_size)),
        ));
    }
    root.into_any_element()
}

fn render_overview_node(data: &ShaderNode, ctx: &NodeRenderContext) -> gpui_kit::AnyElement {
    let w = ctx.item.screen_size.width.max(12.0);
    let h = ctx.item.screen_size.height.max(10.0);
    let accent = data.category().badge_color();
    let border = if ctx.item.selected {
        hsla(0.54, 0.92, 0.68, 1.0)
    } else {
        hsla(accent.h, accent.s, accent.l, 0.55)
    };
    div()
        .w(px(w))
        .h(px(h))
        .rounded(px(4.0))
        .bg(data.category().header_tint())
        .border_1()
        .border_color(border)
        .opacity(node_opacity(ctx))
        .into_any_element()
}

fn render_compact_node(
    data: &ShaderNode,
    ctx: &NodeRenderContext,
    editor: Option<&Entity<InputState>>,
) -> gpui_kit::AnyElement {
    let w = ctx.item.screen_size.width.max(36.0);
    let h = ctx.item.screen_size.height.max(18.0);
    let cat = data.category();
    let border = if ctx.item.selected {
        hsla(0.54, 0.92, 0.68, 1.0)
    } else if ctx.item.hovered {
        hsla(0.54, 0.72, 0.58, 0.92)
    } else {
        hsla(0.62, 0.18, 0.28, 0.88)
    };

    div()
        .w(px(w))
        .h(px(h))
        .rounded(px(6.0))
        .bg(hsla(0.62, 0.22, 0.14, 0.96))
        .border_1()
        .border_color(border)
        .overflow_hidden()
        .opacity(node_opacity(ctx))
        .flex()
        .items_center()
        // Inset vertical accent pill stays cleanly inside compact card rounded corners.
        .child(
            div()
                .ml(px(4.0))
                .w(px(3.0))
                .h(px((h * 0.60).max(5.0)))
                .rounded_full()
                .flex_none()
                .bg(cat.badge_color()),
        )
        .child(title_field(data, editor, 8.6).mx(px(5.0)))
        .when(ctx.is_muted() && w >= 62.0, |row| {
            row.child(bypass_badge(0.8).mr(px(3.0)))
        })
        .when(ctx.is_locked() && w >= 92.0, |row| {
            row.child(lock_badge(0.8).mr(px(3.0)))
        })
        .into_any_element()
}

fn render_full_shader_node(
    data: &ShaderNode,
    inputs: &[(u16, PortId, String, PortType)],
    outputs: &[(u16, PortId, String, PortType)],
    ctx: &NodeRenderContext,
    editor: Option<&Entity<InputState>>,
) -> gpui_kit::AnyElement {
    let z = ctx.zoom.max(0.05);
    let radius = 9.0 * z;
    let inner_top_radius = (radius - 1.0).max(0.0);
    let cat = data.category();
    let border_col = if ctx.item.selected {
        hsla(0.54, 0.94, 0.66, 1.0)
    } else if ctx.item.hovered {
        hsla(0.54, 0.72, 0.56, 0.90)
    } else {
        hsla(0.62, 0.20, 0.27, 0.92)
    };
    let card_bg = hsla(0.62, 0.22, 0.125, 0.97);
    let text_muted = hsla(0.60, 0.12, 0.66, 0.92);

    let mut card = div()
        .w_full()
        .rounded(px(radius))
        .bg(card_bg)
        .border_1()
        .border_color(border_col)
        .overflow_hidden()
        .opacity(node_opacity(ctx))
        .flex()
        .flex_col()
        // Header bar matched strictly to the card's inner top corner radius (zero corner bleed).
        .child(
            div()
                .w_full()
                .px(px(9.0 * z))
                .py(px(6.0 * z))
                .rounded_t(px(inner_top_radius))
                .bg(cat.header_tint())
                .border_b_1()
                .border_color(hsla(0.62, 0.20, 0.26, 0.75))
                .flex()
                .items_center()
                .gap(px(5.0 * z))
                .child(
                    div()
                        .flex_none()
                        .w(px(6.0 * z))
                        .h(px(6.0 * z))
                        .rounded_full()
                        .bg(cat.badge_color()),
                )
                .child(title_field(
                    data,
                    editor,
                    if editor.is_some() {
                        (11.0 * z).max(9.0)
                    } else {
                        11.0 * z
                    },
                ))
                .when(ctx.is_muted(), |row| row.child(bypass_badge(z)))
                .when(ctx.is_locked(), |row| row.child(lock_badge(z)))
                .when(
                    editor.is_none() && !ctx.is_muted() && !ctx.is_locked(),
                    |row| {
                        row.child(
                            div()
                                .max_w(px(87.0 * z))
                                .text_size(px(8.5 * z))
                                .text_color(hsla(0.60, 0.18, 0.76, 0.85))
                                .truncate()
                                .child(data.subtitle.clone()),
                        )
                    },
                ),
        );

    // Body: sockets + optional inline preview/parameters.
    let mut body = div()
        .w_full()
        .px(px(6.0 * z))
        .py(px(6.0 * z))
        .flex()
        .flex_col()
        .gap(px(5.0 * z));

    // Port rows: align inputs on left and outputs on right.
    let rows = inputs.len().max(outputs.len());
    for row in 0..rows {
        let mut line = div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(6.0 * z));

        if let Some((_, pid, label, ty)) = inputs.get(row) {
            line = line.child(render_port_row(
                *pid,
                label,
                *ty,
                HandlePosition::Left,
                ctx,
                z,
            ));
        } else {
            line = line.child(div().w(px(4.0)));
        }

        if let Some((_, pid, label, ty)) = outputs.get(row) {
            line = line.child(render_port_row(
                *pid,
                label,
                *ty,
                HandlePosition::Right,
                ctx,
                z,
            ));
        }
        body = body.child(line);
    }

    // Inline visual preview for ColorRamp (inset cells so rounded corners stay crisp).
    if data.kind == ShaderNodeKind::ColorRamp {
        let mut strip = div()
            .w_full()
            .h(px(14.0 * z))
            .mt(px(2.0 * z))
            .p(px((1.5 * z).max(1.0)))
            .rounded(px(4.5 * z))
            .bg(hsla(0.62, 0.22, 0.10, 0.95))
            .border_1()
            .border_color(hsla(0.62, 0.18, 0.30, 0.85))
            .flex();
        for i in 0..14 {
            let t = i as f32 / 13.0;
            let col = rgb_to_hsla(sample_color_ramp_rgb(t, data.param_a, data.param_b));
            let mut seg = div().flex_1().h_full().bg(col);
            if i == 0 {
                seg = seg.rounded_l(px((2.5 * z).max(1.0)));
            } else if i == 13 {
                seg = seg.rounded_r(px((2.5 * z).max(1.0)));
            }
            strip = strip.child(seg);
        }
        body = body.child(strip);
    }

    // Inline procedural swatch preview for Plasma Texture2D asset.
    if data.kind == ShaderNodeKind::TextureAsset {
        let mut grid = div()
            .w_full()
            .h(px(28.0 * z))
            .mt(px(2.0 * z))
            .p(px((1.5 * z).max(1.0)))
            .rounded(px(4.5 * z))
            .bg(hsla(0.62, 0.22, 0.10, 0.95))
            .border_1()
            .border_color(hsla(0.96, 0.44, 0.44, 0.55))
            .flex()
            .flex_col();
        for r in 0..3 {
            let mut row_el = div().flex_1().flex();
            for c in 0..8 {
                let u = c as f32 / 7.0;
                let v = r as f32 / 2.0;
                let wave = 0.5 + 0.5 * ((u * 5.2).sin() * (v * 3.8 + 0.6).cos());
                let b = (wave * data.param_a).clamp(0.0, 1.0);
                let col = rgb_to_hsla([
                    (0.92 * b).clamp(0.0, 1.0),
                    (0.38 + 0.52 * (1.0 - b)).clamp(0.0, 1.0),
                    (0.28 + 0.66 * b).clamp(0.0, 1.0),
                ]);
                let mut cell = div().flex_1().h_full().bg(col);
                if r == 0 && c == 0 {
                    cell = cell.rounded_tl(px((2.5 * z).max(1.0)));
                } else if r == 0 && c == 7 {
                    cell = cell.rounded_tr(px((2.5 * z).max(1.0)));
                } else if r == 2 && c == 0 {
                    cell = cell.rounded_bl(px((2.5 * z).max(1.0)));
                } else if r == 2 && c == 7 {
                    cell = cell.rounded_br(px((2.5 * z).max(1.0)));
                }
                row_el = row_el.child(cell);
            }
            grid = grid.child(row_el);
        }
        body = body.child(grid);
    }

    // Compact scalar parameter pills.
    if data.has_param_a() || data.has_param_b() {
        let mut pill_row = div()
            .w_full()
            .mt(px(1.0 * z))
            .pt(px(4.0 * z))
            .border_t_1()
            .border_color(hsla(0.62, 0.16, 0.22, 0.72))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(4.0 * z));
        if data.has_param_a() {
            pill_row = pill_row.child(param_badge(data.param_a_label, data.param_a, text_muted, z));
        }
        if data.has_param_b() {
            pill_row = pill_row.child(param_badge(data.param_b_label, data.param_b, text_muted, z));
        }
        body = body.child(pill_row);
    }

    card = card.child(body);
    card.into_any_element()
}

fn param_badge(label: &str, value: f32, text_muted: Hsla, z: f32) -> impl IntoElement {
    div()
        .px(px(5.0 * z))
        .py(px(1.5 * z))
        .rounded(px(4.0 * z))
        .bg(hsla(0.62, 0.20, 0.18, 0.90))
        .flex()
        .items_center()
        .gap(px(4.0 * z))
        .child(
            div()
                .text_size(px(8.5 * z))
                .text_color(text_muted)
                .child(label.to_owned()),
        )
        .child(
            div()
                .text_size(px(9.0 * z))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(hsla(0.54, 0.85, 0.74, 0.96))
                .child(format!("{value:.2}")),
        )
}

fn render_port_row(
    port_id: PortId,
    label: &str,
    ty: PortType,
    side: HandlePosition,
    ctx: &NodeRenderContext,
    z: f32,
) -> impl IntoElement {
    let compat = ctx.port_compatibility(port_id);
    let is_origin = ctx
        .active_connection
        .as_ref()
        .is_some_and(|c| c.from.anchor == EdgeAnchor::Port(port_id));
    let is_valid_target = compat == Some(true);
    let is_invalid_target = compat == Some(false);
    let hovered = ctx.is_port_hovered(port_id);
    let highlighted = is_valid_target || is_origin || hovered;

    let dot_d = if highlighted { 12.5 * z } else { 10.0 * z };
    let dot_border = if highlighted {
        hsla(0.0, 0.0, 1.0, 0.98)
    } else {
        hsla(0.62, 0.22, 0.09, 0.95)
    };
    let socket = ctx.track_port(
        port_id,
        side,
        // Keep the socket anchor and the label in place while the dot grows.
        div()
            .w(px(10.0 * z))
            .h(px(10.0 * z))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .flex_none()
                    .w(px(dot_d))
                    .h(px(dot_d))
                    .rounded_full()
                    .bg(ty.color())
                    .border_2()
                    .border_color(dot_border),
            ),
    );

    let label_color = if is_valid_target || hovered {
        hsla(0.0, 0.0, 1.0, 1.0)
    } else {
        hsla(0.60, 0.12, 0.84, 0.94)
    };
    let type_color = Hsla {
        a: 0.78,
        ..ty.color()
    };

    let text_group = div()
        .flex()
        .items_center()
        .gap(px(4.0 * z))
        .child(
            div()
                .text_size(px(10.0 * z))
                .font_weight(if is_valid_target {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                })
                .text_color(label_color)
                .whitespace_nowrap()
                .child(label.to_owned()),
        )
        .child(
            div()
                .text_size(px(8.0 * z))
                .text_color(type_color)
                .whitespace_nowrap()
                .child(ty.label()),
        );

    let row = div()
        .flex()
        .items_center()
        .gap(px(5.0 * z))
        .opacity(if is_invalid_target { 0.24 } else { 1.0 });

    if side == HandlePosition::Left {
        row.child(socket).child(text_group)
    } else {
        row.child(text_group).child(socket)
    }
}
