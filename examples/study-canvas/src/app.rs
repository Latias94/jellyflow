//! Three-pane reading + spatial mindmap + synchronized outline workspace.

mod chrome;
mod editing;

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::base::input::{InputEvent, InputState};
use gpui_kit::component::resizable::{h_resizable, resizable_panel};
use gpui_kit::{
    App, AppContext as _, Context, Entity, FontWeight, Hsla, InputPreference,
    InteractiveElement as _, IntoElement, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, Window, div, hsla, prelude::FluentBuilder as _,
    px,
};
use jellyflow::{
    ApplyOutcome, CanvasEvent, CanvasPoint, ContextMenuRequest, DocumentKey, DropIntent, EdgeId,
    EdgeKind, EdgeRoute, EditSession, EmphasisMode, Graph, GraphChange, GraphRevisions,
    GraphSource, Node, NodeId, NodeLod, ToolMode, ViewportTransition,
};
use jellyflow_gpui_kit::{
    ExternalDragPayload, FlowCanvas, FlowCanvasEvent, GridStyle, MiniMapNodeStyle,
    edge_label_renderer, edge_style_resolver, minimap_style_resolver, node_hover_chrome_renderer,
    selection_overlay_renderer,
};
use jellyflow_layout::{EdgeRouteRequest, LayoutGeometry, LayoutScratch, route_edges};
use jellyflow_mindmap::{
    CollectorTarget, MindmapCommand, PendingNodeSpec, SiblingPosition, plan_ghost_slot,
    plan_mindmap_command, sync_fold_compaction,
};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::cards::{
    ActiveTagCell, CardInteractions, DragPassageGhost, StudyCardMeasurer, build_study_card_renderer,
};
use crate::model::{
    AccentColor, ActiveLayout, CanvasMode, ReaderPassage, StudyCard, StudyLayout, StudyPreset,
    StudyStore, build_initial_study_workspace, color, edge_style, node_style,
};
use crate::model::{Occurrences, PendingExcerpt};
use crate::workspaces::{Research, RevealHistory, WorkspaceKind, reveal_with_layout, tabular};
use chrome::CardSearch;
use jellyflow::RevealOptions;
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq)]
enum EditExitMode {
    Suspend,
    Commit,
    Discard,
}

#[derive(Clone, Default, PartialEq, Debug)]
struct CardBaseline {
    title: String,
    note: String,
}

impl CardBaseline {
    fn new(title: impl Into<String>, note: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            note: note.into(),
        }
    }
}

// Editing one field must not turn an incoming change to the other into a conflict.
struct CardDraft {
    title: EditSession<String>,
    note: EditSession<String>,
    overwrite_pending: bool,
}

impl CardDraft {
    fn reconcile(
        &mut self,
        document: DocumentKey,
        title: &str,
        note: &str,
    ) -> (CardBaseline, bool) {
        for (field, live) in [(&mut self.title, title), (&mut self.note, note)] {
            if field.draft() == live {
                field.accept_live_as_baseline(live.to_owned());
            } else {
                field.reconcile(document, Some(&live.to_owned()));
            }
        }
        let values = CardBaseline::new(self.title.draft(), self.note.draft());
        (
            values,
            self.title.conflict().is_some() || self.note.conflict().is_some(),
        )
    }

    fn is_dirty(&self) -> bool {
        self.title.is_dirty() || self.note.is_dirty()
    }
}

#[derive(Default)]
struct CardEditor {
    active: Option<NodeId>,
    drafts: BTreeMap<NodeId, CardDraft>,
}

impl CardEditor {
    fn sync_document(&mut self, document: DocumentKey) {
        if self
            .drafts
            .values()
            .next()
            .is_some_and(|draft| draft.title.document() != document)
        {
            self.drafts.clear();
            self.active = None;
        }
    }

    fn begin(
        &mut self,
        document: DocumentKey,
        id: NodeId,
        title: &str,
        note: &str,
    ) -> (CardBaseline, bool) {
        self.sync_document(document);
        self.active = Some(id);
        let draft = self.drafts.entry(id).or_insert_with(|| CardDraft {
            title: EditSession::new_active(document, id, title.to_owned()),
            note: EditSession::new_active(document, id, note.to_owned()),
            overwrite_pending: false,
        });
        draft.title.promote_active();
        draft.note.promote_active();
        let (values, conflict) = draft.reconcile(document, title, note);
        draft.overwrite_pending &= draft.is_dirty();
        (values, conflict || draft.overwrite_pending)
    }

    fn changes<'a>(&self, values: &'a CardBaseline) -> (Option<&'a str>, Option<&'a str>) {
        let draft = &self.drafts[&self.active.expect("active card")];
        (
            (&values.title != draft.title.baseline()).then_some(&values.title),
            (&values.note != draft.note.baseline()).then_some(&values.note),
        )
    }

    fn remember(&mut self, values: &CardBaseline) -> &mut CardDraft {
        let draft = self
            .drafts
            .get_mut(&self.active.expect("active card"))
            .expect("active draft");
        draft.title.draft_mut().clone_from(&values.title);
        draft.note.draft_mut().clone_from(&values.note);
        draft
    }

    fn prepare_commit(&mut self, current: &StudyCard, values: &mut CardBaseline) -> bool {
        let draft = self.remember(values);
        let (reconciled, conflict) =
            draft.reconcile(draft.title.document(), &current.title, &current.note);
        *values = reconciled;
        if conflict {
            // The next Enter confirms this version only. Recheck both fields on retry.
            draft.overwrite_pending = true;
            draft.title.accept_live_as_baseline(current.title.clone());
            draft.note.accept_live_as_baseline(current.note.clone());
        }
        !conflict
    }

    fn finish(&mut self, mode: EditExitMode, values: &CardBaseline) {
        let Some(id) = self.active else { return };
        let draft = self.remember(values);
        if mode == EditExitMode::Suspend && draft.is_dirty() {
            draft.title.suspend();
            draft.note.suspend();
        } else {
            self.drafts.remove(&id);
        }
        self.active = None;
    }
}

#[derive(Default)]
struct ReaderState {
    previous_passage_id: Option<usize>,
    previous_reveal: Option<NodeId>,
    previous_active_node: Option<NodeId>,
    activated_node: Option<NodeId>,
}

