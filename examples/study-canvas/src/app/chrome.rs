use gpui_kit::base::input::Input;
use gpui_kit::{Div, Focusable as _, Hsla, Stateful, WeakEntity};
use jellyflow::{
    EdgeAnchor, FloatingStrategy, GraphTransaction, HitTarget, StoreError, ViewEdgeId, ViewPoint,
    ViewSize,
};
use jellyflow_mindmap::{MindmapError, MindmapPolicy, ReflowAnchorPolicy};

use super::*;

pub(super) fn zoom_button(plus: bool, dark: bool) -> Stateful<Div> {
    let ink = if dark {
        hsla(0.60, 0.10, 0.80, 1.)
    } else {
        hsla(0.62, 0.16, 0.34, 1.)
    };
    toolbar_btn(
        if plus { "zoom-in" } else { "zoom-out" },
        crate::workspaces::zoom_symbol(plus, ink),
        false,
        dark,
    )
}

const BOOKMARK_NAME: &str = "Study view";
const MENU_WIDTH: f32 = 200.0;
const MENU_ROW: f32 = 28.0;
const TOPIC_WIDTH: f32 = 192.0;

#[derive(Default)]
pub(super) struct CardSearch {
    hits: Vec<NodeId>,
    next: usize,
}

#[derive(Clone, Copy)]
pub(super) enum StudyAction {
    CopyText,
    AddChild,
    AddSummary,
    ChangeConnector,
    Rename,
    Fold,
    Focus,
    Mute(bool),
    Lock(bool),
    Delete,
    InsertLink(ViewEdgeId, ViewPoint),
    DeleteLink(ViewEdgeId),
    AddTopic(CanvasPoint),
    Fit,
    Reset,
    SaveBookmark,
}

