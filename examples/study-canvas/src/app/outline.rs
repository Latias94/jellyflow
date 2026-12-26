use super::*;
pub(super) fn outline_target(
    active: Option<NodeId>,
    selection: &jellyflow::Selection,
) -> Option<NodeId> {
    active.filter(|id| {
        selection.nodes.len() == 1
            && selection.nodes.contains(id)
            && selection.edges.is_empty()
            && selection.structural_branches.is_empty()
    })
}

// Preserve the view's membership and branch order. Only visible branch roots can
// be grouped under a visible frame, along with their own projected descendants.
pub(super) fn outline_rows(
    graph: &StudyGraph,
    projection: Vec<jellyflow::OutlineRow>,
) -> Vec<jellyflow::OutlineRow> {
    let visible: FxHashSet<_> = projection.iter().map(|row| row.node).collect();
    let mut children = FxHashMap::<_, Vec<_>>::default();
    let mut roots = Vec::new();
    for row in &projection {
        let Some(n) = graph.nodes.get(&row.node) else {
            continue;
        };
        let parent = row.parent.or(n.container).filter(|id| visible.contains(id));
        if let Some(parent) = parent {
            children.entry(parent).or_default().push(*row);
        } else {
            roots.push(*row);
        }
    }
    for (owner, members) in &mut children {
        if graph.nodes.get(owner).is_some_and(|n| n.is_container) {
            members.sort_by_key(|r| (graph.nodes[&r.node].sibling_order, r.node));
        }
    }
    let mut rows = Vec::with_capacity(visible.len());
    let mut seen = FxHashSet::default();
    // A legal combination of spatial and branch relationships can form a cycle.
    let mut pending = Vec::new();
    for root in roots.into_iter().chain(projection) {
        pending.push((root, 0));
        while let Some((mut row, depth)) = pending.pop() {
            if !seen.insert(row.node) || !graph.nodes.contains_key(&row.node) {
                continue;
            }
            row.depth = depth;
            rows.push(row);
            if let Some(group) = children.remove(&row.node) {
                pending.extend(group.into_iter().rev().map(|child| (child, depth + 1)));
            }
        }
    }
    rows
}

