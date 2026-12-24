use super::ShaderGraphWorkspace;
use super::editing::RenameExit;
use crate::model::{NodeTemplate, PortType, ShaderStore};
use gpui_kit::{
    Context, FontWeight, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, hsla, prelude::FluentBuilder as _,
    px,
};
use jellyflow::{
    ConnectionEndpoint, DocumentKey, EdgeAnchor, EdgeId, EdgeKind, GraphSource, NodeId,
    PortDirection, ViewSize, WireDrop,
};

#[derive(Debug, Clone, Copy, PartialEq)]
struct ReconnectSnapshot {
    document: DocumentKey,
    source: ConnectionEndpoint,
    target: ConnectionEndpoint,
}

impl ReconnectSnapshot {
    fn capture(store: &impl GraphSource, edge: EdgeId) -> Option<Self> {
        let edge = store.edge(edge)?;
        Some(Self {
            document: store.document_key(),
            source: ConnectionEndpoint::new(edge.source, edge.source_anchor),
            target: ConnectionEndpoint::new(edge.target, edge.target_anchor),
        })
    }
}

#[derive(Debug, Clone)]
pub(super) struct QuickAddMenu {
    wire: WireDrop,
    reconnect: Option<ReconnectSnapshot>,
    origin_dir: PortDirection,
    origin_ty: PortType,
    templates: Vec<NodeTemplate>,
    pub(super) query: String,
}

impl QuickAddMenu {
    pub(super) fn origin_exists(&self, store: &ShaderStore) -> bool {
        self.wire
            .reconnecting_edge
            .is_none_or(|(edge, _)| self.reconnect_valid(store, edge))
            && matches!(self.wire.from.anchor, EdgeAnchor::Port(id) if store.graph().ports.get(&id).is_some_and(|p| {
                p.node == self.wire.from.node && p.direction == self.origin_dir && p.data.ty == self.origin_ty
            }))
    }

    fn reconnect_valid(&self, store: &impl GraphSource, edge: EdgeId) -> bool {
        self.reconnect.is_some() && self.reconnect == ReconnectSnapshot::capture(store, edge)
    }

    fn filtered(&self) -> Vec<NodeTemplate> {
        let q = self.query.trim().to_ascii_lowercase();
        if q.is_empty() {
            return self.templates.clone();
        }
        self.templates
            .iter()
            .copied()
            .filter(|t| t.label().to_ascii_lowercase().contains(&q))
            .collect()
    }
}

impl ShaderGraphWorkspace {
    pub(super) fn open_quick_add_for_wire(
        &mut self,
        wire: WireDrop,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let origin_info = {
            let g = self.store.read(cx).graph();
            match wire.from.anchor {
                EdgeAnchor::Port(pid) => g.ports.get(&pid).map(|p| (p.direction, p.data.ty)),
                _ => None,
            }
        };
        let Some((origin_dir, origin_ty)) = origin_info else {
            return;
        };
        let reconnect = if let Some((edge, _)) = wire.reconnecting_edge {
            let Some(snapshot) = ReconnectSnapshot::capture(self.store.read(cx), edge) else {
                return;
            };
            Some(snapshot)
        } else {
            None
        };
        self.finish_rename(RenameExit::Suspend, window, cx);
        self.context_menu = None;
        let mut templates: Vec<NodeTemplate> = NodeTemplate::ALL
            .iter()
            .copied()
            .filter(|t| t.matches_wire(origin_dir, origin_ty))
            .collect();
        templates.push(NodeTemplate::Reroute(origin_ty));
        self.quick_add = Some(QuickAddMenu {
            wire,
            reconnect,
            origin_dir,
            origin_ty,
            templates,
            query: String::new(),
        });
        window.focus(&self.quick_add_focus, cx);
        self.status_banner = format!(
            "Wire dropped ({}) — type to filter, Enter to spawn & wire, or Esc to cancel.",
            origin_ty.label()
        );
        cx.notify();
    }

