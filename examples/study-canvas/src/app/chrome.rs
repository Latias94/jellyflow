use gpui_kit::base::input::Input;
use gpui_kit::{
    AnyElement, Div, Focusable as _, Hsla, Keystroke, MouseButton, Stateful, WeakEntity,
};
use jellyflow::{
    CanvasHitTarget, ConnectionEndpoint, EdgeAnchor, FloatingStrategy, GraphTransaction,
    StoreError, ViewPoint, ViewSize,
};
use jellyflow_gpui::EdgeHoverActionContext;

use super::*;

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
    AddChild,
    Rename,
    Fold,
    Focus,
    Mute(bool),
    Lock(bool),
    Delete,
    InsertLink(EdgeId, ViewPoint),
    DeleteLink(EdgeId),
    AddTopic(CanvasPoint),
    Fit,
    Reset,
    SaveBookmark,
}

impl StudyCanvasWorkspace {
    pub(super) fn on_shortcut(
        &mut self,
        key: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mods = key.modifiers;
        if key.key == "f" && (mods.control || mods.platform) && !mods.alt && !mods.shift {
            self.toggle_search(window, cx);
        } else if key.key == "escape" && self.context_menu.take().is_some() {
            cx.notify();
        } else if key.key == "escape" && self.canvas.read(cx).editing_node().is_some() {
            self.finish_title_edit(false, window, cx);
        } else if key.key == "escape" && self.search.is_some() {
            self.toggle_search(window, cx);
        } else {
            return;
        }
        cx.stop_propagation();
    }

    pub(super) fn toggle_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.context_menu = None;
        if self.search.take().is_some() {
            self.canvas.update(cx, |canvas, cx| {
                canvas.set_emphasis_mode(EmphasisMode::None, cx);
                window.focus(&canvas.focus_handle(cx), cx);
            });
        } else {
            self.finish_title_edit(false, window, cx);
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

    pub(super) fn jump_to_search_hit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(search) = self.search.as_mut() else {
            return;
        };
        let Some(&node) = search.hits.get(search.next) else {
            return;
        };
        search.next = (search.next + 1) % search.hits.len();
        self.canvas.update(cx, |canvas, cx| {
            let outside_focus = {
                let engine = canvas.engine();
                engine.view.focus_root().is_some()
                    && engine.view.visible_endpoint_or_proxy(node).is_none()
            };
            if outside_focus {
                canvas.set_focus_root(None, false, window, cx);
            }
            canvas.focus_node(node, true, Some(ViewportTransition::FAST), window, cx);
        });
    }

    pub(super) fn begin_title_edit(
        &mut self,
        node: NodeId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(card) = self.store.read(cx).graph().nodes.get(&node) else {
            return;
        };
        let title = card.data.title.clone();
        let started = self.canvas.update(cx, |canvas, cx| {
            let _ = canvas.select_node(Some(node), cx);
            if canvas.render_options().resolve_lod(canvas.viewport().zoom) != NodeLod::Full
                || !canvas.visible_node_ids().contains(&node)
            {
                canvas.focus_node(node, true, None, window, cx);
            }
            canvas.begin_edit(node, cx);
            canvas.editing_node() == Some(node)
        });
        if started {
            self.title_input.update(cx, |input, cx| {
                input.set_value(title, window, cx);
                input.select_all(window, cx);
                input.focus(window, cx);
            });
            cx.notify();
        }
    }

    pub(super) fn finish_title_edit(
        &mut self,
        commit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(node) = self.canvas.read(cx).editing_node() else {
            return;
        };
        if commit {
            let draft = self.title_input.read(cx).value();
            let result = self.store.update(cx, |store, cx| {
                let result = rename_card(store, node, &draft);
                if matches!(result, Ok(true)) {
                    cx.notify();
                }
                result
            });
            self.status_banner = match result {
                Ok(true) => format!("Renamed card to “{}”.", draft.trim()),
                Ok(false) => "Kept the original card title.".into(),
                Err(err) => format!("Could not rename card: {err}"),
            };
        }
        self.canvas
            .update(cx, |canvas, cx| canvas.end_edit(window, cx));
        cx.notify();
    }