impl ReaderState {
    fn restore_visible_selection(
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

fn outline_target(active: Option<NodeId>, selection: &jellyflow::Selection) -> Option<NodeId> {
    active.filter(|id| {
        selection.nodes.len() == 1
            && selection.nodes.contains(id)
            && selection.edges.is_empty()
            && selection.structural_branches.is_empty()
    })
}

/// Startup showcase mode (used interactively and for automated multi-state visual verification).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DemoState {
    #[default]
    Full,
    Folded,
    Compact,
    Overview,
    Dark,
    Focus,
}

pub struct StudyCanvasWorkspace {
    kind: WorkspaceKind,
    research: BTreeMap<WorkspaceKind, Entity<Research>>,
    store: Entity<StudyStore>,
    canvas: Entity<FlowCanvas<StudyStore>>,
    passages: Rc<[ReaderPassage]>,
    pinned_collector: Option<CollectorTarget>,
    pending_drag: Rc<RefCell<Option<PendingExcerpt>>>,
    occurrences: Occurrences<usize>,
    indexed_passages: (DocumentKey, Option<GraphRevisions>),
    passage: Option<usize>,
    chooser: Option<usize>,
    reader_scroll: gpui_kit::ScrollHandle,
    returns: RevealHistory<ReaderState>,
    reveal_selection: Option<jellyflow::Selection>,
    revealed: Rc<std::cell::Cell<Option<NodeId>>>,
    edit: CardEditor,
    root_id: NodeId,
    foldable_branch_id: NodeId,
    focus_demo_id: NodeId,
    active_node: Option<NodeId>,
    outline_focus: gpui_kit::FocusHandle,
    active_tag: ActiveTagCell,
    context_menu: Option<(ContextMenuRequest, String)>,
    search_input: Entity<InputState>,
    search: Option<CardSearch>,
    title_input: Entity<InputState>,
    note_input: Entity<InputState>,
    canvas_mode: CanvasMode,
    layout: Rc<RefCell<StudyLayout>>,
    card_measurer: Rc<StudyCardMeasurer>,
    obstacle_routing_on: bool,
    status_banner: String,
    initial_layout_pending: bool,
    demo_state: DemoState,
}

impl StudyCanvasWorkspace {
    pub fn new(
        kind: WorkspaceKind,
        demo_state: DemoState,
        preset: &'static StudyPreset,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let seed = build_initial_study_workspace();
        let active_tag: ActiveTagCell = Rc::new(RefCell::new(None));
        let search_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Find in cards…")
                .context_menu(false)
        });
        let title_input = cx.new(|cx| InputState::new(window, cx).context_menu(false));
        let note_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Add a note")
                .context_menu(false)
        });
        let layout = Rc::new(RefCell::new(StudyLayout::new(seed.root_id)));
        layout.borrow_mut().set_preset(preset);
        let passages: Rc<[ReaderPassage]> = seed.passages.into();
        let card_measurer = Rc::new(StudyCardMeasurer::new(window));
        let canvas_mode = CanvasMode::Mindmap;

        let store = cx.new(|_| seed.store);
        let weak_self = cx.entity().downgrade();
        let revealed = Rc::default();
        let interactions = CardInteractions {
            revealed: Rc::clone(&revealed),
            active_tag: active_tag.clone(),
            on_tag_click: Rc::new({
                let weak = weak_self.clone();
                move |tag, window, cx| {
                    let _ = weak.update(cx, |this, cx| this.toggle_tag_filter(tag, window, cx));
                }
            }),
            on_toggle_fold: Rc::new({
                let weak = weak_self.clone();
                move |node_id, window, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.canvas.update(cx, |c, cx| {
                            c.toggle_collapse(node_id, window, cx);
                        });
                        this.status_banner =
                            "Toggled branch collapse from card badge — cross-links proxy onto ancestor."
                                .into();
                        cx.notify();
                    });
                }
            }),
            on_citation_click: Rc::new({
                let weak = weak_self.clone();
                move |passage_id, _window, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        if let Some(ix) = this.passages.iter().position(|p| p.id == passage_id) {
                            this.show_passage(Some(ix));
                            this.status_banner = format!("Source · {}", this.passages[ix].title);
                            cx.notify();
                        }
                    });
                }
            }),
        };
        let renderer = build_study_card_renderer(
            layout.clone(),
            interactions,
            title_input.clone(),
            note_input.clone(),
        );
        let mm_layout = layout.clone();
        let minimap_resolver =
            minimap_style_resolver(move |src: &Entity<StudyStore>, target, cx| {
                let theme = &mm_layout.borrow().preset.theme;
                let dark = theme.palette.surface.dark;
                let Some(node) = src.read(cx).graph().nodes.get(&target.node) else {
                    return MiniMapNodeStyle::default();
                };
                let accent = if target.is_container
                    || theme.skeleton.branch.color_mode
                        == jellyflow_mindmap::BranchColorMode::ByDepth
                {
                    node.data.accent.stripe(dark)
                } else {
                    color(node_style(src.read(cx), theme, target.node).accent)
                };
                if target.is_container {
                    MiniMapNodeStyle::default()
                        .with_fill(hsla(
                            accent.h,
                            accent.s,
                            accent.l,
                            if dark { 0.16 } else { 0.12 },
                        ))
                        .with_border(hsla(accent.h, accent.s, accent.l, 0.55))
                } else {
                    MiniMapNodeStyle::default().with_fill(hsla(
                        accent.h,
                        accent.s,
                        accent.l,
                        if target.selected { 1.0 } else { 0.86 },
                    ))
                }
            });

        let chrome_layout = layout.clone();
        let selection_host = weak_self.clone();
        let edge_layout = layout.clone();
        let edge_label_layout = layout.clone();
        let drop_layout = layout.clone();
        let preview_layout = layout.clone();
        let pending_drag: Rc<RefCell<Option<PendingExcerpt>>> = Rc::default();
        let preview_drag = pending_drag.clone();
        let drop_drag = pending_drag.clone();
        let measure_drop = card_measurer.clone();
        let canvas = cx.new(|cx| {
            let mut canvas = FlowCanvas::new("study-flow-canvas", store.clone(), renderer, cx)
                .with_profile(canvas_mode.measurement_profile(&preset.theme))
                .with_node_hover_chrome_renderer(node_hover_chrome_renderer(|_, ctx, _, _| {
                    crate::workspaces::branch_tip(&ctx.item, None)
                }))
                .with_edge_style_resolver(edge_style_resolver(
                    move |store: &Entity<StudyStore>, edge, cx| {
                        edge_style(store.read(cx), &edge_layout.borrow().preset.theme, edge)
                    },
                ))
                .with_edge_label_renderer(edge_label_renderer(
                    move |store: &Entity<StudyStore>, ctx, _window, cx| {
                        let Some(label) = ctx.label.as_ref() else {
                            return div().into_any_element();
                        };
                        let dark = edge_label_layout.borrow().preset.theme.palette.surface.dark;
                        let store_ref = store.read(cx);
                        let accent = store_ref
                            .graph()
                            .edges
                            .get(&ctx.item.edge)
                            .and_then(|e| store_ref.graph().nodes.get(&e.target))
                            .map(|n| n.data.accent)
                            .unwrap_or(AccentColor::Indigo);
                        let ink = accent.stripe(dark);
                        let fill = if dark {
                            Hsla { a: 0.28, ..ink }
                        } else {
                            accent.frame_fill(false)
                        };
                        let border = accent.frame_border(dark);
                        div()
                            .px(px(8.0))
                            .flex()
                            .items_center()
                            .h(px(18.))
                            .rounded_full()
                            .bg(fill)
                            .border_1()
                            .border_color(border)
                            .text_size(px(10.0))
                            .line_height(px(10.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(ink)
                            .child(label.clone())
                            .into_any_element()
                    },
                ))
                .with_appearance(preset.appearance())
                .with_selection_overlay_renderer(selection_overlay_renderer(
                    move |store: &Entity<StudyStore>, selection, _, cx| {
                        chrome::selection_bar(
                            store.read(cx).graph(),
                            &selection.selected_nodes,
                            chrome_layout.borrow().preset.theme.palette.surface.dark,
                            &selection_host,
                        )
                    },
                ))
                .with_minimap_style_resolver(minimap_resolver);
            canvas.on_drop_handler(move |store, request| {
                let layout = drop_layout.borrow();
                let theme = &layout.preset.theme;
                let style = match request.preview.intent {
                    DropIntent::MergeInto { target } => node_style(store, theme, target),
                    _ => theme.resolve_node_style(1, None),
                };
                store.handle_drop(request, &layout, drop_drag.borrow_mut().take(), |node| {
                    measure_drop.measure(node, style)
                })
            });
            canvas.on_drag_preview(move |store, view, preview, roots| {
                let mut policy = preview_layout.borrow().mode.policy();

                let mut scratch = LayoutScratch::default();
                if !roots.is_empty() {
                    policy.container_fit = None;
                    return plan_ghost_slot(store, view, &policy, preview, roots, &mut scratch);
                }
                let new_node = preview_drag.borrow().as_ref()?.spec.clone();
                let command = match preview.intent {
                    DropIntent::AsChild { parent, side } => MindmapCommand::InsertChild {
                        parent,
                        new_node,
                        side: Some(side),
                    },
                    DropIntent::InsertSibling {
                        parent: Some(_),
                        before_node,
                        after_node,
                        side,
                        ..
                    } => MindmapCommand::InsertSibling {
                        anchor: after_node.or(before_node)?,
                        position: if after_node.is_some() {
                            SiblingPosition::Before
                        } else {
                            SiblingPosition::After
                        },
                        new_node,
                        side,
                    },
                    _ => return None,
                };
                let plan = plan_mindmap_command(
                    store,
                    &policy,
                    &preview_layout.borrow().geometry(),
                    &mut scratch,
                    &command,
                )
                .ok()?;
                Some(plan.preview_positions)
            });
            canvas
        });

        cx.subscribe_in(&canvas, window, Self::on_canvas_event)
            .detach();
        cx.subscribe(&search_input, |this, input, event, cx| match event {
            InputEvent::Change => this.refresh_search(cx),
            InputEvent::PressEnter { .. } if !input.read(cx).is_composing() => {
                this.jump_to_search_hit(cx)
            }
            _ => {}
        })
        .detach();
        for editor in [&title_input, &note_input] {
            cx.subscribe_in(editor, window, |this, _, event, window, cx| match event {
                InputEvent::PressEnter { .. } => {
                    this.finish_title_edit(EditExitMode::Commit, window, cx)
                }
                InputEvent::Blur if !this.editor_focused(window, cx) => {
                    this.finish_title_edit(EditExitMode::Suspend, window, cx)
                }
                _ => {}
            })
            .detach();
        }
        cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                this.suspend_drafts(window, cx);
            }
        })
        .detach();
        cx.observe_in(&store, window, |this, _, window, cx| {
            this.edit.sync_document(this.store.read(cx).document_key());
            this.rebuild_passage_index(cx);
            this.refresh_fold_layout(window, cx);
            this.context_menu
                .take_if(|(req, _)| !req.is_valid_for(this.store.read(cx)));
            this.chooser = this.chooser.filter(|ix| {
                this.occurrences
                    .cards
                    .get(ix)
                    .is_some_and(|ids| ids.len() > 1)
            });
            this.refresh_search(cx);
            if let Some(tag) = this.active_tag.borrow().as_ref() {
                let matches = this.tag_matches(tag, cx);
                this.canvas.update(cx, |c, cx| {
                    c.set_emphasis_mode(EmphasisMode::custom_nodes(matches), cx)
                });
            }
            cx.notify();
        })
        .detach();
        let window_id = window.window_handle().window_id();
        cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle().window_id() == window_id
                && event.input_preference != InputPreference::CharacterInput
            {
                let _ = weak_self.update(cx, |this, cx| {
                    this.on_shortcut(&event.keystroke, window, cx)
                });
            }
        })
        .detach();

        let mut research = BTreeMap::new();
        if kind != WorkspaceKind::Clusters {
            research.insert(kind, cx.new(|cx| Research::new(kind, window, cx)));
        }
        Self {
            kind,
            research,
            occurrences: Occurrences::index(store.read(cx).graph(), &passages),
            indexed_passages: (store.read(cx).document_key(), store.read(cx).revisions()),
            store,
            canvas,
            passages,
            pinned_collector: None,
            pending_drag,
            passage: None,
            chooser: None,
            reader_scroll: Default::default(),
            returns: RevealHistory::default(),
            reveal_selection: None,
            revealed,
            edit: CardEditor::default(),
            root_id: seed.root_id,
            foldable_branch_id: seed.foldable_branch_id,
            focus_demo_id: seed.focus_demo_id,
            active_node: None,
            outline_focus: cx.focus_handle(),
            active_tag,
            context_menu: None,
            search_input,
            search: None,
            title_input,
            note_input,
            canvas_mode,
            layout,
            card_measurer,
            obstacle_routing_on: false,
            status_banner:
                "Drag a passage onto the canvas · Alt-drop on a card to merge · Double-click to edit."
                    .into(),
            initial_layout_pending: true,
            demo_state,
        }
    }

    fn suspend_drafts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(view) = self.research.get(&self.kind) {
            view.update(cx, |view, cx| view.suspend_draft(cx));
        } else {
            self.finish_title_edit(EditExitMode::Suspend, window, cx);
        }
    }

    fn switcher(&self, window: &Window, cx: &mut Context<Self>) -> gpui_kit::Div {
        let dark = self.kind == WorkspaceKind::Clusters && self.dark();
        let narrow = window.viewport_size().width < px(1040.);
        div()
            .flex_none()
            .h(px(42.))
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .bg(gpui_kit::rgb(if dark { 0x1b2030 } else { 0xffffff }))
            .border_b_1()
            .border_color(gpui_kit::rgba(0x8692ae38))
            .when(!narrow, |d| {
                d.child(
                    div()
                        .flex_none()
                        .text_size(px(14.))
                        .line_height(px(14.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(gpui_kit::rgb(if dark { 0xd5d9ff } else { 0x364273 }))
                        .child("Study Studio"),
                )
            })
            .child(
                segmented_track(dark)
                    .flex_none()
                    .children(WorkspaceKind::all().map(|kind| {
                        segmented_btn(kind.slug(), kind.label(), self.kind == kind, dark)
                            .h(px(26.))
                            .flex()
                            .items_center()
                            .px(px(8.))
                            .hover(|s| s.bg(gpui_kit::rgba(0x94a4dc36)))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if this.kind == kind {
                                    return;
                                }
                                this.suspend_drafts(window, cx);
                                this.context_menu = None;
                                this.chooser = None;
                                if this.search.is_some() {
                                    this.toggle_search(window, cx);
                                }
                                if kind != WorkspaceKind::Clusters {
                                    this.research.entry(kind).or_insert_with(|| {
                                        cx.new(|cx| Research::new(kind, window, cx))
                                    });
                                }
                                this.kind = kind;
                                cx.notify();
                            }))
                    })),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.))
                    .line_height(px(12.))
                    .text_color(gpui_kit::rgb(if dark { 0xa1adc2 } else { 0x687586 }))
                    .child(self.kind.subtitle()),
            )
            .when(self.kind == WorkspaceKind::Clusters, |bar| {
                bar.child(self.camera_strip(dark, cx)).child(
                    toolbar_btn("palette", if dark { "Light" } else { "Dark" }, false, dark)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.swap_palette(
                                if dark {
                                    StudyPreset::study_cards()
                                } else {
                                    StudyPreset::midnight_dark()
                                },
                                window,
                                cx,
                            )
                        })),
                )
            })
    }

    fn tag_matches(&self, tag: &str, cx: &App) -> Vec<NodeId> {
        self.store
            .read(cx)
            .graph()
            .nodes
            .iter()
            .filter(|(_, n)| n.data.tags.iter().any(|t| t == tag))
            .map(|(&id, _)| id)
            .collect()
    }

    fn toggle_tag_filter(&mut self, tag: String, window: &mut Window, cx: &mut Context<Self>) {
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

    fn rebuild_passage_index(&mut self, cx: &App) -> bool {
        let store = self.store.read(cx);
        let key = (store.document_key(), store.revisions());
        if key.1.is_some() && self.indexed_passages == key {
            return false;
        }
        self.occurrences = Occurrences::index(store.graph(), &self.passages);
        self.indexed_passages = key;
        true
    }

    fn on_canvas_event(
        &mut self,
        _canvas: &Entity<FlowCanvas<StudyStore>>,
        event: &FlowCanvasEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            FlowCanvasEvent::ContextMenu(req) => {
                self.finish_title_edit(EditExitMode::Suspend, window, cx);
                // Capture before the menu's own mouse-down replaces the native selection.
                let owned = self
                    .canvas
                    .update(cx, |canvas, cx| canvas.has_text_selection(window, cx));
                let text = if owned {
                    gpui_kit::base::TextSelection::selected_text(window, cx)
                } else {
                    String::new()
                };
                self.context_menu = req
                    .is_valid_for(self.store.read(cx))
                    .then_some((*req, text));
                cx.notify();
            }
            FlowCanvasEvent::Engine(
                CanvasEvent::EditRequested(node) | CanvasEvent::NodeDoubleClicked { node, .. },
            ) => {
                self.begin_title_edit(*node, window, cx);
            }
            FlowCanvasEvent::Engine(CanvasEvent::ViewportChanged { .. }) => cx.notify(),
            FlowCanvasEvent::GeometryMeasured => {
                let measured = self.canvas.read(cx).engine().view().measured_node_sizes();
                self.layout.borrow_mut().sizes = measured;
                if self.initial_layout_pending {
                    self.initial_layout_pending = false;
                    self.settle_initial_state(window, cx);
                }
            }
            FlowCanvasEvent::Engine(CanvasEvent::SelectionChanged {
                selection, origin, ..
            }) => {
                // GPUI delivers programmatic selection events after the reveal has finished.
                if *origin == jellyflow::ChangeOrigin::Programmatic
                    && self.reveal_selection.take().as_ref() == Some(selection)
                {
                    return;
                }
                // A later manual selection supersedes earlier reveal targets.
                for stop in self.returns.sidebar_mut() {
                    stop.activated_node = None;
                }
                self.active_node = selection.nodes.iter().next().copied();
                self.revealed.set(None);
                self.passage = None;
                cx.notify();
            }
            FlowCanvasEvent::Engine(
                CanvasEvent::NodeFoldToggled { .. } | CanvasEvent::FocusRootChanged { .. },
            ) => {
                self.refresh_fold_layout(window, cx);
                cx.notify();
            }
            FlowCanvasEvent::Engine(CanvasEvent::DropCommitted {
                preview,
                external_payload_id,
                ..
            }) => {
                if let DropIntent::MergeInto { target } = preview.intent {
                    self.canvas
                        .update(cx, |canvas, cx| canvas.select_node(Some(target), cx));
                    self.status_banner = "Merged cards and kept their citations and links.".into();
                } else if external_payload_id.is_some() {
                    self.status_banner = "Added a linked excerpt.".into();
                }
                cx.notify();
            }
            FlowCanvasEvent::GraphMutated => {
                self.rebuild_passage_index(cx);
                self.reconcile_selection_after_mutation(cx);
                cx.notify();
            }
            FlowCanvasEvent::MutationRejected(error) => {
                self.status_banner = format!("Could not update the canvas. {error}");
                cx.notify();
            }
            _ => {}
        }
    }

    fn settle_initial_state(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.store.read(cx).document().can_undo() && !self.store.read(cx).document().can_redo()
        {
            let mode = self.layout.borrow().mode;
            self.apply_mindmap_layout(mode, false, window, cx);
            self.store.update(cx, |s, src_cx| {
                s.document_mut().clear_history();
                src_cx.notify();
            });
            self.canvas.update(cx, |c, cx| c.sync_now(cx));
        }

        match self.demo_state {
            DemoState::Full | DemoState::Dark => {
                self.fit_layout(24., None, window, cx);
            }
            DemoState::Folded => {
                let branch = self.foldable_branch_id;
                self.canvas.update(cx, |c, cx| {
                    c.toggle_collapse(branch, window, cx);
                });
                self.fit_layout(24., None, window, cx);
                self.status_banner =
                    "Folded the layout notes and their summary. The reference link now points to the parent."
                        .into();
            }
            DemoState::Compact => {
                self.fit_layout(24., None, window, cx);
                self.canvas.update(cx, |c, cx| {
                    c.set_zoom(0.34, None, window, cx);
                });
                self.status_banner =
                    "Compact LOD (34% zoom): cards condense to clean headers while canonical measurements remain locked."
                        .into();
            }
            DemoState::Overview => {
                self.fit_layout(24., None, window, cx);
                self.canvas.update(cx, |c, cx| {
                    c.set_zoom(0.18, None, window, cx);
                });
                self.status_banner =
                    "Overview LOD (18% zoom): bird's-eye semantic blocks preserve spatial orientation."
                        .into();
            }
            DemoState::Focus => {
                let focus_root = self.focus_demo_id;
                self.canvas.update(cx, |c, cx| {
                    c.set_focus_root(Some(focus_root), true, window, cx);
                });
                self.status_banner =
                    "Focus Hoist mode: isolated one study branch cleanly without mutating the underlying document."
                        .into();
            }
        }
        cx.notify();
    }

    fn reconcile_selection_after_mutation(&mut self, cx: &mut Context<Self>) {
        let valid_active = {
            let store = self.store.read(cx);
            let canvas = self.canvas.read(cx);
            canvas
                .selection()
                .nodes
                .iter()
                .copied()
                .find(|id| store.graph().nodes.contains_key(id))
        };
        if self.active_node != valid_active {
            self.active_node = valid_active;
            self.canvas.update(cx, |c, cx| {
                c.select_node(valid_active, cx);
            });
        }
    }

    fn animate_canvas_from_snapshot(
        &mut self,
        before: &FxHashMap<NodeId, CanvasPoint>,
        cx: &mut Context<Self>,
    ) {
        self.canvas.update(cx, |canvas, cx| {
            let mut engine = canvas.engine_mut();
            engine.set_reduce_motion(cx.reduce_motion());
            engine.animate_layout_from(before, self.store.read(cx));
            cx.notify();
        });
    }

    fn refresh_fold_layout(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.canvas.update(cx, |canvas, cx| {
            canvas.sync_now(cx);
            let mut engine = canvas.engine_mut();
            engine.set_reduce_motion(cx.reduce_motion());
            let mode = self.layout.borrow().mode;
            if mode == ActiveLayout::ShoalDag {
                engine.clear_view_layout_overrides(None, false);
            } else if sync_fold_compaction(
                self.store.read(cx),
                &mut engine,
                &mode.policy(),
                &mut LayoutScratch::default(),
                true,
            )
            .unwrap_or(false)
            {
                if engine.needs_tick() {
                    window.request_animation_frame();
                }
                cx.notify();
            }
        });
    }

    fn clear_reveals(&mut self) {
        self.returns = RevealHistory::default();
        self.reveal_selection = None;
        self.revealed.set(None);
    }

    fn apply_mindmap_layout(
        &mut self,
        mode: ActiveLayout,
        animate: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.clear_reveals();
        self.layout.borrow_mut().mode = mode;
        self.canvas.update(cx, |canvas, cx| {
            let mut profile = self.canvas_mode.profile(&self.layout.borrow().preset.theme);
            profile.drop.orientation = mode.orientation();
            canvas.clear_view_layout_overrides(None, false, window, cx);
            canvas.set_profile(profile, cx);
        });
        let compute = |source: &StudyStore, _: &jellyflow::CanvasView| {
            self.layout
                .borrow()
                .layout_changes(source.graph(), None, None)
        };

        if animate {
            let result = self.canvas.update(cx, |canvas, cx| {
                canvas.apply_layout_animated_report(window, cx, compute)
            });
            match result {
                Ok(ApplyOutcome::Rejected(error)) => {
                    self.status_banner = format!("Could not lay out the branches. {error}")
                }
                Err(error) => {
                    self.status_banner = format!("Could not lay out the branches. {error}")
                }
                _ => {}
            }
        } else {
            let changes = {
                let canvas = self.canvas.read(cx);
                compute(self.store.read(cx), canvas.engine().view())
            };
            match changes {
                Ok(changes) if !changes.is_empty() => {
                    self.store.update(cx, |store, cx| {
                        if store
                            .document_mut()
                            .apply_changes(&changes)
                            .is_ok_and(|summary| summary.changed)
                        {
                            cx.notify();
                        }
                    });
                    self.canvas.update(cx, |canvas, cx| canvas.sync_now(cx));
                }
                Err(error) => {
                    self.status_banner = format!("Could not lay out the branches. {error}")
                }
                _ => {}
            }
        }
        self.refresh_fold_layout(window, cx);
        if animate {
            self.fit_layout(34.0, Some(ViewportTransition::FAST), window, cx);
        }
        cx.notify();
    }

    fn fit_layout(
        &self,
        padding: f32,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.canvas.update(cx, |canvas, cx| {
            canvas.fit_content_avoiding_panel(
                canvas.minimap_bounds(),
                padding,
                transition,
                window,
                cx,
            );
        });
    }

    fn toggle_obstacle_routing(&mut self, cx: &mut Context<Self>) {
        let next_state = !self.obstacle_routing_on;
        let live_ref_edges: Vec<EdgeId> = self
            .store
            .read(cx)
            .graph()
            .edges
            .iter()
            .filter(|(_, e)| e.kind == EdgeKind::Reference)
            .map(|(&id, _)| id)
            .collect();

        if live_ref_edges.is_empty() {
            self.obstacle_routing_on = next_state;
            self.status_banner = "No active Reference cross-links to reroute.".into();
            cx.notify();
            return;
        }

        let changes = if next_state {
            let c = self.canvas.read(cx);
            let store = self.store.read(cx);
            let geometry = LayoutGeometry::from_view(store.graph(), c.engine().view());
            let request = EdgeRouteRequest::new(live_ref_edges)
                .with_geometry(geometry)
                .with_separation(18.0);
            match route_edges(store, &request) {
                Ok(result) => result.into_changes(),
                Err(error) => {
                    self.status_banner = format!("Could not route Reference links. {error}");
                    cx.notify();
                    return;
                }
            }
        } else {
            live_ref_edges
                .iter()
                .map(|&edge| GraphChange::SetEdgeRoute {
                    edge,
                    route: EdgeRoute::Bezier { curvature: 0.35 },
                    waypoints: Some(Vec::new()),
                })
                .collect()
        };

        if changes.is_empty() {
            self.status_banner = "No route changes produced for Reference cross-links.".into();
            cx.notify();
            return;
        }

        let applied = self.store.update(cx, |s, src_cx| {
            let ok = s.document_mut().apply_changes(&changes).is_ok();
            if ok {
                src_cx.notify();
            }
            ok
        });
        if applied {
            self.obstacle_routing_on = next_state;
            self.canvas.update(cx, |c, cx| c.sync_now(cx));
            self.status_banner = if next_state {
                "Shoal obstacle-avoiding orthogonal routing active for conceptual cross-links."
                    .into()
            } else {
                "Switched cross-links back to smooth Bézier curves.".into()
            };
        } else {
            self.status_banner = "Failed to update Reference edge routing.".into();
        }
        cx.notify();
    }

    fn set_canvas_mode(&mut self, mode: CanvasMode, cx: &mut Context<Self>) {
        if self.canvas_mode == mode {
            return;
        }
        self.canvas_mode = mode;
        self.canvas.update(cx, |canvas, cx| {
            let mut profile = mode.profile(&self.layout.borrow().preset.theme);
            profile.drop.orientation = self.layout.borrow().mode.orientation();
            canvas.set_profile(profile, cx);
        });
        self.status_banner = match mode {
            CanvasMode::SpatialHypertext => {
                "Place cards freely or use a side badge to attach a branch."
            }
            CanvasMode::Mindmap => {
                "Drop on an edge to attach or reorder. Alt-drop on a center to merge."
            }
        }
        .into();
        cx.notify();
    }

    fn dark(&self) -> bool {
        self.layout.borrow().preset.theme.palette.surface.dark
    }

    fn switch_preset(
        &mut self,
        preset: &'static StudyPreset,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.layout.borrow().preset.theme.skeleton == preset.theme.skeleton {
            {
                let mut layout = self.layout.borrow_mut();
                layout.preset.slug = preset.slug;
                layout.preset.label = preset.label;
            }
            self.swap_palette(preset, window, cx);
            return;
        }
        self.finish_title_edit(EditExitMode::Suspend, window, cx);
        let mode = {
            let store = self.store.read(cx);
            let mut layout = self.layout.borrow_mut();
            layout.set_preset(preset);
            layout.sizes.clear();
            // Predict the new wrapping before the next resting Full pass measures it.
            for node in store
                .graph()
                .nodes
                .values()
                .filter(|node| !node.is_container)
            {
                let style = node_style(store, &preset.theme, node.id);
                layout
                    .sizes
                    .insert(node.id, self.card_measurer.measure(node, style));
            }
            layout.mode
        };
        self.canvas.update(cx, |canvas, cx| {
            canvas.set_appearance(preset.appearance(), cx);
            let profile = self.canvas_mode.measurement_profile(&preset.theme);
            canvas.reset_profile_preserving_view(profile, cx);
            let store = self.store.read(cx);
            let size = canvas.viewport_size();
            let mut engine = canvas.engine_mut();
            let mount = engine.begin_frame(store, size);
            let layout = self.layout.borrow();
            let measured = layout.sizes.iter().map(|(&id, &size)| {
                jellyflow::NodeMeasurement::new(id, size, jellyflow::PortMeasurement::Unreported)
            });
            engine.finish_frame(store, mount, measured);
        });
        let modifier = if cfg!(target_os = "macos") {
            "Cmd"
        } else {
            "Ctrl"
        };
        self.status_banner = format!(
            "{} · {modifier}+Shift+S Add Summary · {modifier}+Shift+B Subtree Connector",
            preset.label
        );
        self.apply_mindmap_layout(mode, true, window, cx);
    }

    fn swap_palette(&mut self, preset: &StudyPreset, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_title_edit(EditExitMode::Suspend, window, cx);
        self.layout.borrow_mut().swap_palette(preset);
        self.canvas.update(cx, |canvas, cx| {
            canvas.update_appearance(
                |appearance| appearance.theme = preset.appearance().theme,
                cx,
            )
        });
        cx.notify();
    }

    fn cycle_grid(&mut self, cx: &mut Context<Self>) {
        self.canvas.update(cx, |c, cx| {
            let next = match c.appearance().grid {
                GridStyle::Dots => GridStyle::Lines,
                GridStyle::Lines => GridStyle::Cross,
                GridStyle::Cross => GridStyle::None,
                _ => GridStyle::Dots,
            };
            c.set_grid_style(next, cx);
        });
        cx.notify();
    }

    fn show_passage(&mut self, ix: Option<usize>) {
        self.passage = ix;
        if let Some(ix) = ix {
            self.reader_scroll.scroll_to_item(ix);
        }
    }

    fn activate_card(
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

    fn reveal(
        &mut self,
        node: NodeId,
        passage: Option<usize>,
        activate: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let restore = self.canvas.update(cx, |canvas, cx| {
            canvas.sync_now(cx);
            let mode = self.layout.borrow().mode;
            reveal_with_layout(
                self.store.read(cx),
                &mut canvas.engine_mut(),
                &mode.policy(),
                node,
                RevealOptions::default().with_allow_exit_focus_root(true),
                |engine| {
                    if mode == ActiveLayout::ShoalDag {
                        engine.clear_view_layout_overrides(None, false);
                    }
                },
            )
        });
        if let Some(restore) = restore {
            self.returns.push(
                restore,
                ReaderState {
                    previous_passage_id: self.passage,
                    previous_reveal: self.revealed.replace(Some(node)),
                    previous_active_node: self.active_node,
                    activated_node: activate.then_some(node),
                },
            );
            self.show_passage(
                passage.or_else(|| self.occurrences.passages.get(&node)?.first().copied()),
            );
            self.chooser = None;
            self.status_banner = format!(
                "{}  ·  Esc to return",
                self.store.read(cx).graph().nodes[&node].data.title
            );
            cx.notify();
            return true;
        }
        false
    }

    fn return_from_reveal(&mut self, cx: &mut Context<Self>) -> bool {
        if self.returns.is_empty() {
            return false;
        }
        let restored = self.canvas.update(cx, |canvas, cx| {
            canvas.sync_now(cx);
            let store = self.store.read(cx);
            let mut engine = canvas.engine_mut();
            let before = engine.view().selection().clone();
            let mode = self.layout.borrow().mode;
            let state = self.returns.restore(store, &mut engine, &mode.policy())?;
            if mode == ActiveLayout::ShoalDag {
                engine.clear_view_layout_overrides(None, false);
            }
            self.active_node = state.restore_visible_selection(&mut engine, store, before);
            Some(state)
        });
        let Some(state) = restored else { return false };
        self.revealed.set(state.previous_reveal);
        self.show_passage(state.previous_passage_id);
        self.status_banner = "Returned to previous view.".into();
        cx.notify();
        true
    }

    fn view_excerpt(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        match self.occurrences.cards.get(&ix) {
            Some(ids) if ids.len() == 1 => {
                self.activate_card(*ids.first().unwrap(), Some(ix), window, cx);
            }
            Some(_) => {
                self.chooser = (self.chooser != Some(ix)).then_some(ix);
                cx.notify();
            }
            None => {
                self.show_passage(Some(ix));
                cx.notify();
            }
        }
    }

    fn placements(&self, ix: usize, cx: &mut Context<Self>) -> gpui_kit::Div {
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
    }

    fn camera_strip(&self, dark: bool, cx: &mut Context<Self>) -> gpui_kit::Div {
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
    fn render_toolbar(&self, _window: &mut Window, cx: &mut Context<Self>) -> gpui_kit::Div {
        let dark = self.dark();
        let canvas = self.canvas.read(cx);
        let tool_mode = canvas.engine().tool_mode();
        let focus_root = canvas.engine().view().focus_root();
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
                        toolbar_btn("route-obstacles", "Ortho", self.obstacle_routing_on, dark)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_obstacle_routing(cx);
                            })),
                    )
                    .child(
                        toolbar_btn("action-fold", "Fold", false, dark).on_click(cx.listener(
                            |this, _, window, cx| {
                                let target = this.active_node.unwrap_or(this.foldable_branch_id);
                                this.canvas.update(cx, |c, cx| {
                                    c.toggle_collapse(target, window, cx);
                                });
                                cx.notify();
                            },
                        )),
                    )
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

    fn render_reader_pane(&self, _window: &mut Window, cx: &mut Context<Self>) -> gpui_kit::Div {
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

    fn collector_controls(&self, ink: Hsla, cx: &mut Context<Self>) -> gpui_kit::Div {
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

    fn reader_item(
        &self,
        ix: usize,
        sheet_bg: Hsla,
        muted: Hsla,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Stateful<gpui_kit::Div> {
        let passage = &self.passages[ix];
        let dark = self.dark();
        let linked = self.occurrences.cards.get(&ix).map(|ids| ids.len());
        let is_active = self.passage.map_or_else(
            || {
                self.active_node
                    .and_then(|id| self.occurrences.passages.get(&id))
                    .is_some_and(|ids| ids.contains(&ix))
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

    fn render_outline_pane(&self, _window: &mut Window, cx: &mut Context<Self>) -> gpui_kit::Div {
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
        let visible_outline_count = outline
            .iter()
            .filter(|row| {
                self.store
                    .read(cx)
                    .graph()
                    .nodes
                    .get(&row.node)
                    .is_some_and(|n| !n.is_container)
            })
            .count();

        // Build hierarchical outline rows that expand spatial cluster containers cleanly.
        let outline_rows = {
            let store = self.store.read(cx);
            let graph = store.graph();
            let mut rows = Vec::new();
            let mut visited = FxHashSet::default();
            let mut grouped = FxHashMap::default();
            for member in graph.nodes.values() {
                if let Some(owner) = member.container {
                    grouped
                        .entry(owner)
                        .or_insert_with(Vec::new)
                        .push((member.sibling_order, member.id));
                }
            }
            for row in &outline {
                let Some(node) = graph.nodes.get(&row.node) else {
                    continue;
                };
                if node.container.is_some() && node.hierarchy_parent().is_none() {
                    // Container members are grouped directly beneath their owning cluster frame.
                    continue;
                }
                if !visited.insert(row.node) {
                    continue;
                }
                rows.push((
                    row.node,
                    row.depth,
                    row.has_children || node.is_container,
                    row.collapsed,
                    row.collapsed_descendant_count,
                    node.is_container,
                ));
                if node.is_container && !row.collapsed {
                    let mut members = grouped.remove(&row.node).unwrap_or_default();
                    members.sort_unstable();
                    for (_, member_id) in members {
                        if visited.insert(member_id) {
                            rows.push((member_id, row.depth + 1, false, false, 0, false));
                        }
                    }
                }
            }
            rows
        };
        let active_summary = {
            let store = self.store.read(cx);
            let target = self
                .active_node
                .or_else(|| selected_nodes.iter().next().copied())
                .unwrap_or(self.root_id);
            store.graph().nodes.get(&target).map(|n| {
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
                    .children(outline_rows.into_iter().enumerate().filter_map(
                        |(
                            ix,
                            (node_id, depth, has_children, collapsed, folded_count, is_cluster),
                        )| {
                            let store = self.store.read(cx);
                            let node = store.graph().nodes.get(&node_id)?;
                            let card_title = node.data.title.clone();
                            let theme = &self.layout.borrow().preset.theme;
                            let accent = if is_cluster
                                || theme.skeleton.branch.color_mode
                                    == jellyflow_mindmap::BranchColorMode::ByDepth
                            {
                                node.data.accent.stripe(dark)
                            } else {
                                color(node_style(store, theme, node_id).accent)
                            };
                            let is_selected = selected_nodes.contains(&node_id);
                            let revealed = !is_selected && self.revealed.get() == Some(node_id);
                            let indent = (depth as f32 * 12.0).min(60.0);

                            Some(
                                div()
                                    .id(("outline-row", ix))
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
                                            .w(px(11.0))
                                            .text_size(px(9.5))
                                            .text_color(muted)
                                            .when(has_children, |d| {
                                                d.on_click(cx.listener(
                                                    move |this, _, window, cx| {
                                                        cx.stop_propagation();
                                                        this.canvas.update(cx, |c, cx| {
                                                            c.toggle_collapse(node_id, window, cx);
                                                        });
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
                        },
                    )),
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

    fn render_status_bar(&self, cx: &mut Context<Self>) -> gpui_kit::Div {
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

impl Render for StudyCanvasWorkspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // A drag released outside the canvas never reaches the drop handler.
        if !cx.has_active_drag() {
            self.pending_drag.borrow_mut().take();
        }
        let shell = div()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .font_features(tabular())
            .child(self.switcher(window, cx));
        if let Some(view) = self.research.get(&self.kind) {
            return shell.child(div().flex_1().min_h_0().child(view.clone()));
        }
        let toolbar = self.render_toolbar(window, cx);
        let reader = self.render_reader_pane(window, cx);
        let outline = self.render_outline_pane(window, cx);
        let status = self.render_status_bar(cx);
        let offscreen = self.canvas.read(cx).is_content_offscreen();
        let dark = self.dark();

        shell
            .on_modifiers_changed(cx.listener(
                |this, event: &gpui_kit::ModifiersChangedEvent, window, cx| {
                    this.canvas.update(cx, |canvas, cx| {
                        canvas.sync_modifiers(event.modifiers, window, cx);
                    });
                },
            ))
            .child(toolbar)
            .child(
                div().flex_1().min_h_0().w_full().child(
                    h_resizable("study-split-workspace")
                        .child(
                            resizable_panel()
                                .size(px(286.0))
                                .size_range(px(220.0)..px(460.0))
                                .child(reader),
                        )
                        .child(
                            resizable_panel().child(
                                div()
                                    .size_full()
                                    .relative()
                                    .overflow_hidden()
                                    .child(self.canvas.clone())
                                    .when(offscreen, |pane| {
                                        pane.child(
                                            div().absolute().bottom(px(16.0)).left(px(16.0)).child(
                                                toolbar_btn(
                                                    "back-to-content",
                                                    "Back to Content",
                                                    true,
                                                    dark,
                                                )
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.fit_layout(
                                                        28.,
                                                        Some(ViewportTransition::FAST),
                                                        window,
                                                        cx,
                                                    );
                                                    cx.notify();
                                                })),
                                            ),
                                        )
                                    })
                                    .when_some(self.search.as_ref(), |pane, search| {
                                        pane.child(self.render_search(search, cx))
                                    })
                                    .when_some(self.context_menu.as_ref(), |pane, (req, _)| {
                                        pane.child(self.render_context_menu(*req, cx))
                                    }),
                            ),
                        )
                        .child(
                            resizable_panel()
                                .size(px(212.0))
                                .size_range(px(176.0)..px(360.0))
                                .child(outline),
                        ),
                ),
            )
            .child(status)
    }
}

fn segmented_track(dark: bool) -> gpui_kit::Div {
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

fn segmented_btn(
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

fn toolbar_btn(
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::apply_geometry_changes;
    use jellyflow::{
        BranchSide, CanvasSize, CommitError, DropCommitOutcome, DropRequest, ViewEdgeId,
    };
    use jellyflow::{
        CanvasEffects, CanvasEngine, CanvasInput, ChangeBatch, DropPreview, Edge, EdgeAnchor,
        EdgeMarkerKind, GraphCommandTarget, HandlePosition, InputContext, ModifiersState,
        PointerButton, PointerSample, Port, PortDirection, Selection, SelectionMode, ViewPoint,
        ViewSize,
    };

    #[test]
    fn search_matches_title_excerpt_note_and_tags() {
        let mut graph = Graph::new();
        let card = graph.add_node(Node::new(
            "study.card",
            CanvasPoint::default(),
            StudyCard::excerpt_card(
                "Reading Strategy",
                "Spaced repetition",
                "Keep a synthesis note",
                "p. 1",
                "passage-1",
                AccentColor::Indigo,
                &["Recall"],
            ),
        ));
        graph.add_node(Node::new(
            "study.card",
            CanvasPoint::default(),
            StudyCard::topic("Another topic", "", AccentColor::Teal),
        ));

        for query in [
            " READING ",
            "repetition",
            "synthesis",
            "#recall",
            "reading recall",
        ] {
            assert_eq!(chrome::search_cards(&graph, query), vec![card], "{query}");
        }
        assert!(chrome::search_cards(&graph, "reading missing").is_empty());
        assert!(chrome::search_cards(&graph, "  ").is_empty());
    }

    #[test]
    fn rename_and_card_flags_are_undoable_without_changing_other_cards() {
        let mut seed = build_initial_study_workspace();
        let card = seed.root_id;
        let other = seed.foldable_branch_id;
        let previous_title = seed.store.graph().nodes[&card].data.title.clone();
        let note = seed.store.graph().nodes[&card].data.note.clone();
        let layout = StudyLayout::new(card);
        assert!(
            chrome::edit_card(
                &mut seed.store,
                card,
                Some("   "),
                Some(&note),
                &layout,
                estimated_size
            )
            .unwrap()
            .is_none()
        );
        assert!(!seed.store.document().can_undo());

        assert!(
            chrome::edit_card(
                &mut seed.store,
                card,
                Some("  Close reading  "),
                Some(&note),
                &layout,
                estimated_size
            )
            .unwrap()
            .is_some()
        );
        seed.store
            .document_mut()
            .set_nodes_muted([card], true)
            .unwrap();
        seed.store
            .document_mut()
            .set_nodes_locked([card], true)
            .unwrap();
        let graph = seed.store.graph();
        assert_eq!(graph.nodes[&card].data.title, "Close reading");
        assert!(graph.nodes[&card].muted);
        assert_eq!(graph.nodes[&card].draggable, Some(false));
        assert!(!graph.nodes[&other].muted);
        assert_ne!(graph.nodes[&other].draggable, Some(false));

        assert!(seed.store.undo());
        assert!(seed.store.graph().nodes[&card].muted);
        assert_ne!(seed.store.graph().nodes[&card].draggable, Some(false));
        assert!(seed.store.undo());
        assert!(!seed.store.graph().nodes[&card].muted);
        assert!(seed.store.undo());
        assert_eq!(seed.store.graph().nodes[&card].data.title, previous_title);
        assert!(!seed.store.document().can_undo());
    }

    #[test]
    fn splicing_a_branch_preserves_order_and_rewires_in_one_undo() {
        let mut seed = build_initial_study_workspace();
        let original = seed.store.graph().clone();
        let child = &original.nodes[&seed.foldable_branch_id];
        let middle = seed
            .store
            .document_mut()
            .transaction(|tx| {
                chrome::insert_topic_on_link(
                    tx,
                    ViewEdgeId::Structural(child.id),
                    CanvasPoint::default(),
                )
            })
            .unwrap()
            .0;
        let graph = seed.store.graph();
        assert_eq!(graph.nodes[&middle].branch_parent, child.branch_parent);
        assert_eq!(graph.nodes[&middle].sibling_order, child.sibling_order);
        assert_eq!(graph.nodes[&middle].branch_side, child.branch_side);
        assert_eq!(graph.nodes[&child.id].branch_parent, Some(middle));
        assert_eq!(graph.edges, original.edges);
        assert!(seed.store.undo());
        assert_eq!(seed.store.graph().nodes, original.nodes);
        assert_eq!(seed.store.graph().edges, original.edges);
        assert!(!seed.store.document().can_undo());
    }

    fn card(title: &str, x: f32, y: f32) -> Node<StudyCard> {
        Node::new(
            "study.card",
            CanvasPoint::new(x, y),
            StudyCard::topic(title, "", AccentColor::Indigo),
        )
        .with_sizing(jellyflow::NodeSizing::fixed(120.0, 80.0))
    }

    #[test]
    fn study_store_forwards_instance_and_clipboard_commands() {
        use jellyflow::{GraphSource, PasteOutcome};
        let mut graph = Graph::new();
        let id = graph.add_node(card("Source", 0., 0.));
        let ported = graph.add_node(card("Ported", 0., 200.));
        graph.add_port(Port::new(ported, "out", PortDirection::Out));
        let mut store = StudyStore::new(graph);
        assert!(store.instance_id().is_some());
        assert_eq!(store.instance_id(), store.document().instance_id());
        assert_eq!(store.document_key(), store.document().document_key());
        assert_eq!(
            store.index_capabilities(),
            store.document().index_capabilities()
        );
        let mut owners = Vec::new();
        store.for_each_port(&mut |port| owners.push(port.node));
        assert_eq!(owners, [ported]);
        assert!(!store.has_graph_clipboard());
        assert!(store.copy_selection(&[id]));
        assert!(store.has_graph_clipboard());
        let offset = CanvasPoint::new(150., 0.);
        let PasteOutcome::Inserted { nodes, .. } = store.paste_clipboard(offset) else {
            panic!("expected a pasted card");
        };
        assert!(store.paste_is_insert_only());
        assert!(!store.pasted_nodes_have_ports(&nodes));
        let pasted = nodes[0];
        let batch = ChangeBatch::new(vec![GraphChange::Delete {
            nodes,
            edges: vec![],
        }]);
        assert!(matches!(
            store.cut_selection(&batch),
            ApplyOutcome::Applied(_)
        ));
        assert!(!store.graph().nodes.contains_key(&pasted));
        assert!(store.has_graph_clipboard());
        let PasteOutcome::Inserted { nodes, .. } = store.duplicate_selection_outcome(&[id], offset)
        else {
            panic!("expected a duplicate");
        };
        assert_eq!(store.graph().nodes[&nodes[0]].data.title, "Source");
        assert!(store.copy_selection(&[ported]));
        let PasteOutcome::Inserted { nodes, .. } = store.paste_clipboard(offset) else {
            panic!("expected a pasted ported card");
        };
        assert!(store.pasted_nodes_have_ports(&nodes));
    }

    #[test]
    fn reader_return_restores_authored_edge_and_structural_branch() {
        let mut graph = Graph::new();
        let root = graph.add_node(card("Root", 30., 100.));
        let child = graph.add_node(card("Child", 260., 100.).with_branch_parent(root, 0));
        let target = graph.add_node(card("Excerpt", 1100., 100.));
        let edge = graph.add_edge(Edge::reference(child, target));
        let store = StudyStore::new(graph);
        let mut engine = CanvasEngine::new(jellyflow::CanvasProfile::mindmap_derived());
        let mut previous = Selection::default();
        previous.edges.insert(edge);
        previous.structural_branches.insert(child);
        engine.set_selection(&store, previous.clone());
        assert_eq!(engine.view().selection(), &previous);
        let plan = engine
            .plan_reveal(
                &store,
                jellyflow::RevealTarget::Node(target),
                ViewSize::new(600., 400.),
                RevealOptions::default().with_restore_selection(true),
            )
            .unwrap();
        engine.apply_reveal(&store, &plan, None);
        let state = ReaderState {
            activated_node: Some(target),
            ..Default::default()
        };
        engine.select_node(&store, Some(target));
        let before = engine.view().selection().clone();
        engine.restore_reveal(&store, &plan.restore, None);
        assert_eq!(
            state.restore_visible_selection(&mut engine, &store, before.clone()),
            None
        );
        assert_eq!(engine.view().selection(), &previous);
        engine.set_focus_root(&store, Some(root));
        state.restore_visible_selection(&mut engine, &store, before);
        assert!(engine.view().selection().edges.is_empty());
    }

    fn estimated_size(node: &Node<StudyCard>) -> CanvasSize {
        node.sizing.resolve(None, CanvasSize::new(256.0, 160.0))
    }

    fn drag_with_study_handler(
        engine: &mut CanvasEngine,
        store: &mut StudyStore,
        layout: &StudyLayout,
        start: ViewPoint,
        end: ViewPoint,
        alt: bool,
    ) -> CanvasEffects {
        let size = ViewSize::new(960.0, 700.0);
        let sample = |point, time, alt| {
            PointerSample::new(
                point,
                PointerButton::Left,
                ModifiersState::new(false, alt, false, false, false),
                size,
                time,
                1,
            )
        };
        let context = InputContext::default();
        let frame = engine.begin_frame(store, size);
        engine.finish_frame(store, frame, []);
        engine.dispatch(
            store,
            CanvasInput::PointerDown(sample(start, 0.0, false)),
            context,
        );
        engine.dispatch(
            store,
            CanvasInput::PointerMove(sample(end, 0.1, alt)),
            context,
        );
        engine.dispatch_with_drop_handler(
            store,
            CanvasInput::PointerUp(sample(end, 0.2, alt)),
            context,
            |source, request| source.handle_drop(request, layout, None, estimated_size),
        )
    }

    #[test]
    fn clusters_escape_cancels_drag_before_returning() {
        let mut graph = Graph::new();
        let node = graph.add_node(card("Drag", 900., 120.));
        let mut store = StudyStore::new(graph);
        let profile = CanvasMode::Mindmap.profile(&StudyPreset::study_cards().theme);
        crate::workspaces::assert_drag_before_return(&mut store, profile, node, false);
        assert!(!store.document().can_undo());
        assert!(!crate::workspaces::can_restore(false, true, || false));
        assert!(!crate::workspaces::can_restore(true, true, || false));
    }

    #[test]
    fn outline_activation_targets_only_the_clicked_row_and_restores_selection() {
        use jellyflow::{KeySample, LogicalKey, RevealTarget};
        use jellyflow_mindmap::{FocusScope, MindmapKeyIntent, resolve_mindmap_key};
        let mut graph = Graph::new();
        let a = graph.add_node(card("A", 80., 120.));
        let b = graph.add_node(card("B", 900., 120.));
        let mut store = StudyStore::new(graph);
        let mut engine =
            CanvasEngine::new(CanvasMode::Mindmap.profile(&StudyPreset::study_cards().theme));
        engine.select_node(&store, Some(a));
        let active = Some(b);
        let plan = engine
            .plan_reveal(
                &store,
                RevealTarget::Node(b),
                ViewSize::new(600., 400.),
                RevealOptions::default().with_restore_selection(true),
            )
            .unwrap();
        engine.apply_reveal(&store, &plan, None);
        assert_eq!(engine.view().selection().nodes, [a].into());
        let state = ReaderState {
            activated_node: Some(b),
            previous_active_node: Some(a),
            ..Default::default()
        };
        engine.select_node(&store, active);
        assert_eq!(active, Some(b));
        let screen = ViewSize::new(600., 400.);
        let mount = engine.begin_frame(&store, screen);
        engine.finish_frame(&store, mount, []);
        let at = engine
            .viewport()
            .screen_point_for_canvas(
                engine
                    .view()
                    .node_rect(&store, b)
                    .unwrap()
                    .center()
                    .unwrap(),
            )
            .unwrap();
        let sample = PointerSample::new(at, PointerButton::Left, Default::default(), screen, 0., 1);
        let mut text = InputContext::default();
        text.over_selectable_text = true;
        assert_eq!(
            engine
                .dispatch(&mut store, CanvasInput::PointerMove(sample), text)
                .cursor,
            jellyflow::CursorHint::Text
        );
        let press = engine.dispatch(&mut store, CanvasInput::PointerDown(sample), text);
        assert!(!press.consumed && !press.suppress_text_selection);
        assert!(!engine.has_active_gesture());
        let selection = engine.view().selection();
        assert_eq!(selection.nodes, [b].into());
        assert_eq!(outline_target(Some(a), selection), None);
        for (key, intent) in [
            (LogicalKey::F2, MindmapKeyIntent::Edit),
            (LogicalKey::Delete, MindmapKeyIntent::Delete),
        ] {
            assert_eq!(
                resolve_mindmap_key(
                    FocusScope::OutlineRow,
                    KeySample::new(key, Default::default())
                ),
                Some(intent)
            );
            assert_eq!(outline_target(active, selection), Some(b));
        }
        let replaced = StudyStore::new(store.graph().clone());
        assert!(plan.restore.pruned_previous_selection(&replaced).is_none());
        assert_eq!(
            plan.restore
                .pruned_previous_selection(&store)
                .unwrap()
                .nodes,
            [a].into()
        );
        let before = selection.clone();
        engine.restore_reveal(&store, &plan.restore, None);
        assert_eq!(
            state.restore_visible_selection(&mut engine, &store, before),
            Some(a)
        );
        assert_eq!(engine.view().selection().nodes, [a].into());
        engine.select_node(&store, Some(b));
        let mut context = InputContext::default();
        context.has_keyboard_focus = true;
        engine.dispatch(
            &mut store,
            CanvasInput::Key(KeySample::new(LogicalKey::Delete, Default::default())),
            context,
        );
        assert!(store.card(a).is_ok());
        assert!(store.card(b).is_err());
        let before = engine.view().selection().clone();
        engine.restore_reveal(&store, &plan.restore, None);
        assert_eq!(
            state.restore_visible_selection(&mut engine, &store, before),
            None
        );
    }

    #[test]
    fn temporary_reveal_reflows_and_reframes_then_restores_fold_compaction() {
        let mut graph = Graph::new();
        let root = graph.add_node(card("Root", 100., 400.));
        let branch = graph.add_node(card("Branch", 0., 0.).with_branch_parent(root, 0));
        let sibling = graph.add_node(card("Sibling", 0., 0.).with_branch_parent(root, 1));
        let neighbor = graph.add_node(card("Neighbor", 0., 0.).with_branch_parent(sibling, 0));
        let mut target = branch;
        for i in 0..5 {
            target = graph.add_node(card("Leaf", 0., 0.).with_branch_parent(branch, i));
        }
        let mut layout = StudyLayout::new(root);
        layout.mode = ActiveLayout::Right;
        let changes = layout.layout_changes(&graph, None, None).unwrap();
        apply_geometry_changes(&mut graph, changes);
        let store = StudyStore::new(graph);
        let mut engine = CanvasEngine::new(CanvasMode::Mindmap.profile(&layout.preset.theme));
        let size = ViewSize::new(460., 330.);
        let check_bounds = |engine: &CanvasEngine| {
            let visible: Vec<_> = store
                .graph()
                .nodes
                .keys()
                .copied()
                .filter(|&id| engine.view().is_node_effectively_visible(id))
                .map(|id| engine.view().node_rect(&store, id).unwrap())
                .collect();
            for (i, rect) in visible.iter().enumerate() {
                for other in &visible[..i] {
                    assert!(!rect.intersects(*other), "{rect:?} overlaps {other:?}");
                }
            }
        };
        assert!(engine.set_view_collapsed(&store, branch, Some(true)));
        let policy = layout.mode.policy();
        let mut scratch = LayoutScratch::default();
        let frame = engine.begin_frame(&store, size);
        engine.finish_frame(&store, frame, []);
        assert!(sync_fold_compaction(&store, &mut engine, &policy, &mut scratch, false).unwrap());
        let compact = engine.view().view_layout_overrides().clone();
        assert!(!compact.is_empty());
        assert_ne!(compact[&root][&sibling], store.card(sibling).unwrap().pos);
        let options = RevealOptions::default().with_allow_exit_focus_root(true);
        let initial = engine
            .plan_reveal(
                &store,
                jellyflow::RevealTarget::Node(sibling),
                size,
                options,
            )
            .unwrap();
        engine.apply_reveal(&store, &initial, None);
        let before = engine.viewport();
        check_bounds(&engine);
        let (plan, _) = jellyflow_mindmap::reveal_node_compacted(
            &store,
            &mut engine,
            &policy,
            &mut scratch,
            target,
            options,
            None,
        )
        .unwrap()
        .unwrap();
        assert_eq!(plan.unfolded_ancestors, [branch]);
        let rect = |id| engine.view().node_rect(&store, id).unwrap();
        assert!(!rect(neighbor).intersects(rect(target)));
        assert!(!engine.view().is_collapsed(branch));
        assert!(engine.view().is_node_effectively_visible(target));
        assert!(engine.view().view_layout_overrides().is_empty());
        check_bounds(&engine);
        let safe = engine
            .safe_viewport_rect(size)
            .to_canvas_rect(engine.viewport())
            .unwrap();
        assert!(safe.contains_rect(engine.view().node_rect(&store, target).unwrap()));
        let mut returns = jellyflow_mindmap::RevealReturnStack::default();
        returns.push(plan.restore);
        returns
            .pop_and_restore(&store, &mut engine, &policy, &mut scratch, None)
            .unwrap()
            .unwrap();
        assert!(engine.view().is_collapsed(branch));
        assert!(!engine.view().is_node_effectively_visible(target));
        assert_eq!(engine.view().view_layout_overrides(), &compact);
        assert_eq!(engine.viewport(), before);
        check_bounds(&engine);
        assert!(!store.document().can_undo());
    }

    #[test]
    fn engine_merge_keeps_multiple_titles_text_provenance_and_reference_edges() {
        let mut graph = Graph::new();
        let mut target_card = card("Target", 500.0, 120.0);
        target_card.data = StudyCard::excerpt_card(
            "Target",
            "Initial quote",
            "Prior study",
            "p. 1",
            "passage-1",
            AccentColor::Indigo,
            &["Recall"],
        );
        let target = graph.add_node(target_card);
        let title_only = graph.add_node(card("Title with no note", 80.0, 100.0));
        let mut excerpt = card("Second excerpt", 85.0, 280.0);
        excerpt.data = StudyCard::excerpt_card(
            "Second excerpt",
            "Source quote",
            "Source note",
            "p. 2",
            "passage-1",
            AccentColor::Teal,
            &["Recall", "Synthesis"],
        );
        let excerpt = graph.add_node(excerpt);
        let child = graph.add_node(card("Child", 270.0, 288.0).with_branch_parent(title_only, 10));
        let other = graph.add_node(card("Other", 748.0, 324.0));
        let port = graph.add_port(Port::new(title_only, "reference", PortDirection::Out));
        let mut outgoing = Edge::reference(title_only, other);
        outgoing.label = Some("supports".into());
        outgoing.source_anchor = EdgeAnchor::Port(port);
        outgoing.target_anchor = EdgeAnchor::side(HandlePosition::Bottom);
        outgoing.route = EdgeRoute::Polyline;
        outgoing.waypoints = vec![CanvasPoint::new(400.0, 345.0)];
        outgoing.target_marker = EdgeMarkerKind::Diamond;
        let outgoing = graph.add_edge(outgoing);
        let incoming = graph.add_edge(Edge::reference(other, excerpt));
        let between = graph.add_edge(Edge::reference(excerpt, title_only));
        let unchanged = graph.add_edge(Edge::reference(other, target));

        let original = graph.clone();
        let mut store = StudyStore::new(graph);
        let layout = StudyLayout::new(target);
        let mut engine =
            CanvasEngine::new(CanvasMode::Mindmap.profile(&StudyPreset::study_cards().theme));
        let mut selection = Selection::default();
        selection.select_node(title_only, SelectionMode::Replace);
        selection.select_node(excerpt, SelectionMode::Add);
        engine.set_selection(&store, selection);
        let effects = drag_with_study_handler(
            &mut engine,
            &mut store,
            &layout,
            ViewPoint::new(138.0, 138.0),
            ViewPoint::new(560.0, 160.0),
            true,
        );
        assert!(matches!(
            effects.apply_outcome,
            Some(ApplyOutcome::Applied(_))
        ));
        assert_eq!(effects.events.iter().filter(|event| matches!(event, CanvasEvent::DropCommitted { preview, drag_roots, .. }
            if matches!(preview.intent, DropIntent::MergeInto { target: id } if id == target)
                && drag_roots.len() == 2 && drag_roots.contains(&title_only) && drag_roots.contains(&excerpt))).count(), 1);

        let merged = store.graph().clone();
        let target_data = &merged.nodes[&target].data;
        assert_eq!(target_data.title, "Target");
        for content in [
            "Prior study",
            "Title with no note",
            "Second excerpt: Source note",
        ] {
            assert!(target_data.note.contains(content), "{content}");
        }
        assert!(target_data.excerpt.contains("Initial quote"));
        assert!(target_data.excerpt.contains("Source quote"));
        assert_eq!(target_data.tags, ["Recall", "Synthesis"]);
        assert_eq!(
            target_data
                .sources
                .iter()
                .map(|source| source.citation.as_str())
                .collect::<Vec<_>>(),
            ["p. 1", "p. 2"]
        );
        assert_eq!(merged.nodes.len(), original.nodes.len() - 2);
        assert!(!merged.nodes.contains_key(&title_only));
        assert!(!merged.nodes.contains_key(&excerpt));
        assert_eq!(merged.nodes[&child].branch_parent, Some(target));
        assert_eq!(merged.edges.len(), original.edges.len());
        assert!(
            merged
                .edges
                .values()
                .all(|edge| edge.kind == EdgeKind::Reference)
        );
        assert_eq!(merged.ports[&port].node, target);
        for (edge, source, destination) in [
            (outgoing, target, other),
            (incoming, other, target),
            (between, target, target),
            (unchanged, other, target),
        ] {
            let mut expected = original.edges[&edge].clone();
            expected.source = source;
            expected.target = destination;
            assert_eq!(merged.edges[&edge], expected);
        }
        assert!(store.undo() && !store.document().can_undo());
        assert_eq!(store.graph(), &original);
        assert!(store.redo());
        assert_eq!(store.graph(), &merged);
    }

    #[test]
    fn merge_rejects_invalid_targets_and_entire_source_sets() {
        let mut graph = Graph::new();
        let target = graph.add_node(card("Target", 500.0, 120.0));
        let source = graph.add_node(card("Source", 80.0, 100.0));
        let descendant =
            graph.add_node(card("Descendant", 80.0, 250.0).with_branch_parent(source, 10));
        let mut frame = card("Frame", 500.0, 370.0);
        frame.is_container = true;
        let frame = graph.add_node(frame);
        let mut protected = card("Protected", 250.0, 130.0);
        protected.deletable = Some(false);
        let protected = graph.add_node(protected);
        let mut locked = card("Locked", 250.0, 300.0);
        locked.draggable = Some(false);
        let locked = graph.add_node(locked);
        let missing = NodeId::new();
        let original = graph.clone();
        let mut store = StudyStore::new(graph);
        let layout = StudyLayout::new(target);
        let revisions = store.document().revisions();

        for (destination, dragged) in [
            (missing, vec![source]),
            (frame, vec![source]),
            (target, vec![]),
            (target, vec![source, source]),
            (target, vec![source, target]),
            (target, vec![source, missing]),
            (target, vec![source, frame]),
            (target, vec![source, protected]),
            (target, vec![source, locked]),
            (descendant, vec![source]),
        ] {
            let request = DropRequest::new(
                DropPreview::new(
                    DropIntent::MergeInto {
                        target: destination,
                    },
                    Some(destination),
                    None,
                ),
                dragged.clone(),
                dragged,
                CanvasPoint::default(),
                CanvasPoint::default(),
                None,
                ChangeBatch::default(),
            );
            assert!(matches!(
                store.handle_drop(request, &layout, None, estimated_size),
                DropCommitOutcome::Rejected(_)
            ));
            assert_eq!(store.graph(), &original);
            assert_eq!(store.document().revisions(), revisions);
            assert!(!store.document().can_undo());
        }
    }

    #[test]
    fn engine_rejected_merge_leaves_no_commit_or_undo_step() {
        let mut graph = Graph::new();
        let target = graph.add_node(card("Target", 500.0, 120.0));
        let mut source = card("Protected", 80.0, 100.0);
        source.deletable = Some(false);
        let source = graph.add_node(source);
        let original = graph.clone();
        let mut store = StudyStore::new(graph);
        let mut engine =
            CanvasEngine::new(CanvasMode::Mindmap.profile(&StudyPreset::study_cards().theme));
        let effects = drag_with_study_handler(
            &mut engine,
            &mut store,
            &StudyLayout::new(target),
            ViewPoint::new(140.0, 140.0),
            ViewPoint::new(560.0, 160.0),
            true,
        );
        assert!(
            matches!(effects.apply_outcome, Some(ApplyOutcome::Rejected(CommitError::NotDeletable(id))) if id == source)
        );
        assert!(
            effects
                .events
                .iter()
                .all(|event| !matches!(event, CanvasEvent::DropCommitted { .. }))
        );
        assert_eq!(store.graph(), &original);
        assert!(!store.document().can_undo());
    }

    #[test]
    fn engine_reparent_reflows_and_fits_a_frame_with_its_structural_edges_in_one_undo() {
        let mut graph = Graph::new();
        let mut frame_node = card("Frame", 365.0, 50.0);
        frame_node.is_container = true;
        frame_node.z_index = -10;
        frame_node.sizing = jellyflow::NodeSizing::fixed(230.0, 185.0);
        let frame = graph.add_node(frame_node);
        let mut target_node = card("New parent", 405.0, 115.0);
        target_node.container = Some(frame);
        let parent = graph.add_node(target_node);
        let old_parent = graph.add_node(card("Old parent", 70.0, 382.0));
        let mut moved_node = card("Child", 80.0, 102.0).with_branch_parent(old_parent, 10);
        moved_node.expand_container = true;
        let moved = graph.add_node(moved_node);

        let reference = graph.add_edge(Edge::reference(moved, old_parent));
        let original = graph.clone();
        let mut store = StudyStore::new(graph);
        let mut engine =
            CanvasEngine::new(CanvasMode::Mindmap.profile(&StudyPreset::study_cards().theme));
        let effects = drag_with_study_handler(
            &mut engine,
            &mut store,
            &StudyLayout::new(parent),
            ViewPoint::new(140.0, 140.0),
            ViewPoint::new(515.0, 155.0),
            false,
        );
        assert!(matches!(
            effects.apply_outcome,
            Some(ApplyOutcome::Applied(_))
        ));
        assert_eq!(
            effects
                .events
                .iter()
                .filter(
                    |event| matches!(event, CanvasEvent::DropCommitted { preview, .. }
            if matches!(preview.intent, DropIntent::AsChild { parent: id, .. } if id == parent))
                )
                .count(),
            1
        );

        let dropped = store.graph().clone();
        let child = &dropped.nodes[&moved];
        assert_eq!(child.branch_parent, Some(parent));
        assert_eq!(child.container, Some(frame));
        assert_eq!(dropped.nodes[&parent].pos, original.nodes[&parent].pos);
        assert!(child.pos.x > dropped.nodes[&parent].pos.x + 120.0);
        let bounds = dropped.nodes[&frame].rect_with_fallback(None, CanvasSize::default());
        assert!(bounds.contains_point(CanvasPoint::new(child.pos.x + 120.0, child.pos.y + 80.0)));
        assert_ne!(dropped.nodes[&frame].sizing, original.nodes[&frame].sizing);
        assert_eq!(dropped.edges.len(), 1);
        let mount = engine.begin_frame(&store, ViewSize::new(960., 700.));
        engine.finish_frame(&store, mount, []);
        assert!(engine.view().structural_route(moved).is_some());
        assert_eq!(dropped.edges[&reference], original.edges[&reference]);
        assert!(store.undo() && !store.document().can_undo());
        assert_eq!(store.graph(), &original);
        assert!(store.redo());
        assert_eq!(store.graph(), &dropped);
    }

    #[test]
    fn insert_sibling_resolves_adjacent_order_collisions() {
        let mut graph: Graph<StudyCard, (), ()> = Graph::new();
        let parent = graph.add_node(Node::new(
            "study.card",
            CanvasPoint::default(),
            StudyCard::topic("Root", "", AccentColor::Indigo),
        ));
        let mut a = Node::new(
            "study.card",
            CanvasPoint::default(),
            StudyCard::topic("A", "", AccentColor::Teal),
        );
        a.branch_parent = Some(parent);
        a.sibling_order = 10;
        let a_id = graph.add_node(a);

        let mut b = Node::new(
            "study.card",
            CanvasPoint::default(),
            StudyCard::topic("B", "", AccentColor::Teal),
        );
        b.branch_parent = Some(parent);
        b.sibling_order = 11; // No integer gap between 10 and 11!
        let b_id = graph.add_node(b);

        let mut mid = Node::new(
            "study.card",
            CanvasPoint::default(),
            StudyCard::topic("Mid", "", AccentColor::Amber),
        );
        mid.branch_parent = Some(parent);
        let mid_id = graph.add_node(mid);

        let mut store = StudyStore::new(graph);
        let request = DropRequest::new(
            DropPreview::new(
                DropIntent::InsertSibling {
                    parent: Some(parent),
                    side: Some(BranchSide::Right),
                    before_node: Some(a_id),
                    after_node: Some(b_id),
                    sibling_order: 10,
                    indicator_start: CanvasPoint::default(),
                    indicator_end: CanvasPoint::default(),
                },
                Some(a_id),
                None,
            ),
            vec![mid_id],
            vec![mid_id],
            CanvasPoint::default(),
            CanvasPoint::default(),
            None,
            ChangeBatch::default(),
        );
        assert!(matches!(
            store.handle_drop(request, &StudyLayout::new(parent), None, estimated_size),
            DropCommitOutcome::Committed { .. }
        ));
        let graph = store.graph();

        let mut ordered: Vec<(i64, NodeId)> = [a_id, mid_id, b_id]
            .into_iter()
            .map(|id| (graph.nodes[&id].sibling_order, id))
            .collect();
        ordered.sort_by_key(|&(ord, id)| (ord, id));
        let ids: Vec<NodeId> = ordered.into_iter().map(|(_, id)| id).collect();
        assert_eq!(ids, vec![a_id, mid_id, b_id]);
    }

    #[test]
    fn mindmap_scope_follows_branches_and_excludes_free_cards() {
        let seed = build_initial_study_workspace();
        let mut graph = seed.store.graph().clone();
        let free = graph.add_node(card("Free Floating Note", 1200.0, 900.0));
        let branch = seed.foldable_branch_id;
        graph.nodes.get_mut(&branch).unwrap().pos = CanvasPoint::new(1300.0, 880.0);
        let before = graph.clone();
        let mut layout = StudyLayout::new(seed.root_id);
        layout.mode = ActiveLayout::Right;
        let changes = layout.layout_changes(&graph, None, None).unwrap();
        apply_geometry_changes(&mut graph, changes);
        assert_eq!(graph.nodes[&free], before.nodes[&free]);
        assert_ne!(graph.nodes[&branch].pos, before.nodes[&branch].pos);
        assert_eq!(
            graph.nodes[&seed.root_id].pos,
            before.nodes[&seed.root_id].pos
        );
    }
}
#[cfg(test)]
mod interaction_tests {
    use super::*;
    use gpui_kit::{EntityInputHandler as _, Focusable as _, Keystroke, TestAppContext};
    use jellyflow::{
        BranchLayoutMode, BranchSide, CanvasSize, ChangeBatch, DropCommitOutcome, DropPreview,
        DropRequest,
    };
    use jellyflow::{CanvasRect, ViewInsets, ViewRect, ViewSize};

    fn with_workspace(
        cx: &mut TestAppContext,
        test: impl FnOnce(&mut StudyCanvasWorkspace, &mut Window, &mut Context<StudyCanvasWorkspace>),
    ) {
        cx.update(gpui_kit::init);
        cx.add_empty_window().update(|window, cx| {
            let app = cx.new(|cx| {
                StudyCanvasWorkspace::new(
                    WorkspaceKind::Clusters,
                    DemoState::Full,
                    &StudyPreset::all()[1],
                    window,
                    cx,
                )
            });
            app.update(cx, |app, cx| test(app, window, cx));
        });
    }

    #[gpui_kit::test]
    fn composing_inputs_own_shortcuts_before_search_or_canvas(cx: &mut TestAppContext) {
        with_workspace(cx, |app, window, cx| {
            let count = app.store.read(cx).node_count();
            let id = app.root_id;
            app.begin_title_edit(id, window, cx);
            for input in [
                app.title_input.clone(),
                app.note_input.clone(),
                app.search_input.clone(),
            ] {
                let searching = input == app.search_input;
                if searching {
                    app.toggle_search(window, cx);
                }
                input.update(cx, |input, cx| {
                    input.focus(window, cx);
                    input.replace_and_mark_text_in_range(None, "拼", None, window, cx);
                });
                for key in ["ctrl-f", "enter", "escape", "ctrl-z"] {
                    app.on_shortcut(&Keystroke::parse(key).unwrap(), window, cx);
                    assert!(input.read(cx).is_composing());
                    assert!(input.read(cx).focus_handle(cx).is_focused(window));
                    assert_eq!(app.search.is_some(), searching);
                    assert_eq!(app.edit.active, (!searching).then_some(id));
                    assert_eq!(app.store.read(cx).node_count(), count);
                }
                input.update(cx, |input, cx| input.unmark_text(window, cx));
            }
        });
    }

    #[gpui_kit::test]
    fn search_and_theme_changes_preserve_conflicting_card_inputs(cx: &mut TestAppContext) {
        with_workspace(cx, |app, window, cx| {
            let id = app.root_id;
            app.begin_title_edit(id, window, cx);
            app.title_input
                .update(cx, |input, cx| input.set_value("My title", window, cx));
            app.note_input
                .update(cx, |input, cx| input.set_value("My note", window, cx));
            app.on_shortcut(&Keystroke::parse("ctrl-f").unwrap(), window, cx);
            assert!(app.search.is_some());
            assert_eq!(
                app.edit.drafts[&id].note.phase(),
                jellyflow::EditPhase::Suspended
            );
            app.toggle_search(window, cx);
            app.begin_title_edit(id, window, cx);
            app.store.update(cx, |store, _| {
                store
                    .document_mut()
                    .update_node_data(id, |c| c.note = "Remote note".into())
                    .unwrap();
            });
            app.finish_title_edit(EditExitMode::Commit, window, cx);
            assert_eq!(app.edit.active, Some(id));
            assert!(app.status_banner.contains("Conflict"));
            app.switch_preset(StudyPreset::midnight_dark(), window, cx);
            assert_eq!(app.edit.active, None);
            app.begin_title_edit(id, window, cx);
            assert!(app.status_banner.contains("Conflict"));
            assert_eq!(app.title_input.read(cx).value().as_ref(), "My title");
            assert_eq!(app.note_input.read(cx).value().as_ref(), "My note");
            assert_eq!(
                app.store.read(cx).card(id).unwrap().data.note,
                "Remote note"
            );
        });
    }

    #[gpui_kit::test]
    fn palette_and_same_skeleton_preset_preserve_escape_return(cx: &mut TestAppContext) {
        with_workspace(cx, |app, window, cx| {
            let root = app.root_id;
            let target = app.foldable_branch_id;
            let before = app.canvas.update(cx, |canvas, cx| {
                let store = app.store.read(cx);
                let mut engine = canvas.engine_mut();
                assert!(engine.set_view_collapsed(store, root, Some(true)));
                let mount = engine.begin_frame(store, ViewSize::new(640., 420.));
                engine.finish_frame(store, mount, []);
                engine.viewport()
            });
            assert!(app.reveal(target, None, false, cx));
            assert!(!app.canvas.read(cx).engine().view().is_collapsed(root));
            assert_ne!(app.canvas.read(cx).viewport(), before);
            app.switch_preset(StudyPreset::midnight_dark(), window, cx);
            assert!(app.dark());
            app.swap_palette(StudyPreset::study_cards(), window, cx);
            assert!(!app.dark());
            assert!(!app.returns.is_empty());
            app.on_shortcut(&Keystroke::parse("escape").unwrap(), window, cx);
            assert!(app.returns.is_empty());
            let engine = app.canvas.read(cx).engine();
            assert!(engine.view().is_collapsed(root));
            assert_eq!(engine.viewport(), before);
        });
    }

    #[gpui_kit::test]
    fn passage_index_rebuilds_once_per_document_revision(cx: &mut TestAppContext) {
        with_workspace(cx, |app, _, cx| {
            assert!(!app.rebuild_passage_index(cx));
            let old = app.indexed_passages;
            app.store.update(cx, |store, _| {
                *store = StudyStore::new(store.graph().clone())
            });
            assert!(app.rebuild_passage_index(cx));
            assert_ne!(app.indexed_passages.0, old.0);
            assert_eq!(app.indexed_passages.1, old.1);
            assert!(!app.rebuild_passage_index(cx));
            let excerpt = app.passages[0].excerpt_node(CanvasPoint::default());
            let id = excerpt.id;
            app.store.update(cx, |store, _| {
                store
                    .document_mut()
                    .transaction(|tx| tx.add_node_with_ports(excerpt, []))
                    .unwrap();
            });
            assert!(app.rebuild_passage_index(cx));
            assert!(app.occurrences.cards[&0].contains(&id));
            assert!(!app.rebuild_passage_index(cx));
            app.store.update(cx, |store, _| {
                store
                    .document_mut()
                    .update_node_data(id, |card| {
                        *card = StudyCard::topic("Topic", "", AccentColor::Teal);
                    })
                    .unwrap();
            });
            assert!(app.rebuild_passage_index(cx));
            assert!(!app.occurrences.passages.contains_key(&id));
            assert!(!app.rebuild_passage_index(cx));
            app.store
                .update(cx, |store, _| assert!(store.document_mut().undo()));
            assert!(app.rebuild_passage_index(cx));
            assert!(app.occurrences.cards[&0].contains(&id));
            assert!(!app.rebuild_passage_index(cx));
        });
    }

    #[test]
    fn inline_growth_uses_existing_gap_without_moving_other_branches() {
        let mut graph = Graph::new();
        let root = graph.add_node(chrome::new_topic(CanvasPoint::default()));
        let edited = graph
            .add_node(chrome::new_topic(CanvasPoint::new(480., -200.)).with_branch_parent(root, 0));
        let sibling = graph
            .add_node(chrome::new_topic(CanvasPoint::new(480., 200.)).with_branch_parent(root, 1));
        let mut layout = StudyLayout::new(root);
        layout.mode = ActiveLayout::Right;
        let mut store = StudyStore::new(graph.clone());
        let delta = chrome::edit_card(
            &mut store,
            edited,
            None,
            Some("Longer note"),
            &layout,
            |_| CanvasSize::new(256., 140.),
        )
        .unwrap();
        assert_eq!(delta, Some(CanvasPoint::default()));
        for id in [root, edited, sibling] {
            assert_eq!(store.graph().nodes[&id].pos, graph.nodes[&id].pos);
        }
    }

    #[test]
    fn suspended_inputs_are_isolated_and_discard_is_explicit() {
        let seed = build_initial_study_workspace();
        let a = seed.root_id;
        let b = seed.focus_demo_id;
        let mut edit = CardEditor::default();
        let original = CardBaseline::new("A", "");
        assert_eq!(
            edit.begin(seed.store.document_key(), a, "A", ""),
            (original.clone(), false)
        );
        edit.finish(
            EditExitMode::Suspend,
            &CardBaseline::new("  草稿 ", "first note"),
        );
        assert_eq!(
            edit.begin(seed.store.document_key(), b, "B", ""),
            (CardBaseline::new("B", ""), false)
        );
        edit.finish(EditExitMode::Suspend, &CardBaseline::new("second", ""));
        let (draft, conflict) = edit.begin(seed.store.document_key(), a, "A", "");
        assert!(!conflict);
        assert_eq!(draft.title, "  草稿 ");
        assert_eq!(draft.note, "first note");
        assert_eq!(edit.drafts[&a].title.phase(), jellyflow::EditPhase::Active);
        edit.finish(EditExitMode::Discard, &draft);
        assert!(!edit.drafts.contains_key(&a));
        assert_eq!(
            edit.begin(seed.store.document_key(), a, "A", ""),
            (original, false)
        );
        assert_eq!(edit.drafts[&b].title.draft(), "second");
        assert!(!seed.store.document().can_undo());

        let replacement = StudyStore::new(seed.store.graph().clone());
        assert_eq!(
            edit.begin(replacement.document_key(), b, "Reloaded", ""),
            (CardBaseline::new("Reloaded", ""), false)
        );
    }
    #[test]
    fn rejected_edit_keeps_inputs_for_retry_without_creating_history() {
        let mut seed = build_initial_study_workspace();
        let id = NodeId::new();
        let mut edit = CardEditor::default();
        edit.begin(seed.store.document_key(), id, "", "");
        let result = chrome::edit_card(
            &mut seed.store,
            id,
            Some("Unpublished"),
            Some("note"),
            &StudyLayout::new(seed.root_id),
            |_| unreachable!(),
        );
        assert!(result.is_err());
        edit.remember(&CardBaseline::new("Unpublished", "note"));
        assert_eq!(edit.active, Some(id));
        assert_eq!(edit.drafts[&id].title.draft(), "Unpublished");
        assert!(!seed.store.document().can_undo());
    }

    fn suspend_then_merge(values: CardBaseline) -> (StudyStore, NodeId, CardEditor) {
        let mut graph = Graph::new();
        let mut target = chrome::new_topic(CanvasPoint::default());
        target.data = StudyCard::topic("A", "Original", AccentColor::Indigo);
        let a = graph.add_node(target);
        let mut source = chrome::new_topic(CanvasPoint::new(320., 0.));
        source.data = StudyCard::topic("B", "Comment", AccentColor::Teal);
        let b = graph.add_node(source);
        let mut store = StudyStore::new(graph);
        let mut edit = CardEditor::default();
        let card = &store.card(a).unwrap().data;
        edit.begin(store.document_key(), a, &card.title, &card.note);
        edit.finish(EditExitMode::Suspend, &values);
        let request = DropRequest::new(
            DropPreview::new(DropIntent::MergeInto { target: a }, Some(a), None),
            vec![b],
            vec![b],
            CanvasPoint::default(),
            CanvasPoint::default(),
            None,
            ChangeBatch::default(),
        );
        assert!(matches!(
            store.handle_drop(request, &StudyLayout::new(a), None, |_| CanvasSize::new(
                192., 96.
            )),
            DropCommitOutcome::Committed { .. }
        ));
        assert_eq!(store.card(a).unwrap().data.note, "Original · B: Comment");
        (store, a, edit)
    }

    fn commit_inputs(
        store: &mut StudyStore,
        edit: &mut CardEditor,
        values: &mut CardBaseline,
    ) -> bool {
        let id = edit.active.unwrap();
        if !edit.prepare_commit(&store.card(id).unwrap().data, values) {
            return false;
        }
        let (title, note) = edit.changes(values);
        chrome::edit_card(store, id, title, note, &StudyLayout::new(id), |_| {
            CanvasSize::new(192., 96.)
        })
        .unwrap();
        edit.finish(EditExitMode::Commit, values);
        true
    }

    #[test]
    fn untouched_suspend_keeps_the_entire_merged_note() {
        let (mut store, id, mut edit) = suspend_then_merge(CardBaseline::new("A", "Original"));
        assert!(edit.drafts.is_empty());
        let card = &store.card(id).unwrap().data;
        let (mut values, conflict) = edit.begin(store.document_key(), id, &card.title, &card.note);
        assert!(!conflict);
        assert_eq!(values.note, "Original · B: Comment");
        let revisions = store.document().revisions();
        assert!(commit_inputs(&mut store, &mut edit, &mut values));
        assert_eq!(store.document().revisions(), revisions);
        assert_eq!(store.card(id).unwrap().data.note, "Original · B: Comment");
    }

    #[test]
    fn title_only_draft_adopts_merged_note_and_patches_only_title() {
        let (mut store, id, mut edit) =
            suspend_then_merge(CardBaseline::new("Revised", "Original"));
        assert!(!edit.drafts[&id].note.is_dirty());
        let card = &store.card(id).unwrap().data;
        let (mut values, conflict) = edit.begin(store.document_key(), id, &card.title, &card.note);
        assert!(!conflict);
        assert_eq!(values.note, "Original · B: Comment");
        assert_eq!(edit.changes(&values), (Some("Revised"), None));
        assert!(commit_inputs(&mut store, &mut edit, &mut values));
        let card = &store.card(id).unwrap().data;
        assert_eq!(card.title, "Revised");
        assert_eq!(card.note, "Original · B: Comment");
    }

    #[test]
    fn merged_note_conflict_requires_confirmation_or_discard() {
        for discard in [false, true] {
            let (mut store, id, mut edit) = suspend_then_merge(CardBaseline::new("A", "My note"));
            let card = &store.card(id).unwrap().data;
            let (mut values, conflict) =
                edit.begin(store.document_key(), id, &card.title, &card.note);
            assert!(conflict);
            assert_eq!(values.note, "My note");
            let revisions = store.document().revisions();
            assert!(!commit_inputs(&mut store, &mut edit, &mut values));
            assert_eq!(store.document().revisions(), revisions);
            assert_eq!(store.card(id).unwrap().data.note, "Original · B: Comment");
            assert_eq!(edit.active, Some(id));
            assert_eq!(edit.drafts[&id].note.baseline(), "Original · B: Comment");
            assert_eq!(edit.drafts[&id].note.draft(), "My note");
            if discard {
                edit.finish(EditExitMode::Discard, &values);
                assert_eq!(store.card(id).unwrap().data.note, "Original · B: Comment");
            } else {
                assert!(commit_inputs(&mut store, &mut edit, &mut values));
                assert_eq!(store.card(id).unwrap().data.note, "My note");
            }
            assert!(edit.drafts.is_empty());
        }
    }

    #[test]
    fn concurrent_note_change_while_editor_is_open_survives_title_commit() {
        let (mut store, id, mut edit) =
            suspend_then_merge(CardBaseline::new("Revised", "Original"));
        let card = &store.card(id).unwrap().data;
        let (mut values, conflict) = edit.begin(store.document_key(), id, &card.title, &card.note);
        assert!(!conflict);
        store
            .document_mut()
            .transaction(|tx| tx.update_node_data(id, |card| card.note.push_str(" · More")))
            .unwrap();
        assert!(commit_inputs(&mut store, &mut edit, &mut values));
        let card = &store.card(id).unwrap().data;
        assert_eq!(card.title, "Revised");
        assert_eq!(card.note, "Original · B: Comment · More");
    }

    #[test]
    fn live_conflict_rebases_untouched_input_and_rechecks_each_retry() {
        let id = NodeId::new();
        let document = StudyStore::new(Graph::new()).document_key();
        let mut edit = CardEditor::default();
        let (mut values, _) = edit.begin(document, id, "A", "Original");
        values.title = "My title".into();
        let mut current = StudyCard::topic("Other title", "New note", AccentColor::Teal);
        assert!(!edit.prepare_commit(&current, &mut values));
        assert_eq!(values.note, "New note");
        assert_eq!(edit.changes(&values), (Some("My title"), None));
        current.title = "Third title".into();
        assert!(!edit.prepare_commit(&current, &mut values));
        edit.finish(EditExitMode::Suspend, &values);
        let (values, conflict) = edit.begin(document, id, "My title", "Newest note");
        assert!(!conflict);
        assert_eq!(edit.changes(&values), (None, None));
        edit.finish(EditExitMode::Suspend, &values);
        assert!(edit.drafts.is_empty());
    }

    #[test]
    fn demo_lod_thresholds_allow_hysteresis_and_a_full_selected_card() {
        let p = CanvasMode::Mindmap.profile(&StudyPreset::study_cards().theme);
        assert!(p.scene.keep_selected_full_lod);
        assert_eq!(p.scene.lod_hysteresis, 0.04);
        let mut options = p.scene.layout_options(jellyflow::ViewSize::new(980., 700.));
        options.previous_lod = Some(NodeLod::Full);
        assert_eq!(options.resolve_lod(0.34), NodeLod::Compact);
        assert_eq!(options.resolve_lod(0.18), NodeLod::Overview);
        options.previous_lod = Some(NodeLod::Compact);
        assert_eq!(options.resolve_lod(0.40), NodeLod::Compact);
    }

    #[test]
    fn collector_keeps_cursor_across_selection_and_falls_back_only_to_root() {
        let seed = build_initial_study_workspace();
        let root = seed.root_id;
        let mut graph = seed.store.graph().clone();
        let parent = graph.add_node(seed.passages[0].excerpt_node(CanvasPoint::default()));
        let child = graph.add_node(
            seed.passages[1]
                .excerpt_node(CanvasPoint::default())
                .with_branch_parent(parent, 0),
        );
        let mut pin = CollectorTarget::new(parent);
        pin.after_sibling = Some(child);
        let store = StudyStore::new(graph.clone());
        let mut engine = jellyflow::CanvasEngine::new(jellyflow::CanvasProfile::mindmap());
        engine.select_node(&store, Some(root));
        let cursor = editing::collector_for(&store, Some(pin), root).unwrap();
        assert_eq!(cursor, pin);
        assert_eq!(
            cursor
                .resolve(&store, &ActiveLayout::Right.policy())
                .unwrap()
                .index,
            1
        );
        graph.remove_node(parent);
        let store = StudyStore::new(graph.clone());
        assert_eq!(
            editing::collector_for(&store, Some(pin), root)
                .unwrap()
                .parent,
            root
        );
        graph.remove_node(root);
        assert!(editing::collector_for(&StudyStore::new(graph), Some(pin), root).is_none());
    }
    #[test]
    fn merged_sources_support_multiple_placements_in_both_directions() {
        let p = build_initial_study_workspace().passages;
        let mut g = Graph::new();
        let mut a = p[0].excerpt_node(CanvasPoint::default());
        let b = p[1].excerpt_node(CanvasPoint::default());
        a.data.merge_source_card(&b.data);
        let a = g.add_node(a);
        let b = g.add_node(b);
        let index = Occurrences::index(&g, &p);
        assert_eq!(index.cards[&1], [a, b].into());
        assert_eq!(index.passages[&a], [0, 1].into());
        g.remove_node(a);
        let index = Occurrences::index(&g, &p);
        assert!(!index.cards.contains_key(&0));
        assert_eq!(index.cards[&1], [b].into());
    }
    #[test]
    fn premeasured_drag_commits_the_preview_identity_and_position() {
        let p = &build_initial_study_workspace().passages[0];
        let mut g = Graph::new();
        let parent = g.add_node(chrome::new_topic(CanvasPoint::new(50., 60.)));
        let mut store = StudyStore::new(g);
        let layout = StudyLayout::new(parent);
        let pending = PendingExcerpt::new(p, |n| {
            assert!(!n.data.note.is_empty());
            CanvasSize::new(256., 213.)
        });
        let spec = pending.spec.clone();
        assert_eq!(spec.sizing, jellyflow::NodeSizing::fixed_width(256.));
        let side = BranchSide::Right;
        let plan = plan_mindmap_command(
            &store,
            &layout.mode.policy(),
            &layout.geometry(),
            &mut LayoutScratch::default(),
            &MindmapCommand::InsertChild {
                parent,
                new_node: spec.clone(),
                side: Some(side),
            },
        )
        .unwrap();
        let preview = DropPreview::new(DropIntent::AsChild { parent, side }, Some(parent), None);
        let request = DropRequest::new(
            preview,
            vec![],
            vec![],
            CanvasPoint::default(),
            CanvasPoint::default(),
            Some(p.id.clone()),
            ChangeBatch::default(),
        );
        assert!(matches!(
            store.handle_drop(request, &layout, Some(pending), |_| panic!(
                "measured twice"
            )),
            DropCommitOutcome::Committed { .. }
        ));
        let node = store.card(spec.id).unwrap();
        assert_eq!(node.data.note, "Excerpted via cross-pane drag");
        assert_eq!(node.pos, plan.preview_positions[&spec.id]);
        assert_eq!(node.sizing, spec.sizing);
    }
    #[test]
    fn growing_an_edited_child_preserves_its_screen_anchor_and_undo_is_atomic() {
        let mut graph = Graph::new();
        let root = graph.add_node(chrome::new_topic(CanvasPoint::default()));
        let mut children = vec![];
        let mut layout = StudyLayout::new(root);
        layout.mode = ActiveLayout::Right;
        for i in 0..3 {
            let id = graph
                .add_node(chrome::new_topic(CanvasPoint::default()).with_branch_parent(root, i));
            layout.sizes.insert(id, CanvasSize::new(192., 64.));
            children.push(id);
        }
        let changes = layout.layout_changes(&graph, None, None).unwrap();
        crate::model::apply_geometry_changes(&mut graph, changes);
        let mut store = StudyStore::new(graph.clone());
        let id = children[0];
        let mut engine =
            jellyflow::CanvasEngine::new(CanvasMode::Mindmap.profile(&layout.preset.theme));
        engine.fit_view(&store, jellyflow::ViewSize::new(760., 520.), 36., None);
        let before = engine
            .viewport()
            .screen_point_for_canvas(graph.nodes[&id].pos)
            .unwrap();
        let delta = chrome::edit_card(
            &mut store,
            id,
            Some("Revised"),
            Some("Long note"),
            &layout,
            |_| CanvasSize::new(192., 240.),
        )
        .unwrap()
        .unwrap();
        engine.sync(&store);
        engine.compensate_world_shift(delta);
        assert_eq!(
            engine
                .viewport()
                .screen_point_for_canvas(store.graph().nodes[&id].pos)
                .unwrap(),
            before
        );
        assert!(store.document_mut().undo());
        assert_eq!(store.graph(), &graph);
        assert!(!store.document().can_undo());
    }

    #[test]
    fn skeleton_directions_and_palette_change_are_independent() {
        let seed = build_initial_study_workspace();
        let mut layout = StudyLayout::new(seed.root_id);
        let mut preset = StudyPreset::study_cards().clone();
        for (mode, expected) in [
            (BranchLayoutMode::Right, ActiveLayout::Right),
            (BranchLayoutMode::Left, ActiveLayout::Left),
            (BranchLayoutMode::Bilateral, ActiveLayout::Bilateral),
            (BranchLayoutMode::TopDown, ActiveLayout::TopDown),
        ] {
            preset.theme.skeleton.default_layout = mode;
            layout.set_preset(&preset);
            assert_eq!(layout.mode, expected);
            assert_eq!(
                CanvasMode::Mindmap.profile(&preset.theme).drop.orientation,
                mode
            );
        }
        layout.set_preset(&StudyPreset::all()[5]);
        assert!(matches!(layout.mode, ActiveLayout::Radial(_)));
        let skeleton = layout.preset.theme.skeleton.clone();
        let mut graph = seed.store.graph().clone();
        let offset = CanvasPoint::new(15., 27.);
        graph
            .nodes
            .get_mut(&seed.focus_demo_id)
            .unwrap()
            .branch_offset = offset;
        let store = StudyStore::new(graph);
        layout
            .sizes
            .insert(seed.root_id, CanvasSize::new(252., 104.));
        layout.swap_palette(StudyPreset::study_cards());
        assert_eq!(layout.preset.theme.skeleton, skeleton);
        assert_eq!(layout.sizes.len(), 1);
        assert_eq!(
            store.graph().nodes[&seed.focus_demo_id].branch_offset,
            offset
        );
        assert!(!store.document().can_undo());
    }

    #[test]
    fn fit_avoids_minimap_on_both_aspect_ratios_without_accumulating_padding() {
        let viewport = ViewSize::new(840., 640.);
        let panel = ViewRect::new(
            jellyflow::ViewPoint::new(630., 490.),
            ViewSize::new(192., 132.),
        );
        let base = ViewInsets::new(8., 12., 18., 16.);
        for (w, h) in [(1400., 500.), (410., 1200.)] {
            let bounds = CanvasRect::new(
                CanvasPoint::new(-55., 80.),
                jellyflow::CanvasSize::new(w, h),
            );
            let transform = jellyflow::fit_viewport_avoiding_panel(
                bounds,
                viewport,
                base,
                Some(panel),
                24.,
                0.01,
                5.,
                Default::default(),
            )
            .unwrap();
            let corner = transform
                .screen_point_for_canvas(CanvasPoint::new(bounds.right(), bounds.bottom()))
                .unwrap();
            assert!(corner.x <= panel.origin.x || corner.y <= panel.origin.y);
        }
    }
    #[test]
    fn escape_defers_return_to_drag_then_native_selection() {
        let mut stack = vec![1];
        for (gesture, pending, text) in [
            (true, false, true),
            (false, true, true),
            (false, false, true),
            (false, false, false),
        ] {
            if crate::workspaces::can_restore(gesture, pending, || {
                assert!(!gesture && !pending);
                text
            }) {
                stack.pop();
            }
            assert_eq!(stack.is_empty(), !text);
        }
    }

    #[test]
    fn fitted_study_chapters_clear_the_minimap() {
        let seed = build_initial_study_workspace();
        let mut store = seed.store;
        let layout = StudyLayout::new(seed.root_id);
        let changes = layout.layout_changes(store.graph(), None, None).unwrap();
        store.document_mut().apply_changes(&changes).unwrap();
        let mut e = jellyflow::CanvasEngine::new(CanvasMode::Mindmap.profile(&layout.preset.theme));
        let size = ViewSize::new(840., 760.);
        e.fit_view(&store, size, 24., None);
        let m = e.begin_frame(&store, size);
        e.finish_frame(
            &store,
            m,
            store
                .graph()
                .nodes
                .values()
                .filter(|n| !n.is_container)
                .map(|n| {
                    jellyflow::NodeMeasurement::new(
                        n.id,
                        n.sizing
                            .resolve(None, layout.mode.policy().default_card_size),
                        jellyflow::PortMeasurement::Unreported,
                    )
                }),
        );
        let panel = e.minimap_panel_rect().unwrap();
        let bounds = e.view().content_bounds(&store, false).unwrap();
        e.fit_bounds_avoiding_panel(bounds, size, Some(panel), 24., None);
        let m = e.begin_frame(&store, size);
        let f = e.finish_frame(&store, m, []);
        let chapters: Vec<_> = f.backdrop_nodes.iter().filter(|n| n.is_container).collect();
        assert_eq!(chapters.len(), 4);
        for node in chapters {
            let r = node.screen_rect();
            assert!(
                r.origin.x + r.size.width <= panel.origin.x
                    || r.origin.y + r.size.height <= panel.origin.y
            );
        }
    }
}
