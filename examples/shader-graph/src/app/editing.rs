use super::render::{chrome_button, studio_panel};
use super::{NodeSearch, ShaderGraphWorkspace};
use crate::model::ShaderStore;
use gpui_kit::base::input::{Input, InputEvent, InputState};
use gpui_kit::{
    Context, Entity, Focusable as _, InteractiveElement as _, IntoElement, KeyDownEvent,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window, div, hsla, px,
};
use jellyflow::{
    EditPhase, EditReconcile, EditSession, EmphasisMode, GraphSource as _, LogicalKey, NodeId,
    ViewportTransition,
};
use jellyflow_gpui_kit::key_sample_from_keystroke;

pub(super) enum RenameExit {
    Commit,
    Cancel,
    Suspend,
}

impl ShaderGraphWorkspace {
    pub(super) fn active_rename_target(&self) -> Option<NodeId> {
        self.rename
            .as_ref()
            .filter(|session| session.phase() == EditPhase::Active)
            .map(EditSession::target)
    }

    pub(super) fn handle_workspace_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A canvas pointer press can unmount the editor without changing selection.
        if self.active_rename_target().is_some() && self.canvas.read(cx).editing_node().is_none() {
            self.finish_rename(RenameExit::Suspend, window, cx);
        }
        let rename = self.rename_input.read(cx);
        let search = self.search_input.read(cx);
        if event.prefer_character_input
            || (rename.is_composing() && rename.focus_handle(cx).is_focused(window))
            || (search.is_composing() && search.focus_handle(cx).is_focused(window))
        {
            return;
        }
        let editing = self.active_rename_target().is_some()
            || self.canvas.read(cx).editing_node().is_some()
            || rename.focus_handle(cx).is_focused(window);
        let Some(sample) = key_sample_from_keystroke(&event.keystroke) else {
            return;
        };
        let mods = sample.modifiers;
        match sample.key {
            LogicalKey::Char('f')
                if !editing && (mods.meta || mods.control) && !mods.shift && !mods.alt =>
            {
                self.toggle_search(window, cx);
            }
            LogicalKey::Escape if self.quick_add.is_some() => self.dismiss_quick_add(window, cx),
            LogicalKey::Escape if self.context_menu.is_some() => {
                self.context_menu = None;
                self.focus_canvas(window, cx);
                cx.notify();
            }
            LogicalKey::Escape if editing => {
                self.finish_rename(RenameExit::Cancel, window, cx);
            }
            LogicalKey::Escape if self.search.is_some() => {
                self.toggle_search(window, cx);
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    pub(super) fn toggle_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.context_menu = None;
        self.dismiss_quick_add(window, cx);
        self.finish_rename(RenameExit::Suspend, window, cx);
        if self.search.take().is_some() {
            self.set_lineage_emphasis(cx);
            self.focus_canvas(window, cx);
        } else {
            self.search = Some(NodeSearch::default());
            self.search_input.update(cx, |input, cx| {
                input.set_value("", window, cx);
                input.focus(window, cx);
            });
            self.refresh_search(cx);
        }
        cx.notify();
    }

    pub(super) fn set_lineage_emphasis(&mut self, cx: &mut Context<Self>) {
        let mode = if self.lineage_emphasis {
            EmphasisMode::selection_lineage(true, true)
        } else {
            EmphasisMode::None
        };
        self.canvas
            .update(cx, |canvas, cx| canvas.set_emphasis_mode(mode, cx));
    }

    pub(super) fn refresh_search(&mut self, cx: &mut Context<Self>) {
        let Some(search) = &mut self.search else {
            return;
        };
        let query = self.search_input.read(cx).value();
        let hits = shader_search_hits(self.store.read(cx), query.as_ref());
        if hits != search.hits {
            search.hits = hits;
            search.next = 0;
        }
        if query.trim().is_empty() {
            self.set_lineage_emphasis(cx);
        } else {
            let mode = EmphasisMode::custom_nodes(search.hits.iter().copied());
            self.canvas
                .update(cx, |canvas, cx| canvas.set_emphasis_mode(mode, cx));
        }
    }

    pub(super) fn on_search_input(
        &mut self,
        _: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(search) = &mut self.search else {
            return;
        };
        match event {
            InputEvent::Change => {
                search.next = 0;
                self.refresh_search(cx);
                cx.notify();
            }
            InputEvent::PressEnter { .. } if !self.search_input.read(cx).is_composing() => {
                if let Some(&node) = search.hits.get(search.next) {
                    search.next = (search.next + 1) % search.hits.len();
                    self.canvas.update(cx, |canvas, cx| {
                        canvas.focus_node(node, true, Some(ViewportTransition::FAST), window, cx);
                    });
                }
            }
            _ => {}
        }
    }

    pub(super) fn begin_rename(
        &mut self,
        node: NodeId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active_rename_target() == Some(node)
            && self.canvas.read(cx).editing_node() == Some(node)
        {
            self.rename_input
                .update(cx, |input, cx| input.focus(window, cx));
            return;
        }
        self.finish_rename(RenameExit::Suspend, window, cx);
        let (document, title) = {
            let store = self.store.read(cx);
            let Some(title) = store.graph().nodes.get(&node).map(|n| n.data.title.clone()) else {
                return;
            };
            (store.document_key(), title)
        };
        self.canvas.update(cx, |canvas, cx| {
            if canvas.viewport().zoom < 0.50 {
                canvas.focus_node(node, true, None, window, cx);
            } else if !canvas.selection().nodes.contains(&node) {
                let _ = canvas.select_node(Some(node), cx);
            }
            canvas.begin_edit(node, cx);
        });
        if self.canvas.read(cx).editing_node() == Some(node) {
            let draft = match &mut self.rename {
                Some(session) if session.target() == node => {
                    if matches!(
                        session.reconcile(document, Some(&title)),
                        EditReconcile::Missing | EditReconcile::WrongDocument
                    ) {
                        *session = EditSession::new_active(document, node, title);
                    } else {
                        session.promote_active();
                    }
                    session.draft().clone()
                }
                slot => {
                    let session = EditSession::new_active(document, node, title);
                    let draft = session.draft().clone();
                    *slot = Some(session);
                    draft
                }
            };
            self.rename_input.update(cx, |input, cx| {
                input.set_value(draft, window, cx);
                input.select_all(window, cx);
                input.focus(window, cx);
            });
            cx.notify();
        }
    }

    pub(super) fn finish_rename(
        &mut self,
        exit: RenameExit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(node) = self.active_rename_target() else {
            return;
        };
        let value = self.rename_input.read(cx).value().to_string();
        match exit {
            RenameExit::Suspend => {
                if let Some(session) = &mut self.rename {
                    *session.draft_mut() = value;
                    let store = self.store.read(cx);
                    let live = store.graph().nodes.get(&node).map(|n| &n.data.title);
                    match session.reconcile(store.document_key(), live) {
                        EditReconcile::Dirty | EditReconcile::Conflicted => session.suspend(),
                        _ => self.rename = None,
                    }
                }
            }
            RenameExit::Commit => {
                let Some(mut session) = self.rename.take() else {
                    return;
                };
                *session.draft_mut() = value;
                let (document, live) = {
                    let store = self.store.read(cx);
                    (
                        store.document_key(),
                        store.graph().nodes.get(&node).map(|n| n.data.title.clone()),
                    )
                };
                match session.reconcile(document, live.as_ref()) {
                    EditReconcile::Dirty => {
                        let draft = session.draft().to_owned();
                        let updated = self.store.update(cx, |store, cx| {
                            let result = rename_shader_node(store, node, &draft);
                            if matches!(result, Ok(true)) {
                                cx.notify();
                            }
                            result
                        });
                        match updated {
                            Ok(true) => self.reconcile_document(cx),
                            Err(error) => {
                                self.rename = Some(session);
                                self.status_banner = format!("Cannot rename node: {error}");
                                cx.notify();
                                return;
                            }
                            Ok(false) => {}
                        }
                    }
                    EditReconcile::Clean => {}
                    _ => {
                        self.status_banner = "Node changed during rename. Rename canceled.".into();
                    }
                }
            }
            RenameExit::Cancel => {
                self.rename = None;
            }
        }
        let restore_focus = !matches!(exit, RenameExit::Suspend)
            || self
                .rename_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window);
        self.canvas.update(cx, |canvas, cx| {
            if restore_focus {
                canvas.end_edit(window, cx);
            } else {
                canvas.set_editing_node(None, cx);
            }
        });
        cx.notify();
    }

