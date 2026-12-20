use super::*;

impl StudyCanvasWorkspace {
    pub(super) fn camera_strip(&self, dark: bool, cx: &mut Context<Self>) -> gpui_kit::Div {
        let store = self.store.read(cx).document();
        let (can_undo, can_redo) = (store.can_undo(), store.can_redo());
        let zoom = self.canvas.read(cx).viewport().zoom;
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(2.))
            .child(
                toolbar_btn("undo", "Undo", false, dark)
                    .opacity(if can_undo { 1.0 } else { 0.4 })
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.canvas.update(cx, |c, cx| {
                            let _ = c.undo(window, cx);
                        });
                        cx.notify();
                    })),
            )
            .child(
                toolbar_btn("redo", "Redo", false, dark)
                    .opacity(if can_redo { 1.0 } else { 0.4 })
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.canvas.update(cx, |c, cx| {
                            let _ = c.redo(window, cx);
                        });
                        cx.notify();
                    })),
            )
            .child(self.render_camera_tools(dark, cx))
            .child(
                div()
                    .w(px(48.))
                    .text_center()
                    .text_size(px(12.))
                    .line_height(px(12.))
                    .font_features(tabular())
                    .text_color(gpui_kit::rgb(if dark { 0xd5d9ff } else { 0x364273 }))
                    .child(format!("{:.0}%", zoom * 100.)),
            )
            .child(
                chrome::zoom_button(false, dark).on_click(cx.listener(|this, _, window, cx| {
                    this.canvas.update(cx, |c, cx| {
                        c.zoom_by(1.0 / 1.25, Some(ViewportTransition::FAST), window, cx);
                    });
                    cx.notify();
                })),
            )
            .child(
                toolbar_btn("zoom-fit", "Fit", false, dark).on_click(cx.listener(
                    |this, _, window, cx| {
                        this.fit_layout(28.0, Some(ViewportTransition::FAST), window, cx);
                        cx.notify();
                    },
                )),
            )
            .child(
                chrome::zoom_button(true, dark).on_click(cx.listener(|this, _, window, cx| {
                    this.canvas.update(cx, |c, cx| {
                        c.zoom_by(1.25, Some(ViewportTransition::FAST), window, cx);
                    });
                    cx.notify();
                })),
            )
    }
    pub(super) fn render_toolbar(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Div {
        let dark = self.dark();
        let canvas = self.canvas.read(cx);
        let tool_mode = canvas.engine().tool_mode();
        let focus_root = canvas.engine().view().focus_root();
        let fold_target = self.active_node.unwrap_or(self.root_id);
        let collapsed = canvas.engine().view().is_collapsed(fold_target);
        let can_fold = collapsed || canvas.engine().view().has_branch_children(fold_target);
        let active_layout = self.layout.borrow().mode;
        let border = gpui_kit::rgba(0x8692ae38);
        let sep = || div().flex_none().w(px(1.)).h(px(16.)).bg(border);
        div()
            .flex_none()
            .h(px(40.))
            .border_b_1()
            .border_color(border)
            .bg(gpui_kit::rgb(if dark { 0x181d2a } else { 0xf8f9fc }))
            .child(
                div()
                    .id("tool-strip")
                    .size_full()
                    .flex()
                    .items_center()
                    .px(px(12.))
                    .overflow_x_scroll()
                    .gap(px(6.))
                    .child(
                        segmented_track(dark).children(
                            [
                                ("mode-spatial", "Spatial", CanvasMode::SpatialHypertext),
                                ("mode-mindmap", "Mindmap", CanvasMode::Mindmap),
                            ]
                            .map(|(id, label, mode)| {
                                segmented_btn(id, label, self.canvas_mode == mode, dark).on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        this.set_canvas_mode(mode, cx)
                                    }),
                                )
                            }),
                        ),
                    )
                    .child(
                        segmented_track(dark).children(
                            [
                                ("tool-select", "Select", ToolMode::Select),
                                ("tool-hand", "Hand", ToolMode::Hand),
                                ("tool-connect", "Link", ToolMode::Connect),
                                ("tool-lasso", "Lasso", ToolMode::Lasso),
                            ]
                            .map(|(id, label, tool)| {
                                segmented_btn(id, label, tool_mode == tool, dark).on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        this.canvas.update(cx, |c, cx| c.set_tool_mode(tool, cx));
                                        cx.notify();
                                    }),
                                )
                            }),
                        ),
                    )
                    .child(
                        segmented_track(dark).children(
                            [
                                ("layout-bilateral", "Bilateral", ActiveLayout::Bilateral),
                                ("layout-right", "Right", ActiveLayout::Right),
                                ("layout-outline", "Outline", ActiveLayout::Outline),
                                ("layout-shoal", "Shoal", ActiveLayout::ShoalDag),
                            ]
                            .map(|(id, label, mode)| {
                                segmented_btn(id, label, mode == active_layout, dark).on_click(
                                    cx.listener(move |this, _, window, cx| {
                                        this.apply_mindmap_layout(mode, true, window, cx)
                                    }),
                                )
                            }),
                        ),
                    )
                    .child(sep())
                    .child(
                        toolbar_btn(
                            "route-obstacles",
                            "Ortho",
                            self.store.read(cx).routing_enabled(),
                            dark,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.toggle_obstacle_routing(cx);
                        })),
                    )
                    .when(can_fold, |bar| {
                        bar.child(
                            toolbar_btn(
                                "action-fold",
                                if collapsed { "Unfold" } else { "Fold" },
                                collapsed,
                                dark,
                            )
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.canvas.update(cx, |c, cx| {
                                        c.toggle_collapse(fold_target, window, cx)
                                    });
                                    cx.notify();
                                },
                            )),
                        )
                    })
                    .child(
                        toolbar_btn("action-focus", "Focus", focus_root.is_some(), dark).on_click(
                            cx.listener(move |this, _, window, cx| {
                                let next = if focus_root.is_some() {
                                    None
                                } else {
                                    Some(this.active_node.unwrap_or(this.focus_demo_id))
                                };
                                this.canvas.update(cx, |c, cx| {
                                    c.set_focus_root(next, true, window, cx);
                                });
                                cx.notify();
                            }),
                        ),
                    )
                    .child(sep())
                    .child(self.render_theme_tools(dark, cx))
                    .child(
                        toolbar_btn("grid", "Grid", false, dark)
                            .on_click(cx.listener(|this, _, _, cx| this.cycle_grid(cx))),
                    ),
            )
    }

    pub(super) fn render_status_bar(&self, cx: &mut Context<Self>) -> gpui_kit::Div {
        let dark = self.dark();
        div()
            .h(px(if self.edit.active.is_some() { 36. } else { 26. }))
            .w_full()
            .flex_none()
            .px(px(14.0))
            .bg(if dark {
                hsla(0.62, 0.20, 0.11, 1.0)
            } else {
                hsla(0.60, 0.20, 0.96, 1.0)
            })
            .border_t_1()
            .border_color(if dark {
                hsla(0.62, 0.16, 0.22, 1.0)
            } else {
                hsla(0.60, 0.16, 0.88, 1.0)
            })
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_size(px(10.5))
                    .text_color(if dark {
                        hsla(0.60, 0.10, 0.70, 1.0)
                    } else {
                        hsla(0.62, 0.14, 0.42, 1.0)
                    })
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(self.status_banner.clone()),
            )
            .when_some(self.active_tag.borrow().clone(), |row, tag| {
                row.child(
                    toolbar_btn("clear-tags", "Clear filter", true, dark).on_click(cx.listener(
                        move |this, _, window, cx| this.toggle_tag_filter(tag.clone(), window, cx),
                    )),
                )
            })
            .when(self.edit.active.is_some(), |row| {
                row.children(
                    [
                        ("draft-discard", "Discard Draft", EditExitMode::Discard),
                        ("draft-save", "Save", EditExitMode::Commit),
                    ]
                    .into_iter()
                    .map(|(id, label, mode)| {
                        toolbar_btn(id, label, mode == EditExitMode::Commit, dark).on_mouse_down(
                            gpui_kit::MouseButton::Left,
                            cx.listener(move |this, _, window, cx| {
                                window.prevent_default();
                                cx.stop_propagation();
                                this.finish_title_edit(mode, window, cx);
                            }),
                        )
                    }),
                )
            })
            .when(self.edit.active.is_none(), |row| {
                row.child(
                    div()
                        .text_size(px(10.))
                        .text_color(AccentColor::Teal.stripe(dark))
                        .child("F Fold · Enter Sibling · Tab Child · Esc Return"),
                )
            })
    }
}
pub(super) fn segmented_track(dark: bool) -> gpui_kit::Div {
    div()
        .flex()
        .items_center()
        .flex_none()
        .gap(px(2.0))
        .p(px(2.0))
        .rounded(px(7.0))
        .bg(if dark {
            hsla(0.62, 0.18, 0.165, 1.0)
        } else {
            hsla(0.60, 0.18, 0.945, 1.0)
        })
}