    fn run_study_action(
        &mut self,
        action: StudyAction,
        nodes: &[NodeId],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = None;
        let node = nodes.first().copied();
        let transition = Some(ViewportTransition::FAST);
        match action {
            StudyAction::AddChild => {
                if let Some(parent) = node {
                    self.add_topic(Some(parent), CanvasPoint::default(), window, cx);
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
                            .view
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
            StudyAction::DeleteLink(edge) => self.delete_link(edge, cx),
            StudyAction::AddTopic(pos) => self.add_topic(None, pos, window, cx),
            StudyAction::Fit => self.canvas.update(cx, |canvas, cx| {
                canvas.fit_view(42.0, transition, window, cx);
            }),
            StudyAction::Reset => self.canvas.update(cx, |canvas, cx| {
                canvas.reset_zoom(transition, window, cx);
            }),
            StudyAction::SaveBookmark => self.save_camera_bookmark(cx),
        }
        cx.notify();
    }

    fn set_flags(&mut self, nodes: &[NodeId], value: bool, mute: bool, cx: &mut Context<Self>) {
        let result = self.store.update(cx, |store, cx| {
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

    fn add_topic(
        &mut self,
        parent: Option<NodeId>,
        pos: CanvasPoint,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.insert_topic(window, cx, |tx| {
            let mut node = new_topic(pos);
            if let Some(parent) = parent {
                let parent_node = tx
                    .graph()
                    .nodes
                    .get(&parent)
                    .ok_or(StoreError::MissingNode(parent))?;
                node.pos = CanvasPoint::new(parent_node.pos.x + 280.0, parent_node.pos.y);
                node.branch_parent = Some(parent);
                node.sibling_order = next_child_sibling_order(tx.graph(), Some(parent));
            }
            let node_id = tx.add_node_with_ports(node, [])?;
            if let Some(parent) = parent {
                let link = make_structural_edge(parent, node_id);
                let (edge, _) = tx.connect(
                    ConnectionEndpoint::new(parent, link.source_anchor),
                    ConnectionEndpoint::new(node_id, link.target_anchor),
                    EdgeKind::Structural,
                )?;
                tx.set_edge_route(edge, link.route, None)?;
            }
            Ok((node_id, parent))
        });
    }

    fn splice_topic(
        &mut self,
        edge: EdgeId,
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
        let (before, mut measured) = {
            let canvas = self.canvas.read(cx);
            let engine = canvas.engine();
            (
                engine.capture_layout_snapshot(self.store.read(cx)),
                engine.view.measured_node_sizes(),
            )
        };
        let root = self.root_id;
        let mode = self.active_layout;
        let result = self.store.update(cx, |store, cx| {
            let result = store.transaction(|tx| {
                let (node, anchor) = insert(tx)?;
                if let Some(anchor) = anchor {
                    measured.insert(node, CanvasSize::new(TOPIC_WIDTH, 48.0));
                    let scope = mindmap_branch_scope(tx.graph(), root);
                    let options = build_mindmap_layout_options(
                        tx.graph(),
                        root,
                        mode,
                        Some(anchor),
                        scope,
                        measured,
                    );
                    if let Ok(layout) = run_active_layout(tx.graph(), mode, &options) {
                        let fits = fit_containers_to_members(
                            tx.graph(),
                            &layout,
                            &options,
                            CONTAINER_PADDING,
                        );
                        tx.move_nodes(
                            layout
                                .nodes
                                .into_iter()
                                .map(|placed| (placed.node, placed.pos)),
                        )?;
                        for change in fits {
                            match change {
                                GraphChange::MoveNodes(moves) => {
                                    tx.move_nodes(moves)?;
                                }
                                GraphChange::ResizeNode { node, sizing } => {
                                    tx.resize_node(node, sizing)?;
                                }
                                _ => {}
                            }
                        }
                    }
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
                    self.animate_canvas_from_snapshot(&before, window, cx);
                }
                self.canvas.update(cx, |canvas, cx| {
                    canvas.sync_now(cx);
                    let endpoint = canvas.engine().view.visible_endpoint_or_proxy(node);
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
            let result = store.transaction(|tx| {
                let edge = tx.disconnect(edge_id)?;
                if edge.kind == EdgeKind::Structural
                    && tx
                        .graph()
                        .nodes
                        .get(&edge.target)
                        .is_some_and(|node| node.branch_parent == Some(edge.source))
                {
                    let order = next_child_sibling_order(tx.graph(), None);
                    tx.reparent_branch(edge.target, None, order, Some(BranchSide::Auto))?;
                }
                Ok(())
            });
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

    pub(super) fn render_camera_tools(&self, dark: bool, cx: &mut Context<Self>) -> Div {
        let canvas = self.canvas.read(cx);
        let bookmarked = canvas.engine().view.bookmark(BOOKMARK_NAME).is_some();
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
        let dark = self.dark_mode.get();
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
        let palette = ChromePalette::new(self.dark_mode.get());
        let mut target_nodes = Vec::new();
        let (title, items) = match req.target {
            CanvasHitTarget::ForegroundNode(node) | CanvasHitTarget::BackdropNode(node) => {
                let Some(card) = store.graph().nodes.get(&node) else {
                    return div();
                };
                target_nodes.push(node);
                let engine = canvas.engine();
                let has_children = !engine.view.branch_children(Some(node)).is_empty();
                (
                    card.data.title.clone(),
                    vec![
                        ("Add Child", StudyAction::AddChild, !card.is_container),
                        ("Rename   F2", StudyAction::Rename, true),
                        (
                            if engine.view.is_collapsed(node) {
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
            CanvasHitTarget::Edge(edge) => (
                "Link".into(),
                vec![
                    (
                        "Insert Card on Link",
                        StudyAction::InsertLink(edge, req.view_pos),
                        true,
                    ),
                    ("Delete Link", StudyAction::DeleteLink(edge), true),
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
                                this.run_study_action(action, &nodes, window, cx)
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

pub(super) fn rename_card(
    store: &mut StudyStore,
    node: NodeId,
    draft: &str,
) -> Result<bool, StoreError> {
    let title = draft.trim();
    let current = &store
        .graph()
        .nodes
        .get(&node)
        .ok_or(StoreError::MissingNode(node))?
        .data
        .title;
    if title.is_empty() || current == title {
        return Ok(false);
    }
    store.update_node_data(node, |card| title.clone_into(&mut card.title))?;
    Ok(true)
}

fn new_topic(pos: CanvasPoint) -> Node<StudyCard> {
    Node::new(
        "study.card",
        pos,
        StudyCard::topic("New topic", "", AccentColor::Indigo),
    )
    .with_sizing(NodeSizing::fixed_width(TOPIC_WIDTH))
}

pub(super) fn insert_topic_on_link(
    tx: &mut GraphTransaction<'_, StudyCard, (), ()>,
    edge_id: EdgeId,
    pos: CanvasPoint,
) -> Result<(NodeId, Option<NodeId>), StoreError> {
    let edge = tx
        .graph()
        .edges
        .get(&edge_id)
        .ok_or(StoreError::MissingEdge(edge_id))?;
    let target = edge.target;
    let mut node = new_topic(CanvasPoint::new(pos.x - TOPIC_WIDTH * 0.5, pos.y - 24.0));
    let parent = if edge.kind == EdgeKind::Structural {
        let child = tx
            .graph()
            .nodes
            .get(&target)
            .ok_or(StoreError::MissingNode(target))?;
        node.branch_parent = Some(edge.source);
        node.sibling_order = child.sibling_order;
        node.branch_side = child.branch_side;
        node.container = child.container;
        Some(edge.source)
    } else {
        None
    };
    let floating = EdgeAnchor::Floating(FloatingStrategy::HorizontalAuto);
    let (middle, _, _) = tx.insert_node_onto_edge(edge_id, node, [], floating, floating)?;
    if parent.is_some() {
        tx.reparent_branch(target, Some(middle), 10, None)?;
    }
    Ok((middle, parent))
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

pub(super) fn edge_plus(
    graph: &Graph<StudyCard, (), ()>,
    action: EdgeHoverActionContext,
    dark: bool,
    host: &WeakEntity<StudyCanvasWorkspace>,
) -> AnyElement {
    if !graph
        .edges
        .get(&action.edge)
        .is_some_and(|edge| edge.kind == EdgeKind::Structural)
    {
        return div().into_any_element();
    }
    let palette = ChromePalette::new(dark);
    let host = host.clone();
    chrome_button("branch-insert", "+", palette)
        .size(px(22.0))
        .p_0()
        .rounded_full()
        .text_size(px(14.0))
        .bg(palette.surface)
        .border_1()
        .border_color(palette.border)
        .shadow_md()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, window, cx| {
            let _ = host.update(cx, |this, cx| {
                this.run_study_action(
                    StudyAction::InsertLink(action.edge, action.screen_pos),
                    &[],
                    window,
                    cx,
                )
            });
        })
        .into_any_element()
}