    pub(super) fn render_search(
        &self,
        search: &NodeSearch,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let count = search.hits.len();
        studio_panel()
            .occlude()
            .absolute()
            .right(px(12.0))
            .top(px(12.0))
            .w(px(316.0))
            .p(px(5.0))
            .flex()
            .items_center()
            .gap(px(7.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h(px(25.0))
                    .px(px(7.0))
                    .rounded(px(5.0))
                    .bg(hsla(0.62, 0.26, 0.08, 1.0))
                    .border_1()
                    .border_color(hsla(0.54, 0.36, 0.36, 0.95))
                    .text_size(px(11.0))
                    .child(Input::new(&self.search_input)),
            )
            .child(
                div()
                    .flex_none()
                    .whitespace_nowrap()
                    .text_size(px(10.0))
                    .text_color(hsla(0.60, 0.16, 0.76, 1.0))
                    .child(if count == 1 {
                        "1 match".into()
                    } else {
                        format!("{count} matches")
                    }),
            )
            .child(
                chrome_button("close-find", "×")
                    .text_size(px(14.0))
                    .aria_label("Close search")
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_search(window, cx))),
            )
    }
}

pub(super) fn shader_search_hits(store: &ShaderStore, query: &str) -> Vec<NodeId> {
    let graph = store.graph();
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return Vec::new();
    }
    let matches = |text: &str| text.to_lowercase().contains(&query);
    let mut hits: Vec<_> = graph
        .nodes
        .values()
        .filter(|node| {
            matches(&node.data.title) || matches(&node.data.display_subtitle(store, node.id))
        })
        .map(|node| node.id)
        .chain(
            graph
                .ports
                .values()
                .filter(|port| matches(&port.data.label))
                .map(|port| port.node),
        )
        .collect();
    hits.sort_unstable();
    hits.dedup();
    hits.sort_by_cached_key(|id| graph.nodes[id].data.title.to_lowercase());
    hits
}

pub(super) fn rename_shader_node(
    store: &mut ShaderStore,
    node: NodeId,
    draft: &str,
) -> Result<bool, jellyflow::StoreError> {
    let title = draft.trim();
    if title.is_empty()
        || store
            .graph()
            .nodes
            .get(&node)
            .is_some_and(|node| node.data.title == title)
    {
        return Ok(false);
    }
    store.update_node_data(node, |data| title.clone_into(&mut data.title))?;
    Ok(true)
}
