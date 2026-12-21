use super::*;
#[derive(Default)]
pub(super) struct ReaderState {
    pub(super) previous_passage_id: Option<usize>,
    pub(super) previous_reveal: Option<NodeId>,
    pub(super) previous_active_node: Option<NodeId>,
    pub(super) activated_node: Option<NodeId>,
    pub(super) selection_epoch: u64,
}

impl ReaderState {
    pub(super) fn restore_visible_selection(
        &self,
        engine: &mut jellyflow::CanvasEngine,
        store: &StudyStore,
        before: jellyflow::Selection,
    ) -> Option<NodeId> {
        let view = engine.view();
        // A manual selection made after navigation takes precedence.
        let mut selection = if outline_target(self.activated_node, &before).is_some() {
            view.selection().clone()
        } else {
            before
        };
        selection
            .nodes
            .retain(|&id| view.is_node_effectively_visible(id));
        // The first frame after a reveal may not have populated the route cache yet.
        selection.edges.retain(|&id| {
            jellyflow::GraphSource::edge(store, id).is_some_and(|edge| {
                !edge.hidden
                    && view
                        .resolve_edge_with_route(store, &edge, edge.route)
                        .is_some()
            })
        });
        selection
            .structural_branches
            .retain(|&id| view.is_node_effectively_visible(id));
        let active = self
            .previous_active_node
            .filter(|id| selection.nodes.contains(id))
            .or_else(|| selection.nodes.first().copied());
        if &selection != view.selection() {
            engine.set_selection(store, selection);
        }
        active
    }
}

pub(super) struct Peek {
    pub(super) node: NodeId,
    previous_reveal: Option<NodeId>,
}

impl StudyCanvasWorkspace {
    pub(super) fn preview(&mut self, node: NodeId, cx: &mut Context<Self>) -> bool {
        if self.peek.as_ref().is_some_and(|peek| peek.node == node)
            && self.canvas.read(cx).is_peek_reveal_active()
        {
            return true;
        }
        if self.edit.active.is_some()
            || self.canvas.read(cx).has_active_gesture()
            || cx.has_active_drag()
        {
            return false;
        }
        let mode = self.layout.borrow().mode;
        let shown = self.canvas.update(cx, |canvas, cx| {
            if mode == ActiveLayout::ShoalDag {
                canvas
                    .begin_peek_reveal(
                        jellyflow::RevealTarget::Node(node),
                        peek_options(),
                        None,
                        cx,
                    )
                    .is_some()
            } else {
                begin_peek_with_layout(
                    canvas,
                    &mode.policy(),
                    node,
                    CompactionOptions::new(false),
                    cx,
                )
            }
        });
        if !shown {
            self.cancel_peek(cx);
            return false;
        }
        let previous_reveal = self.revealed.replace(Some(node));
        self.peek
            .get_or_insert(Peek {
                node,
                previous_reveal,
            })
            .node = node;
        cx.notify();
        true
    }

    pub(super) fn cancel_peek(&mut self, cx: &mut Context<Self>) {
        if self.canvas.read(cx).is_peek_reveal_active() {
            let mode = self.layout.borrow().mode;
            let active = self.canvas.update(cx, |canvas, cx| {
                if mode == ActiveLayout::ShoalDag {
                    canvas.end_peek_reveal(None, cx);
                } else {
                    end_peek_with_layout(canvas, &mode.policy(), CompactionOptions::new(false), cx);
                }
                canvas.is_peek_reveal_active()
            });
            if active {
                return;
            }
        }
        if let Some(peek) = self.peek.take() {
            self.revealed.set(peek.previous_reveal);
            cx.notify();
        }
    }

    pub(super) fn hover_preview(&mut self, node: NodeId, hovered: bool, cx: &mut Context<Self>) {
        if hovered {
            self.preview(node, cx);
        } else if self.peek.as_ref().is_some_and(|p| p.node == node) {
            self.cancel_peek(cx);
        }
    }

    pub(super) fn tag_matches(&self, tag: &str, cx: &App) -> Vec<NodeId> {
        self.store
            .read(cx)
            .graph()
            .nodes
            .iter()
            .filter(|(_, n)| n.data.tags.iter().any(|t| t == tag))
            .map(|(&id, _)| id)
            .collect()
    }

    pub(super) fn toggle_tag_filter(
        &mut self,
        tag: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.search.is_some() {
            self.toggle_search(window, cx);
        }
        let next = {
            let mut slot = self.active_tag.borrow_mut();
            if slot.as_deref() == Some(tag.as_str()) {
                *slot = None;
                None
            } else {
                *slot = Some(tag.clone());
                Some(tag)
            }
        };
        if let Some(active) = next {
            let matches = self.tag_matches(&active, cx);
            self.canvas.update(cx, |c, cx| {
                let _ = c.select_nodes(matches.iter().copied(), cx);
                c.set_emphasis_mode(EmphasisMode::custom_nodes(matches.iter().copied()), cx);
            });
            self.active_node = matches.first().copied();
            self.status_banner = format!(
                "Filtered by #{active} ({} matching card{} — unrelated cards, links & minimap dimmed). Click again to clear.",
                matches.len(),
                if matches.len() == 1 { "" } else { "s" }
            );
        } else {
            self.canvas.update(cx, |c, cx| {
                c.set_emphasis_mode(EmphasisMode::None, cx);
                cx.notify();
            });
            self.status_banner = "Cleared tag filter.".into();
        }
        cx.notify();
    }