impl StudyCanvasWorkspace {
    pub(super) fn toggle_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_title_edit(EditExitMode::Suspend, window, cx);
        self.context_menu = None;
        if self.search.take().is_some() {
            self.canvas.update(cx, |canvas, cx| {
                canvas.set_emphasis_mode(EmphasisMode::None, cx);
                window.focus(&canvas.focus_handle(cx), cx);
            });
        } else {
            self.active_tag.borrow_mut().take();
            self.search = Some(CardSearch::default());
            self.search_input.update(cx, |input, cx| {
                input.set_value("", window, cx);
                input.focus(window, cx);
            });
            self.refresh_search(cx);
        }
        cx.notify();
    }

    pub(super) fn refresh_search(&mut self, cx: &mut Context<Self>) {
        let Some(search) = self.search.as_mut() else {
            return;
        };
        let query = self.search_input.read(cx).value();
        let hits = search_cards(self.store.read(cx).graph(), &query);
        if search.hits != hits {
            search.next = 0;
            search.hits = hits;
        }
        let mode = if query.trim().is_empty() {
            EmphasisMode::None
        } else {
            EmphasisMode::custom_nodes(search.hits.iter().copied())
        };
        self.canvas
            .update(cx, |canvas, cx| canvas.set_emphasis_mode(mode, cx));
        cx.notify();
    }

    pub(super) fn jump_to_search_hit(&mut self, cx: &mut Context<Self>) {
        let Some(search) = self.search.as_mut() else {
            return;
        };
        let Some(&node) = search.hits.get(search.next) else {
            return;
        };
        search.next = (search.next + 1) % search.hits.len();
        self.reveal(node, None, false, cx);
    }

    pub(super) fn begin_title_edit(
        &mut self,
        node: NodeId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let document = self.store.read(cx).document_key();
        self.edit.sync_document(document);
        if self.edit.active == Some(node) {
            return;
        }
        self.finish_title_edit(EditExitMode::Suspend, window, cx);
        let Some(card) = self.store.read(cx).graph().nodes.get(&node) else {
            return;
        };
        let title = card.data.title.clone();
        let note = card.data.note.clone();
        let started = self.canvas.update(cx, |canvas, cx| {
            let _ = canvas.select_node(Some(node), cx);
            if canvas.render_options().resolve_lod(canvas.viewport().zoom) != NodeLod::Full
                || !canvas.visible_node_ids().contains(&node)
            {
                canvas.focus_node(node, true, None, window, cx);
            }
            canvas.set_editing_node(Some(node), cx);
            canvas.editing_node() == Some(node)
        });
        if started {
            let (CardBaseline { title, note }, conflict) =
                self.edit.begin(document, node, &title, &note);
            self.status_banner = if conflict {
                "Conflict · Draft restored · Save to overwrite or discard draft"
            } else if self.edit.drafts[&node].is_dirty() {
                "Draft restored"
            } else {
                "Editing · Enter to save"
            }
            .into();
            self.note_input
                .update(cx, |input, cx| input.set_value(note, window, cx));
            self.title_input.update(cx, |input, cx| {
                input.set_value(title, window, cx);
                input.select_all(window, cx);
                input.focus(window, cx);
            });
            cx.notify();
        }
    }

    fn update_card_inputs(
        &self,
        values: CardBaseline,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for (input, value) in [
            (&self.title_input, values.title),
            (&self.note_input, values.note),
        ] {
            if input.read(cx).value().as_ref() != value {
                input.update(cx, |input, cx| input.set_value(value, window, cx));
            }
        }
    }

    pub(super) fn finish_title_edit(
        &mut self,
        mode: EditExitMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit.sync_document(self.store.read(cx).document_key());
        let Some(node) = self.edit.active else { return };
        let mut values = CardBaseline::new(
            self.title_input.read(cx).value().to_string(),
            self.note_input.read(cx).value().to_string(),
        );
        if mode == EditExitMode::Commit {
            if self.editor_composing(cx) {
                return;
            }
            let Some(card) = self.store.read(cx).graph().nodes.get(&node) else {
                self.edit.remember(&values);
                self.status_banner =
                    "Card unavailable · Draft kept · Undo the removal to retry".into();
                cx.notify();
                return;
            };
            if !self.edit.prepare_commit(&card.data, &mut values) {
                self.update_card_inputs(values, window, cx);
                self.status_banner = "Conflict · Card updated elsewhere · Press Enter again to overwrite or discard draft".into();
                cx.notify();
                return;
            }
            let (title, note) = self.edit.changes(&values);
            let result = self.store.update(cx, |store, cx| {
                let layout = self.layout.borrow();
                let style = node_style(store, &layout.preset.theme, node);
                let result = edit_card(store, node, title, note, &layout, |n| {
                    self.card_measurer.measure(n, style)
                });
                if matches!(result, Ok(Some(_))) {
                    cx.notify();
                }
                result
            });
            match result {
                Ok(Some(delta)) => {
                    self.canvas.update(cx, |canvas, cx| {
                        canvas.sync_now(cx);
                        canvas.compensate_world_shift(delta, cx)
                    });
                    self.status_banner = "Saved card.".into();
                }
                Ok(None) => self.status_banner = "Kept the original card.".into(),
                Err(error) => {
                    self.update_card_inputs(values, window, cx);
                    self.status_banner = format!("Could not save card. {error} · Draft kept");
                    cx.notify();
                    return;
                }
            }
        } else if mode == EditExitMode::Discard {
            self.status_banner = "Draft discarded.".into();
        } else if self.edit.changes(&values) != (None, None) {
            self.status_banner = "Draft suspended · Reopen the card to continue".into();
        } else {
            self.status_banner = "Kept the original card.".into();
        }
        self.edit.finish(mode, &values);
        self.canvas.update(cx, |canvas, cx| {
            if mode == EditExitMode::Suspend && !self.editor_focused(window, cx) {
                canvas.set_editing_node(None, cx)
            } else {
                canvas.end_edit(window, cx)
            }
        });
        cx.notify();
    }

    pub(super) fn selected_action(
        &mut self,
        action: StudyAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let nodes: Vec<_> = self.canvas.read(cx).selection().nodes.into_iter().collect();
        self.run_study_action(action, &nodes, window, cx);
    }

    fn run_study_action(
        &mut self,
        action: StudyAction,
        nodes: &[NodeId],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let menu = self.context_menu.take();
        let node = nodes.first().copied();
        let transition = Some(ViewportTransition::FAST);
        match action {
            StudyAction::CopyText => {
                if let Some(card) = node.and_then(|id| self.store.read(cx).graph().nodes.get(&id)) {
                    let text = menu
                        .map(|(_, s)| s)
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| {
                            [&card.data.title, &card.data.excerpt, &card.data.note]
                                .into_iter()
                                .map(|s| s.trim())
                                .filter(|s| !s.is_empty())
                                .collect::<Vec<_>>()
                                .join("\n\n")
                        });
                    self.status_banner = format!("Copied text from {}", card.data.title);
                    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(text));
                    cx.notify();
                }
            }
            StudyAction::AddChild => {
                if let Some(parent) = node {
                    self.add_branch(parent, None, window, cx);
                }
            }
            StudyAction::AddSummary => {
                let mut card = new_topic(CanvasPoint::default());
                card.data.title = "Summary".into();
                let id = card.id;
                let spec = self.pending_card(&card);
                match MindmapCommand::add_summary_from_selection_with_spec(
                    self.store.read(cx),
                    nodes.iter().copied(),
                    spec,
                ) {
                    Some(command) => {
                        if self.run_command(command, Some(card), cx) {
                            self.status_banner =
                                "Added a summary. Double-click the title to edit.".into();
                            self.canvas.update(cx, |canvas, cx| {
                                canvas.select_node(Some(id), cx);
                                if !canvas.visible_node_ids().contains(&id) {
                                    canvas.focus_node(id, true, transition, window, cx);
                                }
                            });
                        }
                    }
                    None => {
                        self.status_banner =
                            "Select adjacent siblings under the same parent.".into()
                    }
                }
            }
            StudyAction::ChangeConnector => {
                let preset = self.layout.borrow().preset.clone();
                match self.store.read(cx).connector_command(nodes, &preset.theme) {
                    Ok(command) => {
                        if self.run_command(command, None, cx) {
                            let route = self.store.read(cx).graph().nodes[&nodes[0]]
                                .branch_connector
                                .and_then(|style| style.route);
                            self.status_banner = match route {
                                Some(EdgeRoute::ForkSpine { .. }) => {
                                    "Subtree uses fork connectors."
                                }
                                Some(_) => "Subtree uses curved connectors with underlines.",
                                None => "Subtree inherits its connector style.",
                            }
                            .into();
                        }
                    }
                    Err(error) => self.status_banner = error.to_string(),
                }
            }
            StudyAction::Rename => {
                if let Some(node) = node {
                    self.begin_title_edit(node, window, cx);
                }
            }
            StudyAction::Fold => {
                let branches: Vec<_> = nodes
                    .iter()
                    .copied()
                    .filter(|node| {
                        !self
                            .canvas
                            .read(cx)
                            .engine()
                            .view()
                            .branch_children(Some(*node))
                            .is_empty()
                    })
                    .collect();
                self.canvas.update(cx, |canvas, cx| {
                    for branch in branches {
                        canvas.toggle_collapse(branch, window, cx);
                    }
                });
            }
            StudyAction::Focus => self.canvas.update(cx, |canvas, cx| {
                canvas.set_focus_root(node, true, window, cx);
            }),
            StudyAction::Mute(mute) => self.set_flags(nodes, mute, true, cx),
            StudyAction::Lock(lock) => self.set_flags(nodes, lock, false, cx),
            StudyAction::Delete => self.canvas.update(cx, |canvas, cx| {
                canvas.select_nodes(nodes.iter().copied(), cx);
                canvas.delete_selection(window, cx);
            }),
            StudyAction::InsertLink(edge, view_pos) => {
                if let Some(pos) = view_pos.to_canvas_point(self.canvas.read(cx).viewport()) {
                    self.splice_topic(edge, pos, window, cx);
                }
            }
            StudyAction::DeleteLink(ViewEdgeId::Authored(edge)) => self.delete_link(edge, cx),
            StudyAction::DeleteLink(ViewEdgeId::Structural(child)) => {
                self.run_command(
                    MindmapCommand::DetachToRoot { nodes: vec![child] },
                    None,
                    cx,
                );
            }
            StudyAction::AddTopic(pos) => self.insert_topic(window, cx, |tx| {
                Ok((tx.add_node_with_ports(new_topic(pos), [])?, None))
            }),
            StudyAction::Fit => self.fit_layout(42.0, transition, window, cx),
            StudyAction::Reset => self.canvas.update(cx, |canvas, cx| {
                canvas.reset_zoom(transition, window, cx);
            }),
            StudyAction::SaveBookmark => self.save_camera_bookmark(cx),
        }
        cx.notify();
    }

    fn set_flags(&mut self, nodes: &[NodeId], value: bool, mute: bool, cx: &mut Context<Self>) {
        let result = self.store.update(cx, |store, cx| {
            let store = store.document_mut();
            let result = if mute {
                store.set_nodes_muted(nodes.iter().copied(), value)
            } else {
                store.set_nodes_locked(nodes.iter().copied(), value)
            };
            if matches!(result, Ok(true)) {
                cx.notify();
            }
            result
        });
        self.status_banner = match result {
            Ok(_) => {
                let verb = match (mute, value) {
                    (true, true) => "Muted",
                    (true, false) => "Unmuted",
                    (false, true) => "Locked",
                    (false, false) => "Unlocked",
                };
                format!("{verb} {} selected card(s).", nodes.len())
            }
            Err(err) => format!("Could not update cards: {err}"),
        };
    }

    fn save_camera_bookmark(&mut self, cx: &mut Context<Self>) {
        self.canvas
            .update(cx, |canvas, cx| canvas.save_bookmark(BOOKMARK_NAME, cx));
        self.status_banner = "Saved camera bookmark. Click Bookmark to return here.".into();
        cx.notify();
    }

    fn splice_topic(
        &mut self,
        edge: ViewEdgeId,
        pos: CanvasPoint,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.insert_topic(window, cx, |tx| insert_topic_on_link(tx, edge, pos));
    }

    fn insert_topic(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        insert: impl FnOnce(
            &mut GraphTransaction<'_, StudyCard, (), ()>,
        ) -> Result<(NodeId, Option<NodeId>), StoreError>,
    ) {
        let before = self
            .canvas
            .read(cx)
            .engine()
            .capture_layout_snapshot(self.store.read(cx));
        let result = self.store.update(cx, |store, cx| {
            let result = store
                .document_mut()
                .try_transaction::<_, MindmapError>(|tx| {
                    let (node, anchor) = insert(tx)?;
                    if anchor.is_some() {
                        let layout = self.layout.borrow();
                        let mut geometry = layout.geometry();
                        let style = layout
                            .preset
                            .theme
                            .resolve_node_style_for_node(
                                &tx.as_source(),
                                &mut Default::default(),
                                node,
                            )
                            .0;
                        geometry.node_sizes.insert(
                            node,
                            self.card_measurer.measure(&tx.graph().nodes[&node], style),
                        );
                        reflow_card(tx, node, &layout.mode.policy(), &geometry)?;
                    }
                    Ok((node, anchor))
                });
            if result.is_ok() {
                cx.notify();
            }
            result
        });
        match result {
            Ok((node, anchor)) => {
                if anchor.is_some() {
                    self.animate_canvas_from_snapshot(&before, cx);
                }
                self.canvas.update(cx, |canvas, cx| {
                    canvas.sync_now(cx);
                    let endpoint = canvas.engine().view().visible_endpoint_or_proxy(node);
                    if endpoint.is_none() {
                        canvas.set_focus_root(None, false, window, cx);
                    }
                    if endpoint == Some(node) {
                        canvas.select_node(Some(node), cx);
                    } else {
                        canvas.focus_node(node, true, Some(ViewportTransition::FAST), window, cx);
                    }
                });
                self.status_banner =
                    "Added topic card · F2 to rename · Undo removes it in one step.".into();
            }
            Err(err) => self.status_banner = format!("Could not add topic card: {err}"),
        }
        cx.notify();
    }

    fn delete_link(&mut self, edge_id: EdgeId, cx: &mut Context<Self>) {
        let result = self.store.update(cx, |store, cx| {
            let result = store
                .document_mut()
                .transaction(|tx| tx.disconnect(edge_id).map(|_| ()));
            if result.is_ok() {
                cx.notify();
            }
            result
        });
        self.status_banner = match result {
            Ok(()) => "Deleted link.".into(),
            Err(err) => format!("Could not delete link: {err}"),
        };
    }

    pub(super) fn render_theme_tools(&self, dark: bool, cx: &mut Context<Self>) -> Div {
        let active = self.layout.borrow().preset.label;
        div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(
                segmented_track(dark).children(StudyPreset::all().iter().map(|preset| {
                    segmented_btn(
                        preset.label,
                        preset
                            .label
                            .split_whitespace()
                            .next()
                            .unwrap_or(preset.label),
                        preset.label == active,
                        dark,
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.switch_preset(preset, window, cx)
                    }))
                })),
            )
            .child(
                toolbar_btn("add-summary", "+ Summary", false, dark).on_click(cx.listener(
                    |this, _, window, cx| this.selected_action(StudyAction::AddSummary, window, cx),
                )),
            )
            .child(
                toolbar_btn("subtree-connector", "Branch Style", false, dark).on_click(
                    cx.listener(|this, _, window, cx| {
                        this.selected_action(StudyAction::ChangeConnector, window, cx)
                    }),
                ),
            )
    }

    pub(super) fn render_camera_tools(&self, dark: bool, cx: &mut Context<Self>) -> Div {
        let canvas = self.canvas.read(cx);
        let bookmarked = canvas.bookmark(BOOKMARK_NAME).is_some();
        let history_button = |id, label, enabled, forward| {
            toolbar_btn(id, label, false, dark).flex_none().when_else(
                enabled,
                |button| {
                    button.on_click(cx.listener(move |this, _, window, cx| {
                        this.canvas.update(cx, |canvas, cx| {
                            let transition = Some(ViewportTransition::FAST);
                            if forward {
                                canvas.navigate_forward(transition, window, cx);
                            } else {
                                canvas.navigate_back(transition, window, cx);
                            }
                        });
                        cx.notify();
                    }))
                },
                |button| button.opacity(0.4).cursor_default(),
            )
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.0))
            .child(history_button(
                "camera-back",
                "←",
                canvas.can_navigate_back(),
                false,
            ))
            .child(history_button(
                "camera-forward",
                "→",
                canvas.can_navigate_forward(),
                true,
            ))
            .child(
                toolbar_btn("camera-bookmark", "Bookmark", bookmarked, dark).on_click(cx.listener(
                    |this, _, window, cx| {
                        let restored = this.canvas.update(cx, |canvas, cx| {
                            canvas.goto_bookmark(
                                BOOKMARK_NAME,
                                Some(ViewportTransition::FAST),
                                window,
                                cx,
                            )
                        });
                        if restored {
                            this.status_banner = "Returned to camera bookmark.".into();
                            cx.notify();
                        } else {
                            this.save_camera_bookmark(cx);
                        }
                    },
                )),
            )
            .child(
                toolbar_btn("search-cards", "Search", self.search.is_some(), dark)
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_search(window, cx))),
            )
    }

    pub(super) fn render_search(&self, search: &CardSearch, cx: &mut Context<Self>) -> Div {
        let dark = self.dark();
        let query = self.search_input.read(cx).value();
        let palette = ChromePalette::new(dark);
        div()
            .absolute()
            .top(px(10.0))
            .right(px(10.0))
            .w(px(310.0))
            .max_w_full()
            .occlude()
            .flex()
            .items_center()
            .gap(px(8.0))
            .px(px(6.0))
            .py(px(5.0))
            .rounded(px(9.0))
            .border_1()
            .border_color(palette.border)
            .bg(palette.surface)
            .text_color(palette.text)
            .text_size(px(11.0))
            .shadow_md()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h(px(26.0))
                    .px(px(7.0))
                    .rounded(px(5.0))
                    .bg(palette.hover)
                    .line_height(px(16.0))
                    .child(Input::new(&self.search_input)),
            )
            .child(
                div()
                    .flex_none()
                    .whitespace_nowrap()
                    .child(if query.trim().is_empty() {
                        "Enter ↵".into()
                    } else {
                        format!(
                            "{} {}",
                            search.hits.len(),
                            if search.hits.len() == 1 {
                                "match"
                            } else {
                                "matches"
                            }
                        )
                    }),
            )
            .child(
                chrome_button("close-search", "×", palette)
                    .flex_none()
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_search(window, cx))),
            )
    }

    pub(super) fn render_context_menu(
        &self,
        req: ContextMenuRequest,
        cx: &mut Context<Self>,
    ) -> Div {
        let store = self.store.read(cx);
        let canvas = self.canvas.read(cx);
        let palette = ChromePalette::new(self.dark());
        let mut target_nodes = Vec::new();
        let (title, items) = match req.target {
            HitTarget::Node(node) => {
                let Some(card) = store.graph().nodes.get(&node) else {
                    return div();
                };
                target_nodes.push(node);
                let engine = canvas.engine();
                let has_children = !engine.view().branch_children(Some(node)).is_empty();
                (
                    card.data.title.clone(),
                    vec![
                        ("Copy Text", StudyAction::CopyText, true),
                        ("Add Child", StudyAction::AddChild, !card.is_container),
                        ("Rename   F2", StudyAction::Rename, true),
                        (
                            if engine.view().is_collapsed(node) {
                                "Unfold"
                            } else {
                                "Fold"
                            },
                            StudyAction::Fold,
                            has_children,
                        ),
                        ("Focus Subtree", StudyAction::Focus, !card.is_container),
                        (
                            if card.muted { "Unmute" } else { "Mute" },
                            StudyAction::Mute(!card.muted),
                            true,
                        ),
                        (
                            if card.draggable == Some(false) {
                                "Unlock"
                            } else {
                                "Lock"
                            },
                            StudyAction::Lock(card.draggable != Some(false)),
                            true,
                        ),
                        ("Delete", StudyAction::Delete, card.deletable != Some(false)),
                    ],
                )
            }
            HitTarget::StructuralBranch(child) => (
                "Branch".into(),
                vec![
                    (
                        "Insert Card on Branch",
                        StudyAction::InsertLink(ViewEdgeId::Structural(child), req.view_pos),
                        true,
                    ),
                    (
                        "Detach Branch",
                        StudyAction::DeleteLink(ViewEdgeId::Structural(child)),
                        true,
                    ),
                ],
            ),
            HitTarget::Edge(edge) => (
                "Link".into(),
                vec![
                    (
                        "Insert Card on Link",
                        StudyAction::InsertLink(ViewEdgeId::Authored(edge), req.view_pos),
                        true,
                    ),
                    (
                        "Delete Link",
                        StudyAction::DeleteLink(ViewEdgeId::Authored(edge)),
                        true,
                    ),
                ],
            ),
            _ => (
                "Canvas".into(),
                vec![
                    (
                        "Add Topic Card",
                        StudyAction::AddTopic(req.canvas_pos),
                        true,
                    ),
                    ("Fit View", StudyAction::Fit, true),
                    ("Reset Zoom", StudyAction::Reset, true),
                    ("Save Bookmark", StudyAction::SaveBookmark, true),
                ],
            ),
        };
        let pos = canvas.clamp_overlay_pos(
            req.view_pos,
            ViewSize::new(MENU_WIDTH, MENU_ROW * (items.len() + 1) as f32 + 12.0),
            8.0,
        );
        div()
            .absolute()
            .left(px(pos.x))
            .top(px(pos.y))
            .w(px(MENU_WIDTH))
            .p(px(5.0))
            .occlude()
            .rounded(px(9.0))
            .border_1()
            .border_color(palette.border)
            .bg(palette.surface)
            .shadow_md()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.context_menu = None;
                cx.notify();
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(MENU_ROW))
                    .px(px(7.0))
                    .text_ellipsis()
                    .text_size(px(11.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(palette.text)
                    .child(title),
            )
            .children(items.into_iter().map(|(label, action, enabled)| {
                let nodes = target_nodes.clone();
                chrome_button(label, label, palette)
                    .w_full()
                    .h(px(MENU_ROW))
                    .justify_start()
                    .when_else(
                        enabled,
                        |button| {
                            button.on_click(cx.listener(move |this, _, window, cx| {
                                if req.is_valid_for(this.store.read(cx)) {
                                    this.run_study_action(action, &nodes, window, cx)
                                } else {
                                    this.context_menu = None;
                                    cx.notify();
                                }
                            }))
                        },
                        |button| button.opacity(0.4).cursor_default(),
                    )
            }))
    }
}