pub(super) fn segmented_btn(
    id: &'static str,
    label: &'static str,
    active: bool,
    dark: bool,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id(id)
        .flex_none()
        .px(px(7.))
        .h(px(25.))
        .flex()
        .items_center()
        .active(|s| s.bg(gpui_kit::rgba(0x94a4dc58)))
        .rounded(px(5.0))
        .bg(if active {
            if dark {
                hsla(0.62, 0.22, 0.26, 1.0)
            } else {
                hsla(0.0, 0.0, 1.0, 1.0)
            }
        } else {
            hsla(0.0, 0.0, 0.0, 0.0)
        })
        .when(active, |el| el.shadow_2xs())
        .text_size(px(11.0))
        .line_height(px(11.))
        .font_weight(if active {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .text_color(if active {
            if dark {
                hsla(0.0, 0.0, 0.98, 1.0)
            } else {
                hsla(0.64, 0.58, 0.42, 1.0)
            }
        } else if dark {
            hsla(0.60, 0.10, 0.72, 1.0)
        } else {
            hsla(0.62, 0.14, 0.40, 1.0)
        })
        .cursor_pointer()
        .child(label)
}

pub(super) fn toolbar_btn(
    id: &'static str,
    label: impl IntoElement,
    active: bool,
    dark: bool,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id(id)
        .flex_none()
        .px(px(7.))
        .h(px(26.))
        .flex()
        .items_center()
        .active(|s| s.bg(gpui_kit::rgba(0x94a4dc58)))
        .rounded(px(6.0))
        .bg(if active {
            hsla(0.64, 0.68, 0.52, if dark { 0.26 } else { 0.14 })
        } else {
            hsla(0.0, 0.0, 0.0, 0.0)
        })
        .hover(move |s| {
            s.bg(if dark {
                hsla(0.62, 0.18, 0.22, 1.0)
            } else {
                hsla(0.60, 0.18, 0.93, 1.0)
            })
        })
        .text_size(px(11.0))
        .line_height(px(11.))
        .font_weight(if active {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .text_color(if active {
            hsla(0.64, 0.68, if dark { 0.72 } else { 0.44 }, 1.0)
        } else if dark {
            hsla(0.60, 0.10, 0.80, 1.0)
        } else {
            hsla(0.62, 0.16, 0.34, 1.0)
        })
        .cursor_pointer()
        .child(label)
}
