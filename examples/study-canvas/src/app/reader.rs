use super::*;

impl StudyCanvasWorkspace {
    pub(super) fn placements(&self, ix: usize, cx: &mut Context<Self>) -> gpui_kit::Div {
        let graph = self.store.read(cx).graph();
        let engine = self.canvas.read(cx).engine();
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .p(px(5.))
            .rounded_md()
            .bg(AccentColor::Indigo.tint(self.dark()))
            .children(
                self.occurrences
                    .cards
                    .get(&ix)
                    .into_iter()
                    .flatten()
                    .enumerate()
                    .filter_map(|(n, &id)| {
                        let card = graph.nodes.get(&id)?;
                        let mut path = vec![];
                        let mut parent = card.hierarchy_parent().or(card.container);
                        let mut folded = engine.view().is_collapsed(id);
                        while let Some(p) = parent.and_then(|key| graph.nodes.get(&key)) {
                            folded |= engine.view().is_collapsed(p.id);
                            path.push(p.data.title.as_str());
                            parent = p.hierarchy_parent();
                        }
                        path.reverse();
                        Some(
                            div()
                                .id(("placement", n))
                                .p(px(5.))
                                .rounded_md()
                                .cursor_pointer()
                                .hover(|s| s.bg(gpui_kit::rgba(0x8086bb20)))
                                .text_size(px(11.))
                                .child(card.data.title.clone())
                                .child(div().text_size(px(10.)).child(format!(
                                    "{}{}",
                                    if folded { "Folded · " } else { "" },
                                    if path.is_empty() {
                                        "Root".into()
                                    } else {
                                        path.join(" › ")
                                    }
                                )))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.activate_card(id, Some(ix), window, cx);
                                })),
                        )
                    }),
            )
            .children(
                self.occurrences
                    .edges
                    .get(&ix)
                    .into_iter()
                    .flatten()
                    .enumerate()
                    .filter_map(|(n, &edge_id)| {
                        let edge = graph.edges.get(&edge_id)?;
                        let src = graph
                            .nodes
                            .get(&edge.source)
                            .map_or("Link", |node| node.data.title.as_str());
                        let dst = graph
                            .nodes
                            .get(&edge.target)
                            .map_or("Target", |node| node.data.title.as_str());
                        let subtitle = edge
                            .label
                            .as_deref()
                            .filter(|s| !s.trim().is_empty())
                            .map_or_else(
                                || "Relation note".into(),
                                |label| format!("Relation · {label}"),
                            );
                        Some(
                            div()
                                .id(("edge-placement", n))
                                .p(px(5.))
                                .rounded_md()
                                .cursor_pointer()
                                .hover(|s| s.bg(gpui_kit::rgba(0x8086bb20)))
                                .text_size(px(11.))
                                .child(format!("{src} → {dst}"))
                                .child(div().text_size(px(10.)).child(subtitle))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.activate_edge(edge_id, Some(ix), window, cx);
                                })),
                        )
                    }),
            )
    }

    pub(super) fn render_reader_pane(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Div {
        let dark = self.dark();
        let bg = if dark {
            hsla(0.62, 0.18, 0.125, 1.0)
        } else {
            hsla(0.11, 0.24, 0.985, 1.0)
        };
        let header_bg = if dark {
            hsla(0.62, 0.20, 0.145, 1.0)
        } else {
            hsla(0.11, 0.20, 0.96, 1.0)
        };
        let border = if dark {
            hsla(0.62, 0.16, 0.24, 1.0)
        } else {
            hsla(0.12, 0.16, 0.88, 1.0)
        };
        let title_col = if dark {
            hsla(0.0, 0.0, 0.94, 1.0)
        } else {
            hsla(0.62, 0.28, 0.16, 1.0)
        };
        let muted = if dark {
            hsla(0.60, 0.10, 0.66, 1.0)
        } else {
            hsla(0.62, 0.12, 0.44, 1.0)
        };

        let desk_bg = if dark {
            hsla(0.62, 0.18, 0.115, 1.0)
        } else {
            hsla(0.60, 0.18, 0.96, 1.0)
        };
        let sheet_bg = if dark {
            hsla(0.62, 0.16, 0.155, 1.0)
        } else {
            hsla(0.0, 0.0, 1.0, 1.0)
        };
        let body_ink = if dark {
            hsla(0.60, 0.10, 0.78, 1.0)
        } else {
            hsla(0.62, 0.16, 0.28, 1.0)
        };

        div()
            .size_full()
            .bg(bg)
            .border_r_1()
            .border_color(border)
            .flex()
            .flex_col()
            .overflow_hidden()
            // Reader document header
            .child(
                div()
                    .px(px(13.0))
                    .py(px(9.0))
                    .bg(header_bg)
                    .border_b_1()
                    .border_color(border)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(10.5))
                            .font_weight(FontWeight::BOLD)
                            .text_color(title_col)
                            .child("DOCUMENT READER & EXCERPTS"),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(10.0))
                            .text_color(muted)
                            .child("Page 2 of 14"),
                    ),
            )
            // Upper section: authentic paper document sheet with subtle inline highlights
            .child(
                div()
                    .flex_none()
                    .bg(desk_bg)
                    .border_b_1()
                    .border_color(border)
                    .p(px(11.0))
                    .child(
                        div()
                            .rounded(px(7.0))
                            .bg(sheet_bg)
                            .border_1()
                            .border_color(border)
                            .shadow_xs()
                            .px(px(14.0))
                            .py(px(13.0))
                            .flex()
                            .flex_col()
                            .gap(px(7.0))
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(title_col)
                                    .child("Spatial Knowledge Engines"),
                            )
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(title_col)
                                    .child("1. Introduction"),
                            )
                            .child(
                                div()
                                    .text_size(px(10.0))
                                    .line_height(px(14.5))
                                    .text_color(body_ink)
                                    .child("Modern reading canvases connect source documents to spatial maps. Keeping document storage synchronous lets desktop and web hosts render smoothly."),
                            )
                            .child(
                                div()
                                    .px(px(6.0))
                                    .py(px(4.0))
                                    .rounded(px(4.0))
                                    .bg(AccentColor::Indigo.frame_fill(dark))
                                    .text_size(px(10.0))
                                    .line_height(px(14.0))
                                    .text_color(title_col)
                                    .child("Separating ordered branch hierarchy, spatial container membership, and conceptual reference links lets maps reflow cleanly."),
                            )
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(title_col)
                                    .child("2. Orthogonal Topology Axes"),
                            )
                            .child(
                                div()
                                    .px(px(6.0))
                                    .py(px(4.0))
                                    .rounded(px(4.0))
                                    .bg(AccentColor::Teal.frame_fill(dark))
                                    .text_size(px(10.0))
                                    .line_height(px(14.0))
                                    .text_color(title_col)
                                    .child("Contour-threaded FlexTree packs variable-height cards in O(N) time while same-frame measurement eliminates connector lag."),
                            )
                            .child(
                                div()
                                    .pt(px(2.0))
                                    .text_center()
                                    .text_size(px(9.5))
                                    .text_color(muted)
                                    .child("2"),
                            ),
                    ),
            )
            .child(self.collector_controls(title_col, cx))
            // Lower section: Clipped Excerpts tray ready to drag onto canvas
            .child(
                div()
                    .px(px(12.0))
                    .py(px(7.0))
                    .bg(header_bg)
                    .border_b_1()
                    .border_color(border)
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(9.5))
                            .font_weight(FontWeight::BOLD)
                            .text_color(muted)
                            .child("CLIPPED EXCERPTS · DRAG TO MAP"),
                    )
                    .child(
                        div()
                            .text_size(px(9.5))
                            .text_color(muted)
                            .child(format!("{} clips", self.passages.len())),
                    ),
            )
            .child(
                div()
                    .id("reader-scroll")
                    .track_scroll(&self.reader_scroll)
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p(px(10.0))
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .children((0..self.passages.len()).map(|ix| self.reader_item(ix, sheet_bg, muted, cx))),
            )
    }

    pub(super) fn collector_controls(&self, ink: Hsla, cx: &mut Context<Self>) -> gpui_kit::Div {
        let graph = self.store.read(cx).graph();
        let dark = self.dark();
        let pin = self.pinned_collector.map(|target| target.parent);
        let destination = pin.map_or("Inbox", |id| {
            graph
                .nodes
                .get(&id)
                .map_or("Deleted branch", |n| n.data.title.as_str())
        });
        let candidate = self
            .active_node
            .filter(|id| Some(*id) != pin && graph.nodes.get(id).is_some_and(|n| !n.hidden));
        div()
            .flex()
            .flex_none()
            .items_center()
            .px(px(10.))
            .py(px(4.))
            .gap(px(4.))
            .text_color(ink)
            .text_size(px(11.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(format!("Collect to: {destination}")),
            )
            .when_some(candidate, |row, id| {
                row.child(
                    toolbar_btn("pin-collector", "Pin selected", true, dark)
                        .flex_none()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.pinned_collector = Some(CollectorTarget::new(id));
                            cx.notify();
                        })),
                )
            })
            .when(pin.is_some(), |row| {
                row.child(
                    toolbar_btn("clear-collector", "Clear", false, dark)
                        .flex_none()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.pinned_collector = None;
                            cx.notify();
                        })),
                )
            })
    }

    pub(super) fn reader_item(
        &self,
        ix: usize,
        sheet_bg: Hsla,
        muted: Hsla,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Stateful<gpui_kit::Div> {
        let passage = &self.passages[ix];
        let dark = self.dark();
        let count = self.occurrences.count_for_passage(&ix);
        let linked = (count > 0).then_some(count);
        let is_active = self.passage.map_or_else(
            || {
                self.active_node
                    .and_then(|id| self.occurrences.passages.get(&id))
                    .is_some_and(|ids| ids.contains(&ix))
                    || self
                        .canvas
                        .read(cx)
                        .engine()
                        .view()
                        .selection()
                        .edges
                        .iter()
                        .any(|edge_id| {
                            self.occurrences
                                .edge_passages
                                .get(edge_id)
                                .is_some_and(|ids| ids.contains(&ix))
                        })
            },
            |p| p == ix,
        );
        let weak = cx.weak_entity();
        let stripe = passage.accent.stripe(dark);
        let p_drag = ExternalDragPayload::new(
            passage.id.clone(),
            passage.title.clone(),
            passage.quote.clone(),
        )
        .with_source_ref(passage.page_ref.clone());
        let accent = passage.accent;

        div()
            .id(("passage", ix))
            .flex_none()
            .p(px(9.0))
            .rounded(px(8.0))
            .bg(if is_active {
                passage.accent.frame_fill(dark)
            } else {
                sheet_bg
            })
            .border_1()
            .border_color(if is_active {
                stripe
            } else {
                passage.accent.frame_border(dark)
            })
            .flex()
            .flex_col()
            .gap(px(4.0))
            .cursor_grab()
            .on_click(cx.listener(move |this, _, window, cx| this.view_excerpt(ix, window, cx)))
            .on_drag(p_drag, move |payload, _, _, cx| {
                let _ = weak.update(cx, |this, _| {
                    let style = this
                        .layout
                        .borrow()
                        .preset
                        .theme
                        .resolve_node_style(1, None);
                    *this.pending_drag.borrow_mut() =
                        Some(PendingExcerpt::new(&this.passages[ix], |n| {
                            this.card_measurer.measure_excerpt(n, style)
                        }));
                });
                cx.new(|_| DragPassageGhost::new(payload.clone(), accent, dark))
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(5.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(9.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(stripe)
                            .child(format!("{} · {}", passage.page_ref, passage.title)),
                    )
                    .when_some(linked, |row, count| {
                        row.child(
                            div()
                                .id(("view-excerpt", ix))
                                .flex_none()
                                .px(px(5.0))
                                .min_h(px(24.))
                                .rounded(px(4.5))
                                .text_size(px(9.0))
                                .line_height(px(9.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .bg(passage.accent.pill_bg(dark))
                                .text_color(stripe)
                                .flex()
                                .items_center()
                                .child("View")
                                .when(count > 1, |pill| pill.child(format!(" · {count}")))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.view_excerpt(ix, window, cx);
                                })),
                        )
                    })
                    .child(
                        div()
                            .id(("excerpt-btn", ix))
                            .flex_none()
                            .flex()
                            .items_center()
                            .px(px(5.5))
                            .min_h(px(24.))
                            .rounded(px(4.5))
                            .bg(passage.accent.tint(dark))
                            .border_1()
                            .border_color(Hsla { a: 0.32, ..stripe })
                            .text_size(px(9.0))
                            .line_height(px(9.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(stripe)
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.quick_add_excerpt(ix, window, cx);
                            }))
                            .child("+ Map"),
                    ),
            )
            .child(
                div()
                    .text_size(px(10.0))
                    .line_height(px(14.0))
                    .text_color(muted)
                    .child(passage.quote.clone()),
            )
            .when(self.chooser == Some(ix), |col| {
                col.child(self.placements(ix, cx))
            })
    }
}
