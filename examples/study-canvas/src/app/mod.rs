//! Three-pane reading + spatial mindmap + synchronized outline workspace.

mod chrome;
mod drafts;
mod editing;
mod events;
#[cfg(test)]
mod interaction_tests;
mod layout;
mod navigation;
mod outline;
mod reader;
mod search;
#[cfg(test)]
mod tests;
mod toolbar;
use drafts::*;
use navigation::ReaderState;
use outline::outline_target;
use toolbar::*;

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
#[cfg(test)]
use jellyflow::Graph;
use jellyflow::{
    ApplyOutcome, CanvasEvent, CanvasPoint, ContextMenuRequest, DocumentKey, DocumentStamp,
    DropIntent, EdgeId, EdgeKind, EdgeRoute, EditSession, EmphasisMode, ExternalDragPayload,
    GraphChange, GraphSource, Node, NodeId, NodeLod, RevealReturnStack, ToolMode,
    ViewportTransition,
};
use jellyflow_gpui_kit::{
    FlowCanvas, FlowCanvasEvent, GridStyle, MiniMapNodeStyle, edge_label_renderer,
    edge_style_resolver, minimap_style_resolver, node_hover_chrome_renderer,
    selection_overlay_renderer,
};
use jellyflow_layout::{EdgeRouteRequest, LayoutGeometry, LayoutScratch, route_edges};
use jellyflow_mindmap::{
    CollectorTarget, CompactionOptions, MindmapCommand, PendingNodeSpec, SiblingPosition,
    apply_mindmap_plan_to_engine, plan_ghost_slot, plan_mindmap_command,
    pop_reveal_return_compacted, reveal_node_compacted_with_options,
    sync_and_animate_from_snapshot, sync_fold_compaction, toggle_fold_compacted,
};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::cards::{
    ActiveTagCell, CardInteractions, DragPassageGhost, StudyCardMeasurer, build_study_card_renderer,
};
use crate::model::{
    AccentColor, ActiveLayout, CanvasMode, ReaderPassage, StudyCard, StudyEdgeData, StudyGraph,
    StudyLayout, StudyPreset, StudyStore, build_initial_study_workspace, color, edge_style,
    node_style,
};
use crate::model::{Occurrences, PendingExcerpt};
use crate::workspaces::{
    Research, WorkspaceKind, begin_peek_with_layout, end_peek_with_layout, peek_options, tabular,
};
#[cfg(test)]
use jellyflow::RevealOptions;
use search::CardSearch;
use std::collections::BTreeMap;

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
    indexed_passages: DocumentStamp,
    passage: Option<usize>,
    chooser: Option<usize>,
    reader_scroll: gpui_kit::ScrollHandle,
    returns: RevealReturnStack<ReaderState>,
    selection_epoch: u64,
    reveal_selection: Option<jellyflow::Selection>,
    peek: Option<navigation::Peek>,
    revealed: Rc<std::cell::Cell<Option<NodeId>>>,
    edit: CardEditor,
    root_id: NodeId,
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
    layout_mount_scratch: jellyflow::MountPlan,
    layout_frame_scratch: jellyflow::FramePlan,
    layout_measurements_scratch: Vec<jellyflow::NodeMeasurement>,
    atomic_fold_events: Vec<(NodeId, bool)>,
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
                        if this.toggle_fold(node_id, true, window, cx) {
                            this.status_banner =
                                "Toggled branch collapse from card badge — cross-links proxy onto ancestor."
                                    .into();
                        }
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
                let layout = mm_layout.borrow();
                let theme = &layout.preset.theme;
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
                    color(
                        node_style(
                            src.read(cx),
                            theme,
                            target.node,
                            Some(layout.mode.orientation()),
                        )
                        .accent,
                    )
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
                        let border = if ctx.attach_target {
                            ink
                        } else {
                            accent.frame_border(dark)
                        };
                        div()
                            .px(px(8.0))
                            .flex()
                            .items_center()
                            .h(px(18.))
                            .rounded_full()
                            .bg(fill)
                            .border_1()
                            .when(ctx.attach_target, |d| d.border_2())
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
            canvas.on_drop_handler(move |store, _view, request| {
                let layout = drop_layout.borrow();
                let theme = &layout.preset.theme;
                let style = match request.preview.intent {
                    DropIntent::MergeInto { target } => {
                        node_style(store, theme, target, Some(layout.mode.orientation()))
                    }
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
        cx.subscribe_in(
            &search_input,
            window,
            |this, input, event, window, cx| match event {
                InputEvent::Change => this.refresh_search(cx),
                InputEvent::PressEnter { .. } if !input.read(cx).is_composing() => {
                    this.jump_to_search_hit(window, cx)
                }
                _ => {}
            },
        )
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
                this.cancel_peek(cx);
                this.suspend_drafts(window, cx);
            }
        })
        .detach();
        cx.observe_in(&store, window, |this, _, window, cx| {
            this.edit.sync_document(this.store.read(cx).document_key());
            this.rebuild_passage_index(cx);
            this.sync_presentation(window, cx);
            this.refresh_fold_layout(cx);
            this.context_menu
                .take_if(|(req, _)| !req.is_valid_for(this.store.read(cx)));
            this.chooser = this
                .chooser
                .filter(|ix| this.occurrences.count_for_passage(ix) > 1);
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
            indexed_passages: DocumentStamp::of(store.read(cx)),
            store,
            canvas,
            passages,
            pinned_collector: None,
            pending_drag,
            passage: None,
            chooser: None,
            reader_scroll: Default::default(),
            returns: RevealReturnStack::new(),
            selection_epoch: 0,
            reveal_selection: None,
            peek: None,
            revealed,
            edit: CardEditor::default(),
            root_id: seed.root_id,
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
            layout_mount_scratch: jellyflow::MountPlan::default(),
            layout_frame_scratch: jellyflow::FramePlan::default(),
            layout_measurements_scratch: Vec::new(),
            atomic_fold_events: Vec::new(),
            status_banner:
                "Drag a passage onto the canvas · Alt-drop on a card to merge · Double-click to edit."
                    .into(),
            initial_layout_pending: true,
            demo_state,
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
                                this.cancel_peek(cx);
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
}
impl Render for StudyCanvasWorkspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // A drag released outside the canvas never reaches the drop handler.
        if !cx.has_active_drag() {
            self.pending_drag.borrow_mut().take();
        }
        if self.status_banner.starts_with("Connecting:") && !self.canvas.read(cx).is_connecting() {
            self.status_banner =
                "Drag a passage onto the canvas · Alt-drop on a card to merge · Double-click to edit."
                    .into();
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