pub(super) fn search_cards(graph: &Graph<StudyCard, (), ()>, query: &str) -> Vec<NodeId> {
    let query = query.to_lowercase();
    let terms: Vec<_> = query
        .split_whitespace()
        .map(|term| term.trim_start_matches('#'))
        .filter(|term| !term.is_empty())
        .collect();
    if terms.is_empty() {
        return Vec::new();
    }
    graph
        .nodes
        .values()
        .filter(|node| {
            if node.hidden {
                return false;
            }
            let card = &node.data;
            let fields: Vec<_> = [&card.title, &card.excerpt, &card.note]
                .into_iter()
                .chain(&card.tags)
                .map(|text| text.to_lowercase())
                .collect();
            terms
                .iter()
                .all(|term| fields.iter().any(|text| text.contains(term)))
        })
        .map(|node| node.id)
        .collect()
}

pub(super) fn edit_card(
    store: &mut StudyStore,
    node: NodeId,
    draft: Option<&str>,
    note: Option<&str>,
    layout: &StudyLayout,
    measure: impl FnOnce(&Node<StudyCard>) -> jellyflow::CanvasSize,
) -> Result<Option<CanvasPoint>, MindmapError> {
    let title = draft.map(str::trim).filter(|s| !s.is_empty());
    let current = store
        .graph()
        .nodes
        .get(&node)
        .ok_or(StoreError::MissingNode(node))?;
    if title.is_none_or(|t| current.data.title == t) && note.is_none_or(|n| current.data.note == n)
    {
        return Ok(None);
    }
    let delta = store
        .document_mut()
        .try_transaction::<_, MindmapError>(|tx| {
            tx.update_node_data(node, |card| {
                if let Some(title) = title {
                    title.clone_into(&mut card.title);
                }
                if let Some(note) = note {
                    note.clone_into(&mut card.note);
                }
            })?;
            let card = &tx.graph().nodes[&node];
            if !card.is_container {
                let mut geometry = layout.geometry();
                geometry.node_sizes.insert(node, measure(card));
                let mut policy = layout
                    .mode
                    .policy()
                    .with_reflow_anchor(ReflowAnchorPolicy::LocalSlackFirst);
                // The local solver requires a frame-free tree. Keep tight fitting for
                // edits that can move a frame or one of its members.
                if !tree_needs_container_fit(&tx.as_source(), node) {
                    policy.container_fit = None;
                }
                return reflow_card(tx, node, &policy, &geometry);
            }
            Ok(CanvasPoint::default())
        })?;
    Ok(Some(delta))
}

