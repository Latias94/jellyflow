use super::drafts::reflow_card;
use gpui_kit::{Div, Hsla, Stateful, WeakEntity};
use jellyflow::{
    EdgeAnchor, FloatingStrategy, GraphTransaction, HitTarget, StoreError, ViewEdgeId, ViewPoint,
    ViewSize,
};
use jellyflow_mindmap::MindmapError;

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

#[derive(Clone, Copy)]
pub(super) enum StudyAction {
    CopyText,
    AddChild,
    Connect,
    AddSummary,
    WrapSelection,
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
            StudyAction::Connect => {
                if let Some(node) = node {
                    self.finish_title_edit(EditExitMode::Suspend, window, cx);
                    self.cancel_peek(cx);
                    let armed = self.canvas.update(cx, |canvas, cx| {
                        canvas.begin_connect_from_node(node, None, window, cx)
                    });
                    if armed {
                        self.status_banner =
                            "Connecting: click any target card to link, or press Esc to cancel."
                                .into();
                    }
                }
            }
            StudyAction::AddSummary | StudyAction::WrapSelection => {
                let wrap = matches!(action, StudyAction::WrapSelection);
                let mut card = new_topic(CanvasPoint::default());
                card.data.title = if wrap { "New parent" } else { "Summary" }.into();
                let id = card.id;
                let spec = self.pending_card(&card);
                let source = self.store.read(cx);
                let selected = nodes.iter().copied();
                let command = if wrap {
                    MindmapCommand::wrap_selection(source, selected, spec, None)
                } else {
                    MindmapCommand::add_summary_from_selection_with_spec(source, selected, spec)
                };
                match command {
                    Some(command) => {
                        if self.run_command(command, Some(card), window, cx) {
                            self.status_banner = if wrap {
                                "Wrapped selection. Double-click the parent to rename."
                            } else {
                                "Added a summary. Double-click the title to edit."
                            }
                            .into();
                            self.canvas.update(cx, |canvas, cx| {
                                canvas.select_node(Some(id), cx);
                                if !canvas.visible_node_ids().contains(&id) {
                                    canvas.focus_node(id, true, transition, window, cx);
                                }
                            });
                        }
                    }
                    None => {
                        self.status_banner = if wrap {
                            "Select compatible cards or branches to wrap."
                        } else {
                            "Select adjacent siblings under the same parent."
                        }
                        .into()
                    }
                }
            }
            StudyAction::ChangeConnector => {
                let preset = self.layout.borrow().preset.clone();
                match self.store.read(cx).connector_command(nodes, &preset.theme) {
                    Ok(command) => {
                        if self.run_command(command, None, window, cx) {
                            let route = self.store.read(cx).graph().nodes[&nodes[0]]
                                .branch_connector
                                .and_then(|style| style.route);
                            self.status_banner = match route {
                                Some(EdgeRoute::ForkSpine { .. }) => {
                                    "Subtree uses fork connectors."
                                }
                                Some(EdgeRoute::OrganicTrunk { .. }) => {
                                    "Subtree uses organic trunks."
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
                    .filter(|&node| {
                        let engine = self.canvas.read(cx).engine();
                        engine.view().has_branch_children(node) || engine.view().is_collapsed(node)
                    })
                    .collect();
                for branch in branches {
                    self.toggle_fold(branch, true, window, cx);
                }
            }
            StudyAction::Focus => self.focus_branch(node, window, cx),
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
                    window,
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
            &mut GraphTransaction<'_, StudyCard, StudyEdgeData, ()>,
        ) -> Result<(NodeId, Option<NodeId>), StoreError>,
    ) {
        let before = self.canvas.read(cx).capture_layout_snapshot(cx);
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
                            .resolve_node_style_in_layout(
                                &tx.as_source(),
                                &mut Default::default(),
                                node,
                                Some(layout.mode.orientation()),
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
                        canvas.set_focus_root(None, window, cx);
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
                toolbar_btn("wrap-selection", "Wrap", false, dark).on_click(cx.listener(
                    |this, _, window, cx| {
                        this.selected_action(StudyAction::WrapSelection, window, cx)
                    },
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
        let bookmarked = canvas.bookmark_cloned(BOOKMARK_NAME).is_some();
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
                let has_children =
                    engine.view().has_branch_children(node) || engine.view().is_collapsed(node);
                (
                    card.data.title.clone(),
                    vec![
                        ("Copy Text", StudyAction::CopyText, true),
                        ("Add Child", StudyAction::AddChild, !card.is_container),
                        ("Connect   L", StudyAction::Connect, !card.is_container),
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
                            if card.locked { "Unlock" } else { "Lock" },
                            StudyAction::Lock(!card.locked),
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

pub(super) fn new_topic(pos: CanvasPoint) -> Node<StudyCard> {
    Node::new(
        "study.card",
        pos,
        StudyCard::topic("New topic", "", AccentColor::Indigo),
    )
    .with_sizing(jellyflow::NodeSizing::fixed_width(TOPIC_WIDTH))
}

pub(super) fn insert_topic_on_link(
    tx: &mut GraphTransaction<'_, StudyCard, StudyEdgeData, ()>,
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
pub(super) struct ChromePalette {
    pub(super) surface: Hsla,
    pub(super) border: Hsla,
    pub(super) text: Hsla,
    pub(super) hover: Hsla,
}

impl ChromePalette {
    pub(super) fn new(dark: bool) -> Self {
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

pub(super) fn chrome_button(
    id: &'static str,
    label: &'static str,
    palette: ChromePalette,
) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(24.0))
        .min_w(px(24.))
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
    graph: &StudyGraph,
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
    let locked = selected.iter().all(|node| node.locked);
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
                    (
                        "Connect",
                        StudyAction::Connect,
                        nodes.len() == 1 && !selected[0].is_container,
                    ),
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