impl StudyCanvasWorkspace {
    pub(super) fn render_outline_pane(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Div {
        let dark = self.dark();
        let bg = if dark {
            hsla(0.62, 0.18, 0.125, 1.0)
        } else {
            hsla(0.60, 0.20, 0.99, 1.0)
        };
        let header_bg = if dark {
            hsla(0.62, 0.20, 0.145, 1.0)
        } else {
            hsla(0.60, 0.22, 0.965, 1.0)
        };
        let border = if dark {
            hsla(0.62, 0.16, 0.24, 1.0)
        } else {
            hsla(0.60, 0.16, 0.88, 1.0)
        };
        let text = if dark {
            hsla(0.0, 0.0, 0.92, 1.0)
        } else {
            hsla(0.62, 0.26, 0.18, 1.0)
        };
        let muted = if dark {
            hsla(0.60, 0.10, 0.62, 1.0)
        } else {
            hsla(0.62, 0.12, 0.46, 1.0)
        };

        let (outline, selected_nodes) = {
            let c = self.canvas.read(cx);
            let eng = c.engine();
            (eng.view().build_outline_projection(), c.selection().nodes)
        };
        let total_nodes = self
            .store
            .read(cx)
            .graph()
            .nodes
            .values()
            .filter(|n| !n.is_container)
            .count();
        let graph = self.store.read(cx).graph();
        let outline_rows = outline_rows(graph, outline);
        let visible_outline_count = outline_rows
            .iter()
            .filter(|row| !graph.nodes[&row.node].is_container)
            .count();
        let active_summary = {
            let store = self.store.read(cx);
            let target = self
                .active_node
                .into_iter()
                .chain(selected_nodes.iter().copied())
                .find(|id| outline_rows.iter().any(|row| row.node == *id))
                .or_else(|| outline_rows.first().map(|r| r.node));
            let target = target.as_ref();
            target.and_then(|id| store.graph().nodes.get(id)).map(|n| {
                (
                    n.data.title.clone(),
                    n.data.citation_label(),
                    n.data.tags.first().cloned(),
                    n.data.accent,
                )
            })
        };

        div()
            .size_full()
            .bg(bg)
            .border_l_1()
            .border_color(border)
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(
                div()
                    .px(px(12.0))
                    .py(px(9.0))
                    .bg(header_bg)
                    .border_b_1()
                    .border_color(border)
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(10.5))
                            .font_weight(FontWeight::BOLD)
                            .text_color(text)
                            .child("SYNCHRONIZED OUTLINE"),
                    )
                    .child(div().text_size(px(10.0)).text_color(muted).child(
                        if visible_outline_count == total_nodes {
                            format!("{total_nodes} cards")
                        } else {
                            format!("{visible_outline_count} / {total_nodes} cards")
                        },
                    )),
            )
            .child(
                div()
                    .id("outline-scroll")
                    .track_focus(&self.outline_focus)
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p(px(8.0))
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .children(
                        outline_rows
                            .into_iter()
                            .enumerate()
                            .filter_map(|(ix, row)| {
                                let node_id = row.node;
                                let depth = row.depth;
                                let collapsed = row.collapsed;
                                let has_children = collapsed
                                    || self
                                        .canvas
                                        .read(cx)
                                        .engine()
                                        .view()
                                        .has_branch_children(node_id);
                                let folded_count = row.collapsed_descendant_count;
                                let store = self.store.read(cx);
                                let node = store.graph().nodes.get(&node_id)?;
                                let is_cluster = node.is_container;
                                let card_title = node.data.title.clone();
                                let layout = self.layout.borrow();
                                let theme = &layout.preset.theme;
                                let accent = if theme.skeleton.branch.color_mode
                                    == jellyflow_mindmap::BranchColorMode::ByDepth
                                {
                                    node.data.accent.stripe(dark)
                                } else {
                                    let branch = node_style(
                                        store,
                                        theme,
                                        node_id,
                                        Some(layout.mode.orientation()),
                                    )
                                    .accent;
                                    if is_cluster {
                                        crate::cards::chapter_ink(branch, dark)
                                    } else {
                                        color(branch)
                                    }
                                };
                                let is_selected = selected_nodes.contains(&node_id);
                                let revealed = !is_selected && self.revealed.get() == Some(node_id);
                                let indent = (depth as f32 * 12.0).min(60.0);

                                Some(
                                    div()
                                        .id(("outline-row", ix))
                                        .on_hover(cx.listener(
                                            move |this, hovered: &bool, _, cx| {
                                                if this.search.is_none() {
                                                    this.hover_preview(node_id, *hovered, cx);
                                                }
                                            },
                                        ))
                                        .pl(px(6.0 + indent))
                                        .pr(px(6.0))
                                        .py(px(if is_cluster { 5.0 } else { 4.5 }))
                                        .rounded(px(6.0))
                                        .bg(if is_selected {
                                            Hsla {
                                                a: if dark { 0.24 } else { 0.14 },
                                                ..accent
                                            }
                                        } else {
                                            hsla(0.0, 0.0, 0.0, 0.0)
                                        })
                                        .flex()
                                        .items_center()
                                        .gap(px(5.0))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.activate_card(node_id, None, window, cx);
                                        }))
                                        .child(
                                            div()
                                                .id(("outline-chevron", ix))
                                                .flex_none()
                                                .w(px(24.))
                                                .h(px(24.))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .text_size(px(9.5))
                                                .text_color(muted)
                                                .when(has_children, |d| {
                                                    d.on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            cx.stop_propagation();
                                                            this.cancel_peek(cx);
                                                            this.toggle_fold(
                                                                node_id, true, window, cx,
                                                            );
                                                            cx.notify();
                                                        },
                                                    ))
                                                    .child(if collapsed { "▸" } else { "▾" })
                                                }),
                                        )
                                        .child(
                                            div()
                                                .flex_none()
                                                .w(px(6.5))
                                                .h(px(6.5))
                                                .rounded_full()
                                                .when(revealed, |dot| {
                                                    dot.border_2().border_color(accent)
                                                })
                                                .when(!revealed, |dot| dot.bg(accent)),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .text_size(px(if is_cluster { 10.5 } else { 11.0 }))
                                                .font_weight(
                                                    if depth == 0 || is_cluster || is_selected {
                                                        FontWeight::SEMIBOLD
                                                    } else {
                                                        FontWeight::NORMAL
                                                    },
                                                )
                                                .text_color(if is_cluster { accent } else { text })
                                                .child(card_title),
                                        )
                                        .when(folded_count > 0, |d| {
                                            d.child(
                                                div()
                                                    .flex_none()
                                                    .px(px(5.0))
                                                    .py(px(1.0))
                                                    .rounded(px(99.0))
                                                    .bg(hsla(0.08, 0.86, 0.50, 1.0))
                                                    .text_size(px(8.5))
                                                    .line_height(px(8.5))
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(hsla(0.0, 0.0, 1.0, 1.0))
                                                    .child(format!("+{folded_count}")),
                                            )
                                        }),
                                )
                            }),
                    ),
            )
            // Bottom study focus card
            .when_some(active_summary, |col, (title, citation, tag, accent)| {
                let stripe = accent.stripe(dark);
                col.child(
                    div()
                        .flex_none()
                        .border_t_1()
                        .border_color(border)
                        .bg(header_bg)
                        .p(px(10.0))
                        .child(
                            div()
                                .rounded(px(8.0))
                                .bg(if dark {
                                    hsla(0.62, 0.16, 0.16, 1.0)
                                } else {
                                    hsla(0.0, 0.0, 1.0, 1.0)
                                })
                                .border_1()
                                .border_color(border)
                                .p(px(9.0))
                                .flex()
                                .flex_col()
                                .gap(px(4.0))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(4.0))
                                        .child(
                                            div()
                                                .text_size(px(9.0))
                                                .line_height(px(9.))
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(muted)
                                                .child("ACTIVE TOPIC"),
                                        )
                                        .when_some(tag.or(citation), |r, badge| {
                                            r.child(
                                                div()
                                                    .px(px(5.0))
                                                    .py(px(1.0))
                                                    .rounded(px(4.0))
                                                    .bg(accent.pill_bg(dark))
                                                    .text_size(px(8.5))
                                                    .line_height(px(8.5))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(stripe)
                                                    .child(badge),
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(text)
                                        .child(title),
                                )
                                .child(
                                    div()
                                        .text_size(px(9.5))
                                        .text_color(muted)
                                        .child("Tab child · Enter sibling · F2 edit"),
                                ),
                        ),
                )
            })
    }
}
