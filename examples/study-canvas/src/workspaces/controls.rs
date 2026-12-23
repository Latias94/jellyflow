use super::*;
use jellyflow::LogicalKey;
use jellyflow_gpui_kit::key_sample_from_keystroke;
use jellyflow_mindmap::reveal_node_compacted_with_options;

impl Research {
    pub(super) fn sync_hud(&mut self, cx: &mut Context<Self>) {
        let size = self.canvas.read(cx).viewport_size();
        if size == self.last_viewport_size {
            return;
        }
        self.last_viewport_size = size;
        cx.notify();
        self.canvas.update(cx, |canvas, cx| {
            let panel = |x: f32, w, h| {
                ViewRect::new(
                    ViewPoint::new(x, size.height - h - 14.),
                    ViewSize::new(w, h),
                )
            };
            let rects = match self.kind {
                ArgumentFlow => argument::panels(size),
                GenealogyTimeline if self.timeline.is_some() => vec![panel(
                    (size.width - timeline::WIDTH) / 2.,
                    timeline::WIDTH,
                    48.,
                )],
                KnowledgeGraph => vec![panel((size.width - 450.) / 2., 450., 40.)],
                _ => vec![],
            };
            canvas.set_occluders(&rects, cx);
        });
    }
    pub(super) fn fit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_hud(cx);
        self.canvas.update(cx, |canvas, cx| {
            canvas.fit_view(
                if self.kind == ArgumentFlow { 16. } else { 24. },
                None,
                window,
                cx,
            );
        });
        cx.notify();
    }
    pub(super) fn cancel_peek(&mut self, cx: &mut Context<Self>) {
        if self.peek.is_some()
            && self.canvas.update(cx, |canvas, cx| {
                end_peek_with_layout(canvas, &tree::policy(), tree::compaction(false), cx);
                !canvas.is_peek_reveal_active()
            })
        {
            self.peek = None;
            cx.notify();
        }
    }

    pub(super) fn hover_review(&mut self, id: NodeId, hovered: bool, cx: &mut Context<Self>) {
        if !hovered {
            if self.peek == Some(id) {
                self.cancel_peek(cx);
            }
            return;
        }
        if self.editor.is_some()
            || cx.has_active_drag()
            || self.canvas.read(cx).has_active_gesture()
        {
            return;
        }
        let shown = self.canvas.update(cx, |canvas, cx| {
            begin_peek_with_layout(canvas, &tree::policy(), id, tree::compaction(false), cx)
        });
        if shown {
            self.peek = Some(id);
            cx.notify();
        } else {
            self.cancel_peek(cx);
        }
    }

    pub(super) fn reveal(&mut self, id: NodeId, cx: &mut Context<Self>) {
        if self.peek != Some(id) {
            self.cancel_peek(cx);
            if self.peek.is_some() {
                return;
            }
        }
        let committing = self.peek.take().is_some();
        let restore = self.canvas.update(cx, |canvas, cx| {
            canvas.sync_now(cx);
            if committing && let Some(restore) = canvas.commit_peek_reveal(cx) {
                return Some(restore);
            }
            let (plan, _) = reveal_node_compacted_with_options(
                self.store.read(cx),
                &mut canvas.engine_mut(),
                &tree::policy(),
                &mut LayoutScratch::default(),
                id,
                RevealOptions::default().with_restore_selection(true),
                tree::compaction(false),
                None,
            )
            .ok()??;
            cx.notify();
            Some(plan.restore)
        });
        if let Some(restore) = restore {
            self.returns.push(restore, self.review);
            self.review = Some(id);
            cx.notify();
        }
    }
    pub fn shortcut(
        &mut self,
        key: &gpui_kit::Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        use gpui_kit::Focusable as _;
        let focused = self
            .editor
            .as_ref()
            .map(|editor| editor.input.read(cx))
            .filter(|input| input.focus_handle(cx).is_focused(window));
        if focused.is_some_and(|input| input.is_composing()) {
            return false;
        }
        let Some(key) = key_sample_from_keystroke(key) else {
            self.cancel_peek(cx);
            return false;
        };
        let editor_focused = focused.is_some();
        if self.kind == GenealogyTimeline && timeline::step(self, key, window, cx) {
            return true;
        }
        if key.key == LogicalKey::Escape {
            match escape_target(
                self.canvas.read(cx).has_active_gesture(),
                cx.has_active_drag(),
                || {
                    self.canvas
                        .update(cx, |c, cx| c.has_text_selection(window, cx))
                },
                editor_focused,
            ) {
                EscapeTarget::Canvas => return false,
                EscapeTarget::Sidebar => {
                    tree::escape(self, window, cx);
                    return true;
                }
                EscapeTarget::Workspace => {}
            }
        }
        if editor_focused {
            if key.key == LogicalKey::Enter && (key.modifiers.control || key.modifiers.meta) {
                tree::save_draft(self, false, window, cx);
                return true;
            }
            return false;
        }
        if let Some(id) = self.peek {
            if key.key == LogicalKey::Enter && key.modifiers == Default::default() {
                self.reveal(id, cx);
                return true;
            }
            self.cancel_peek(cx);
            if key.key == LogicalKey::Escape {
                return true;
            }
        }
        if self.kind == ExtractionTree
            && key.key == LogicalKey::F2
            && let Some(id) = tree::edit_target(
                self.store.read(cx).graph(),
                &self.canvas.read(cx).selection(),
                self.review,
                self.report,
            )
        {
            return tree::edit(self, id, window, cx);
        }
        if key.key != LogicalKey::Escape {
            return false;
        }
        let previous = self.canvas.update(cx, |canvas, cx| {
            canvas.sync_now(cx);
            let store = self.store.read(cx);
            let mut engine = canvas.engine_mut();
            let (_, previous) = pop_reveal_return_compacted(
                &mut self.returns,
                store,
                &mut engine,
                &tree::policy(),
                &mut LayoutScratch::default(),
                tree::compaction(false),
                None,
            )
            .ok()??;
            let previous = previous.filter(|id| store.graph().nodes.contains_key(id));
            cx.notify();
            Some(previous)
        });
        let Some(previous) = previous else {
            if self.active != 0 {
                self.filter(0, cx);
                return true;
            }
            return escape_focus_or_selection(&self.canvas, window, cx);
        };
        self.review = previous;
        cx.notify();
        true
    }
    pub(super) fn filter(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some((_, nodes)) = self.filters.get(index) else {
            return;
        };
        self.active = index;
        let mode = if index == 0 {
            EmphasisMode::None
        } else {
            EmphasisMode::custom_nodes(nodes.iter().copied())
        };
        self.canvas
            .update(cx, |canvas, cx| canvas.set_emphasis_mode(mode, cx));
        cx.notify();
    }
}
pub(super) fn button(label: &'static str, active: bool) -> gpui_kit::Stateful<Div> {
    pill(label, active).child(label)
}
pub(super) fn zoom_button(plus: bool) -> gpui_kit::Stateful<Div> {
    pill(if plus { "zoom-in" } else { "zoom-out" }, false)
        .child(zoom_symbol(plus, rgb(MUTED).into()))
}
pub(super) fn pill(id: &'static str, active: bool) -> gpui_kit::Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .px(px(13.))
        .h(px(30.))
        .flex()
        .items_center()
        .rounded_full()
        .text_size(px(12.))
        .line_height(px(12.))
        .font_weight(FontWeight::SEMIBOLD)
        .cursor_pointer()
        .text_color(rgb(if active { 0xffffff } else { MUTED }))
        .bg(rgb(if active { INK } else { 0xffffff }))
        .hover(move |s| s.bg(rgb(if active { BLUE } else { 0xeef2fa })))
        .active(|s| s.bg(rgb(0xc1d4ed)))
}
impl Render for Research {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let host = cx.weak_entity();
        let last_size = self.last_viewport_size;
        let zoom = self.canvas.read(cx).viewport().zoom;
        div()
            .size_full()
            .flex()
            .bg(rgb(0xffffff))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .relative()
                            .overflow_hidden()
                            .child(self.canvas.clone())
                            .on_children_prepainted(move |children, window, _| {
                                let Some(bounds) = children.first() else {
                                    return;
                                };
                                let size = ViewSize::new(
                                    bounds.size.width.into(),
                                    bounds.size.height.into(),
                                );
                                if size.is_positive_finite() && size != last_size {
                                    let host = host.clone();
                                    window.on_next_frame(move |window, cx| {
                                        let _ = host.update(cx, |this, cx| {
                                            if this.last_viewport_size.is_positive_finite() {
                                                this.sync_hud(cx);
                                            } else {
                                                this.fit(window, cx);
                                            }
                                        });
                                    });
                                }
                            })
                            .when(self.kind == ArgumentFlow, |d| {
                                d.children(argument::hud(self.last_viewport_size))
                            })
                            .when(self.kind == GenealogyTimeline, |d| {
                                d.child(timeline::scrubber(self, cx))
                            })
                            .when(self.kind == KnowledgeGraph, |d| {
                                d.child(
                                    div()
                                        .absolute()
                                        .bottom(px(14.))
                                        .w_full()
                                        .flex()
                                        .justify_center()
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .occlude()
                                                .gap(px(3.))
                                                .rounded_full()
                                                .bg(rgb(0xffffff))
                                                .p(px(4.))
                                                .shadow_sm()
                                                .border_1()
                                                .border_color(tint(INK, 25))
                                                .child(
                                                    div()
                                                        .pl(px(12.))
                                                        .pr(px(6.))
                                                        .text_size(px(12.))
                                                        .line_height(px(12.))
                                                        .text_color(rgb(MUTED))
                                                        .child("Filter"),
                                                )
                                                .children(self.filters.iter().enumerate().map(
                                                    |(i, (name, _))| {
                                                        button(name, self.active == i).on_click(
                                                            cx.listener(move |this, _, _, cx| {
                                                                this.filter(i, cx)
                                                            }),
                                                        )
                                                    },
                                                )),
                                        ),
                                )
                            }),
                    )
                    .child(
                        div()
                            .h(px(42.))
                            .flex_none()
                            .border_t_1()
                            .border_color(tint(INK, 26))
                            .px(px(16.))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .text_size(px(12.))
                            .line_height(px(12.))
                            .text_color(rgb(MUTED))
                            .child(div().flex_1().min_w_0().truncate().child(self.legend))
                            .when(self.kind == GenealogyTimeline, |d| {
                                d.children(self.filters.iter().enumerate().map(|(i, (name, _))| {
                                    button(name, self.active == i).on_click(
                                        cx.listener(move |this, _, _, cx| this.filter(i, cx)),
                                    )
                                }))
                            })
                            .child(zoom_button(false).on_click(cx.listener(|this, _, w, cx| {
                                this.canvas.update(cx, |c, cx| c.zoom_by(0.8, None, w, cx))
                            })))
                            .child(
                                div()
                                    .w(px(48.))
                                    .text_center()
                                    .font_features(tabular())
                                    .child(format!("{:.0}%", 100. * zoom)),
                            )
                            .child(zoom_button(true).on_click(cx.listener(|this, _, w, cx| {
                                this.canvas.update(cx, |c, cx| c.zoom_by(1.25, None, w, cx))
                            })))
                            .child(
                                button("Fit view", false)
                                    .on_click(cx.listener(|this, _, w, cx| this.fit(w, cx))),
                            ),
                    ),
            )
            .when(self.kind == ExtractionTree, |el| {
                el.child(tree::outline(self, cx))
            })
    }
}