fn tree_needs_container_fit(source: &impl GraphSource, mut root: NodeId) -> bool {
    while let Some(parent) = source.node(root).and_then(|n| n.hierarchy_parent()) {
        root = parent;
    }
    let mut pending = vec![root];
    while let Some(id) = pending.pop() {
        if source
            .node(id)
            .is_some_and(|n| n.is_container || n.container.is_some())
        {
            return true;
        }
        source.for_each_branch_child(Some(id), &mut |child| pending.push(child));
        source.for_each_branch_summary_child(id, &mut |child| pending.push(child));
    }
    false
}

fn reflow_card(
    tx: &mut GraphTransaction<'_, StudyCard, (), ()>,
    node: NodeId,
    policy: &MindmapPolicy,
    geometry: &LayoutGeometry,
) -> Result<CanvasPoint, MindmapError> {
    let plan = plan_mindmap_command(
        &tx.as_source(),
        policy,
        geometry,
        &mut LayoutScratch::default(),
        &MindmapCommand::ReflowOnSizeChange {
            changed_nodes: vec![node],
            anchor: Some(node),
        },
    )?;
    tx.apply_changes(&plan.changes)?;
    Ok(plan.anchor_world_delta)
}

pub(super) fn new_topic(pos: CanvasPoint) -> Node<StudyCard> {
    Node::new(
        "study.card",
        pos,
        StudyCard::topic("New topic", "", AccentColor::Indigo),
    )
    .with_sizing(jellyflow::NodeSizing::fixed_width(TOPIC_WIDTH))
}