    pub(super) fn clear_reveals(&mut self) {
        self.returns.clear();
        self.reveal_selection = None;
        self.revealed.set(None);
    }

    pub(super) fn show_passage(&mut self, ix: Option<usize>) {
        self.passage = ix;
        if let Some(ix) = ix {
            self.reader_scroll.scroll_to_item(ix);
        }
    }

    pub(super) fn activate_card(
        &mut self,
        node: NodeId,
        passage: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if passage.is_none() {
            window.focus(&self.outline_focus, cx);
        } else {
            use gpui_kit::Focusable as _;
            window.focus(&self.canvas.read(cx).focus_handle(cx), cx);
        }
        if self.reveal(node, passage, true, cx) {
            self.active_node = Some(node);
            if self
                .canvas
                .update(cx, |canvas, cx| canvas.select_node(Some(node), cx))
            {
                self.reveal_selection = Some(self.canvas.read(cx).selection());
            }
        }
    }

    pub(super) fn activate_edge(
        &mut self,
        edge: EdgeId,
        passage: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((source, banner)) = self.store.read(cx).graph().edges.get(&edge).map(|rel| {
            let title = rel
                .label
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("Reference link");
            (rel.source, format!("{title}  ·  Esc to return"))
        }) else {
            return;
        };
        use gpui_kit::Focusable as _;
        window.focus(&self.canvas.read(cx).focus_handle(cx), cx);
        if self.reveal(source, passage, false, cx) {
            self.active_node = None;
            if self
                .canvas
                .update(cx, |canvas, cx| canvas.select_edge(Some(edge), cx))
            {
                self.reveal_selection = Some(self.canvas.read(cx).selection());
            }
            self.status_banner = banner;
            cx.notify();
        }
    }

    pub(super) fn reveal(
        &mut self,
        node: NodeId,
        passage: Option<usize>,
        activate: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(title) = self
            .store
            .read(cx)
            .graph()
            .nodes
            .get(&node)
            .map(|n| n.data.title.clone())
        else {
            return false;
        };
        let committed = if self.peek.as_ref().is_some_and(|p| p.node == node)
            && let Some(peek) = self.peek.take()
        {
            self.revealed.set(peek.previous_reveal);
            self.canvas
                .update(cx, |canvas, cx| canvas.commit_peek_reveal(cx))
        } else {
            self.cancel_peek(cx);
            if self.peek.is_some() {
                return false;
            }
            None
        };
        let restore = committed.or_else(|| {
            self.canvas.update(cx, |canvas, cx| {
                canvas.sync_now(cx);
                let mode = self.layout.borrow().mode;
                let store = self.store.read(cx);
                let mut engine = canvas.engine_mut();
                let (plan, _) = if mode == ActiveLayout::ShoalDag {
                    engine.reveal_node(store, node, peek_options(), None)
                } else {
                    reveal_node_compacted_with_options(
                        store,
                        &mut engine,
                        &mode.policy(),
                        &mut LayoutScratch::default(),
                        node,
                        peek_options(),
                        CompactionOptions::new(false),
                        None,
                    )
                    .ok()?
                }?;
                cx.notify();
                Some(plan.restore)
            })
        });
        if let Some(restore) = restore {
            self.returns.push(
                restore,
                ReaderState {
                    previous_passage_id: self.passage,
                    previous_reveal: self.revealed.replace(Some(node)),
                    previous_active_node: self.active_node,
                    activated_node: activate.then_some(node),
                    selection_epoch: self.selection_epoch,
                },
            );
            self.show_passage(
                passage.or_else(|| self.occurrences.passages.get(&node)?.first().copied()),
            );
            self.chooser = None;
            self.status_banner = format!("{title}  ·  Esc to return");
            cx.notify();
            return true;
        }
        false
    }

    pub(super) fn return_from_reveal(&mut self, cx: &mut Context<Self>) -> bool {
        if self.returns.is_empty() {
            return false;
        }
        let restored = self.canvas.update(cx, |canvas, cx| {
            canvas.sync_now(cx);
            let store = self.store.read(cx);
            let mut engine = canvas.engine_mut();
            let before = engine.view().selection().clone();
            let mode = self.layout.borrow().mode;
            let (_, mut state) = pop_reveal_return_compacted(
                &mut self.returns,
                store,
                &mut engine,
                &mode.policy(),
                &mut LayoutScratch::default(),
                CompactionOptions::new(false),
                None,
            )
            .ok()??;
            if state.selection_epoch != self.selection_epoch {
                state.activated_node = None;
            }
            if mode == ActiveLayout::ShoalDag {
                engine.clear_view_layout_overrides(None, false);
            }
            self.active_node = state.restore_visible_selection(&mut engine, store, before);
            cx.notify();
            Some(state)
        });
        let Some(state) = restored else { return false };
        self.revealed.set(state.previous_reveal);
        self.show_passage(state.previous_passage_id);
        self.status_banner = "Returned to previous view.".into();
        cx.notify();
        true
    }

    pub(super) fn view_excerpt(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        use crate::model::ExcerptView;
        match self.occurrences.excerpt_view(ix) {
            ExcerptView::Card(node) => self.activate_card(node, Some(ix), window, cx),
            ExcerptView::Link(edge) => self.activate_edge(edge, Some(ix), window, cx),
            ExcerptView::Placements(_) => {
                self.chooser = (self.chooser != Some(ix)).then_some(ix);
                cx.notify();
            }
            ExcerptView::Unlinked => {
                self.show_passage(Some(ix));
                cx.notify();
            }
        }
    }
}