    fn handle_quick_add_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = self.quick_add.as_mut() else {
            return;
        };
        cx.stop_propagation();
        let key = event.keystroke.key.as_str();
        match key {
            "escape" => self.dismiss_quick_add(window, cx),
            "enter" => {
                if let Some(first) = menu.filtered().into_iter().next() {
                    self.commit_quick_add(first, window, cx);
                }
            }
            "backspace" => {
                menu.query.pop();
                cx.notify();
            }
            _ => {
                if !event.keystroke.modifiers.control
                    && !event.keystroke.modifiers.platform
                    && !event.keystroke.modifiers.alt
                    && let Some(ch) = event.keystroke.key_char.as_deref()
                {
                    for c in ch.chars() {
                        if !c.is_control() {
                            menu.query.push(c);
                        }
                    }
                    cx.notify();
                }
            }
        }
    }

    pub(super) fn commit_quick_add(
        &mut self,
        template: NodeTemplate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = self.quick_add.as_ref() else {
            return;
        };
        let result = self.store.update(cx, |store, cx| {
            let result = menu.spawn_connected(store, template);
            if result.is_ok() {
                cx.notify();
            }
            result
        });
        match result {
            Ok(node) => {
                self.dismiss_quick_add(window, cx);
                self.canvas
                    .update(cx, |canvas, cx| canvas.select_node(Some(node), cx));
                self.status_banner =
                    format!("Spawned & wired {} atomically at cursor.", template.label());
                self.reconcile_document(cx);
            }
            Err(error) => {
                self.status_banner = format!(
                    "Cannot add {}: {error}. Click the filter to retry.",
                    template.label()
                );
                self.focus_canvas(window, cx);
            }
        }
        cx.notify();
    }

    pub(super) fn dismiss_quick_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.quick_add.take().is_some() {
            self.focus_canvas(window, cx);
            cx.notify();
        }
    }

    pub(super) fn render_quick_add_popup(
        &self,
        menu: &QuickAddMenu,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let clamped = self.canvas.read(cx).clamp_overlay_pos(
            menu.wire.view_pos,
            ViewSize::new(228.0, 268.0),
            12.0,
        );
        let left = clamped.x;
        let top = clamped.y;
        let filtered = menu.filtered();

        div()
            .id("quick-add-popup")
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                this.dismiss_quick_add(window, cx);
            }))
            .track_focus(&self.quick_add_focus)
            .on_key_down(cx.listener(Self::handle_quick_add_key_down))
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(228.0))
            .rounded(px(9.0))
            .bg(hsla(0.62, 0.24, 0.13, 0.98))
            .border_1()
            .border_color(menu.origin_ty.color())
            .p(px(6.0))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(
                div()
                    .px(px(6.0))
                    .py(px(4.0))
                    .border_b_1()
                    .border_color(hsla(0.62, 0.18, 0.24, 0.9))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(10.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(0.0, 0.0, 0.94, 1.0))
                            .child(format!("Add Compatible ({})", menu.origin_ty.label())),
                    )
                    .child(
                        div()
                            .id("quick-add-close")
                            .text_size(px(10.0))
                            .text_color(hsla(0.60, 0.14, 0.65, 1.0))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.dismiss_quick_add(window, cx);
                            }))
                            .child("Esc"),
                    ),
            )
            // Live keyboard search filter box
            .child(
                div()
                    .id("quick-add-filter")
                    .on_click(
                        cx.listener(|this, _, window, cx| window.focus(&this.quick_add_focus, cx)),
                    )
                    .px(px(7.0))
                    .py(px(4.0))
                    .rounded(px(5.0))
                    .bg(hsla(0.62, 0.26, 0.09, 1.0))
                    .border_1()
                    .border_color(hsla(0.62, 0.18, 0.28, 0.9))
                    .text_size(px(10.0))
                    .text_color(if menu.query.is_empty() {
                        hsla(0.60, 0.12, 0.52, 0.95)
                    } else {
                        hsla(0.0, 0.0, 0.95, 1.0)
                    })
                    .child(if menu.query.is_empty() {
                        "Type to filter · Enter to add...".to_owned()
                    } else {
                        format!("{}|", menu.query)
                    }),
            )
            .when(filtered.is_empty(), |box_el| {
                box_el.child(
                    div()
                        .px(px(7.0))
                        .py(px(6.0))
                        .text_size(px(10.0))
                        .text_color(hsla(0.60, 0.12, 0.58, 0.9))
                        .child("No matching compatible nodes."),
                )
            })
            .children(filtered.into_iter().enumerate().map(|(idx, tmpl)| {
                div()
                    .id(("quick-add-item", idx))
                    .px(px(7.0))
                    .py(px(5.0))
                    .rounded(px(5.0))
                    .bg(if idx == 0 {
                        hsla(0.54, 0.42, 0.20, 0.82)
                    } else {
                        hsla(0.0, 0.0, 0.0, 0.0)
                    })
                    .cursor_pointer()
                    .hover(|s| s.bg(hsla(0.54, 0.50, 0.26, 0.95)))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.commit_quick_add(tmpl, window, cx);
                    }))
                    .child(
                        div()
                            .w(px(6.5))
                            .h(px(6.5))
                            .rounded_full()
                            .bg(tmpl.category().badge_color()),
                    )
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(hsla(0.0, 0.0, 0.92, 0.96))
                            .child(tmpl.label()),
                    )
            }))
    }
}

impl QuickAddMenu {
    pub(super) fn spawn_connected(
        &self,
        store: &mut ShaderStore,
        template: NodeTemplate,
    ) -> Result<NodeId, String> {
        let key = template
            .find_matching_port_key(self.origin_dir, self.origin_ty)
            .ok_or("No compatible port")?;
        let (node, ports) = template.build_node_and_ports(self.wire.canvas_pos);
        let id = node.id;
        let port = ports
            .iter()
            .find(|p| p.key == key)
            .ok_or("Missing template port")?;
        let endpoint = ConnectionEndpoint::port(id, port.id);
        let (source, target) = match self.origin_dir {
            PortDirection::Out => (self.wire.from, endpoint),
            PortDirection::In => (endpoint, self.wire.from),
        };
        store
            .transaction(|tx| {
                tx.add_node_with_ports(node, ports)?;
                if let Some((edge, moved_end)) = self.wire.reconnecting_edge {
                    if !self.reconnect_valid(&tx.as_source(), edge) {
                        return Err(jellyflow::ConnectionRejection::Custom(
                            "Reconnect edge changed while Quick Add was open".into(),
                        )
                        .into());
                    }
                    tx.reconnect(edge, moved_end, endpoint)?;
                } else {
                    tx.connect(source, target, EdgeKind::Flow)?;
                }
                Ok(id)
            })
            .map_err(|error| error.to_string())
    }
}