pub(super) fn insert_topic_on_link(
    tx: &mut GraphTransaction<'_, StudyCard, (), ()>,
    link: ViewEdgeId,
    pos: CanvasPoint,
) -> Result<(NodeId, Option<NodeId>), StoreError> {
    let mut node = new_topic(CanvasPoint::new(pos.x - TOPIC_WIDTH * 0.5, pos.y - 24.0));
    match link {
        ViewEdgeId::Structural(target) => {
            let child = tx
                .graph()
                .nodes
                .get(&target)
                .ok_or(StoreError::MissingNode(target))?;
            let parent = child.branch_parent.ok_or(StoreError::MissingNode(target))?;
            node.branch_parent = Some(parent);
            node.sibling_order = child.sibling_order;
            node.branch_side = child.branch_side;
            node.branch_side_locked = child.branch_side_locked;
            node.container = child.container;
            let middle = tx.add_node_with_ports(node, [])?;
            tx.reparent_branch(target, Some(middle), 10, None)?;
            Ok((middle, Some(parent)))
        }
        ViewEdgeId::Authored(edge) => {
            let floating = EdgeAnchor::Floating(FloatingStrategy::HorizontalAuto);
            let (middle, _, _) = tx.insert_node_onto_edge(edge, node, [], floating, floating)?;
            Ok((middle, None))
        }
    }
}

#[derive(Clone, Copy)]
struct ChromePalette {
    surface: Hsla,
    border: Hsla,
    text: Hsla,
    hover: Hsla,
}

impl ChromePalette {
    fn new(dark: bool) -> Self {
        if dark {
            Self {
                surface: hsla(0.62, 0.22, 0.16, 1.0),
                border: hsla(0.62, 0.22, 0.33, 1.0),
                text: hsla(0.61, 0.16, 0.93, 1.0),
                hover: hsla(0.62, 0.24, 0.25, 1.0),
            }
        } else {
            Self {
                surface: hsla(0.0, 0.0, 1.0, 1.0),
                border: hsla(0.62, 0.23, 0.83, 1.0),
                text: hsla(0.62, 0.26, 0.23, 1.0),
                hover: hsla(0.63, 0.46, 0.94, 1.0),
            }
        }
    }
}

fn chrome_button(id: &'static str, label: &'static str, palette: ChromePalette) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(23.0))
        .px(px(7.0))
        .rounded(px(5.0))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(11.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(palette.text)
        .whitespace_nowrap()
        .cursor_pointer()
        .hover(move |style| style.bg(palette.hover))
        .child(label)
}

pub(super) fn selection_bar(
    graph: &Graph<StudyCard, (), ()>,
    nodes: &[NodeId],
    dark: bool,
    host: &WeakEntity<StudyCanvasWorkspace>,
) -> Div {
    let palette = ChromePalette::new(dark);
    let selected: Vec<_> = nodes.iter().filter_map(|id| graph.nodes.get(id)).collect();
    if selected.is_empty() {
        return div();
    }
    let muted = selected.iter().all(|node| node.muted);
    let locked = selected.iter().all(|node| node.draggable == Some(false));
    let has_branch = graph.nodes.values().any(|node| {
        node.branch_parent
            .is_some_and(|parent| nodes.contains(&parent))
    });
    div().pb(px(5.0)).child(
        div()
            .flex()
            .items_center()
            .gap(px(1.0))
            .p(px(2.0))
            .rounded(px(9.0))
            .border_1()
            .border_color(palette.border)
            .bg(palette.surface)
            .shadow_md()
            .children(
                [
                    ("Rename", StudyAction::Rename, nodes.len() == 1),
                    ("Fold", StudyAction::Fold, has_branch),
                    (
                        if muted { "Unmute" } else { "Mute" },
                        StudyAction::Mute(!muted),
                        true,
                    ),
                    (
                        if locked { "Unlock" } else { "Lock" },
                        StudyAction::Lock(!locked),
                        true,
                    ),
                    ("Delete", StudyAction::Delete, true),
                ]
                .into_iter()
                .map(|(label, action, enabled)| {
                    let host = host.clone();
                    let nodes = nodes.to_vec();
                    chrome_button(label, label, palette).when_else(
                        enabled,
                        |button| {
                            button.on_click(move |_, window, cx| {
                                let _ = host.update(cx, |this, cx| {
                                    this.run_study_action(action, &nodes, window, cx)
                                });
                            })
                        },
                        |button| button.opacity(0.4).cursor_default(),
                    )
                }),
            ),
    )
}
