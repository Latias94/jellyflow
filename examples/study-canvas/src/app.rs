//! Three-pane reading + spatial mindmap + synchronized outline workspace.

mod chrome;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui_kit::base::input::{InputEvent, InputState};
use gpui_kit::component::resizable::{h_resizable, resizable_panel};
use gpui_kit::{
    App, AppContext as _, Context, Entity, Focusable as _, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _, Window,
    div, hsla, prelude::FluentBuilder as _, px,
};
use jellyflow::{
    ApplyOutcome, BranchSide, CanvasEvent, CanvasPoint, CanvasProfile, CommitError,
    ContextMenuRequest, DropIntent, EdgeId, EdgeKind, EdgeRoute, EmphasisMode, Graph, GraphChange,
    Node, NodeId, NodeLod, NodeSizing, ToolMode, ViewportTransition,
};
use jellyflow_gpui_kit::{
    CanvasAppearance, CanvasTheme, ExternalDragPayload, FlowCanvas, FlowCanvasEvent, GridStyle,
    MiniMapNodeStyle, edge_hover_action_renderer, minimap_style_resolver,
    selection_overlay_renderer,
};
use jellyflow_layout::{EdgeRouteRequest, LayoutGeometry, route_edges};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::cards::{
    ActiveTagCell, CardInteractions, DragPassageGhost, StudyCardMeasurer, ThemeModeCell,
    build_study_card_renderer,
};
use crate::model::{
    AccentColor, ActiveLayout, ReaderPassage, StudyCard, StudyLayout, StudyStore,
    apply_geometry_changes, build_initial_study_workspace, make_structural_edge,
    next_child_sibling_order, sync_structural_edges,
};
use chrome::CardSearch;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CanvasMode {
    SpatialHypertext,
    Mindmap,
}

impl CanvasMode {
    fn profile(self) -> CanvasProfile {
        let mut profile = match self {
            Self::SpatialHypertext => {
                let mut profile = CanvasProfile::spatial_hypertext();
                profile.scene = CanvasProfile::mindmap().scene;
                profile
            }
            Self::Mindmap => {
                let mut profile = CanvasProfile::mindmap();
                // The explicit Alt gesture authorizes merging a selection of cards.
                profile.drop.single_node_merge_only = false;
                profile
            }
        };
        profile.bindings.context_menu = true;
        profile
    }
}

struct CanvasLayout {
    study: StudyLayout,
    drop_animation: Option<FxHashMap<NodeId, CanvasPoint>>,
}

pub struct StudyCanvasWorkspace {
    store: Entity<StudyStore>,
    canvas: Entity<FlowCanvas<StudyStore>>,
    passages: Vec<ReaderPassage>,
    root_id: NodeId,
    foldable_branch_id: NodeId,
    focus_demo_id: NodeId,
    active_node: Option<NodeId>,
    active_tag: ActiveTagCell,
    context_menu: Option<ContextMenuRequest>,
    search_input: Entity<InputState>,
    search: Option<CardSearch>,
    title_input: Entity<InputState>,
    canvas_mode: CanvasMode,
    layout: Rc<RefCell<CanvasLayout>>,
    card_measurer: Rc<StudyCardMeasurer>,
    obstacle_routing_on: bool,
    dark_mode: ThemeModeCell,
    status_banner: String,
    initial_settle_pass: u8,
    demo_state: DemoState,
}

impl StudyCanvasWorkspace {
    pub fn new(demo_state: DemoState, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let seed = build_initial_study_workspace();
        let dark = demo_state == DemoState::Dark;
        let dark_mode: ThemeModeCell = Rc::new(Cell::new(dark));
        let active_tag: ActiveTagCell = Rc::new(RefCell::new(None));
        let search_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Find in cards…")
                .context_menu(false)
        });
        let title_input = cx.new(|cx| InputState::new(window, cx).context_menu(false));
        let layout = Rc::new(RefCell::new(CanvasLayout {
            study: StudyLayout::new(seed.root_id),
            drop_animation: None,
        }));
        let card_measurer = Rc::new(StudyCardMeasurer::new(window));
        let canvas_mode = CanvasMode::Mindmap;

        let store = cx.new(|_| seed.store);
        let weak_self = cx.entity().downgrade();
        let interactions = CardInteractions {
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
                move |node_id, _window, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.canvas.update(cx, |c, cx| {
                            c.select_node(Some(node_id), cx);
                        });
                        this.active_node = Some(node_id);
                        this.status_banner =
                            "Highlighted linked source passage in the left Document Reader.".into();
                        cx.notify();
                    });
                }
            }),
            on_copied: Rc::new({
                let weak = weak_self.clone();
                move |title, _window, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.status_banner = format!("Copied card \"{title}\" to clipboard.");
                        cx.notify();
                    });
                }
            }),
        };
        let renderer =
            build_study_card_renderer(dark_mode.clone(), interactions, title_input.clone());
        let mut appearance = CanvasAppearance::default();
        appearance.theme = if dark {
            CanvasTheme::dark()
        } else {
            CanvasTheme::light()
        };

        let mm_dark = dark_mode.clone();
        let minimap_resolver =
            minimap_style_resolver(move |src: &Entity<StudyStore>, target, cx| {
                let dark = mm_dark.get();
                let Some(node) = src.read(cx).graph().nodes.get(&target.node) else {
                    return MiniMapNodeStyle::default();
                };
                let accent = node.data.accent.stripe(dark);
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

        let chrome_theme = dark_mode.clone();
        let selection_host = weak_self.clone();
        let plus_theme = dark_mode.clone();
        let plus_host = weak_self.clone();
        let drop_layout = layout.clone();
        let measure_drop = card_measurer.clone();
        let canvas = cx.new(|cx| {
            FlowCanvas::new("study-flow-canvas", store.clone(), renderer, cx)
                .with_profile(canvas_mode.profile())
                .with_drop_hook(move |store: &StudyStore, event, batch| {
                    let mut layout = drop_layout.borrow_mut();
                    layout.drop_animation = None;
                    layout.drop_animation =
                        store.prepare_drop(event, batch, &layout.study, |node| {
                            measure_drop.measure(node)
                        })?;
                    Ok(())
                })
                .with_appearance(appearance)
                .with_selection_overlay_renderer(selection_overlay_renderer(
                    move |store: &Entity<StudyStore>, selection, _, cx| {
                        chrome::selection_bar(
                            store.read(cx).graph(),
                            &selection.selected_nodes,
                            chrome_theme.get(),
                            &selection_host,
                        )
                    },
                ))
                .with_edge_hover_action_renderer(edge_hover_action_renderer(
                    move |store: &Entity<StudyStore>, action, _, cx| {
                        chrome::edge_plus(
                            store.read(cx).graph(),
                            *action,
                            plus_theme.get(),
                            &plus_host,
                        )
                    },
                ))
                .with_minimap_style_resolver(minimap_resolver)
        });

        cx.subscribe_in(&canvas, window, Self::on_canvas_event)
            .detach();
        cx.subscribe_in(
            &search_input,
            window,
            |this, _, event, window, cx| match event {
                InputEvent::Change => this.refresh_search(cx),
                InputEvent::PressEnter { .. } => this.jump_to_search_hit(window, cx),
                _ => {}
            },
        )
        .detach();
        cx.subscribe_in(
            &title_input,
            window,
            |this, input, event, window, cx| match event {
                InputEvent::PressEnter { .. } => this.finish_title_edit(true, window, cx),
                InputEvent::Blur if !input.read(cx).focus_handle(cx).is_focused(window) => {
                    this.finish_title_edit(false, window, cx);
                }
                _ => {}
            },
        )
        .detach();
        cx.observe(&store, |this, _, cx| {
            this.refresh_search(cx);
            cx.notify();
        })
        .detach();
        let window_id = window.window_handle().window_id();
        cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle().window_id() == window_id {
                let _ = weak_self.update(cx, |this, cx| {
                    this.on_shortcut(&event.keystroke, window, cx)
                });
            }
        })
        .detach();

        Self {
            store,
            canvas,
            passages: seed.passages,
            root_id: seed.root_id,
            foldable_branch_id: seed.foldable_branch_id,
            focus_demo_id: seed.focus_demo_id,
            active_node: None,
            active_tag,
            context_menu: None,
            search_input,
            search: None,
            title_input,
            canvas_mode,
            layout,
            card_measurer,
            obstacle_routing_on: false,
            dark_mode,
            status_banner:
                "Drag a passage onto the canvas · Alt-drop on a card to merge · F2 renames a card."
                    .into(),
            initial_settle_pass: 0,
            demo_state,
        }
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
            let matches: Vec<NodeId> = self
                .store
                .read(cx)
                .graph()
                .nodes
                .iter()
                .filter(|(_, n)| n.data.tags.iter().any(|t| t == &active))
                .map(|(&id, _)| id)
                .collect();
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

    fn on_canvas_event(
        &mut self,
        _canvas: &Entity<FlowCanvas<StudyStore>>,
        event: &FlowCanvasEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            FlowCanvasEvent::ContextMenu(req) => {
                self.finish_title_edit(false, window, cx);
                self.context_menu = Some(*req);
                cx.notify();
            }
            FlowCanvasEvent::Engine(CanvasEvent::EditRequested(node)) => {
                self.begin_title_edit(*node, window, cx);
            }
            FlowCanvasEvent::Engine(CanvasEvent::ViewportChanged { .. }) => cx.notify(),
            FlowCanvasEvent::GeometryMeasured => {
                let measured = self.canvas.read(cx).engine().view().measured_node_sizes();
                let measured_count = measured.len();
                self.layout.borrow_mut().study.sizes = measured;
                if self.initial_settle_pass < 2 {
                    let total_nodes = self.store.read(cx).graph().nodes.len();
                    if self.initial_settle_pass == 0 && measured_count < total_nodes {
                        // Pass 0: frame the entire graph first so virtualized offscreen cards
                        // mount at Full LOD and flush their real DirectWrite heights.
                        self.initial_settle_pass = 1;
                        self.canvas.update(cx, |c, cx| {
                            c.fit_view(42.0, None, window, cx);
                        });
                        return;
                    }
                    self.initial_settle_pass = 2;
                    self.settle_initial_state(window, cx);
                }
            }
            FlowCanvasEvent::Engine(CanvasEvent::SelectionChanged { selection, .. }) => {
                self.active_node = selection.nodes.iter().next().copied();
                cx.notify();
            }
            FlowCanvasEvent::Engine(CanvasEvent::NodeDoubleClicked { node, .. }) => {
                let has_children = {
                    let c = self.canvas.read(cx);
                    !c.engine().view().branch_children(Some(*node)).is_empty()
                };
                if has_children {
                    self.canvas.update(cx, |c, cx| {
                        c.toggle_collapse(*node, window, cx);
                    });
                    self.status_banner =
                        "Toggled branch collapse — cross-links reroute onto the folded ancestor badge."
                            .into();
                    cx.notify();
                }
            }
            FlowCanvasEvent::Engine(CanvasEvent::DropCommitted {
                preview,
                external_payload_id: None,
                ..
            }) => {
                let before = self.layout.borrow_mut().drop_animation.take();
                if let Some(before) = before {
                    self.animate_canvas_from_snapshot(&before, cx);
                }
                if let DropIntent::MergeInto { target } = preview.intent {
                    self.canvas.update(cx, |canvas, cx| {
                        canvas.select_node(Some(target), cx);
                    });
                    self.status_banner = "Merged cards and kept their citations and links.".into();
                }
                cx.notify();
            }
            FlowCanvasEvent::ExternalDrop {
                payload,
                intent,
                canvas_pos,
                ..
            } => {
                self.handle_excerpt_drop(payload, *intent, *canvas_pos, window, cx);
            }
            FlowCanvasEvent::GraphMutated => {
                self.reconcile_selection_after_mutation(cx);
                cx.notify();
            }
            FlowCanvasEvent::MutationRejected(error) => {
                self.layout.borrow_mut().drop_animation = None;
                self.status_banner = format!("Could not update the canvas. {error}");
                cx.notify();
            }
            _ => {}
        }
    }

    fn settle_initial_state(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.store.read(cx).document().can_undo() && !self.store.read(cx).document().can_redo()
        {
            self.apply_mindmap_layout(ActiveLayout::Bilateral, false, window, cx);
            self.reposition_synthesis_frame_below_map(cx);
            self.store.update(cx, |s, src_cx| {
                s.document_mut().clear_history();
                src_cx.notify();
            });
            self.canvas.update(cx, |c, cx| c.sync_now(cx));
        }

        match self.demo_state {
            DemoState::Full | DemoState::Dark => {
                self.canvas.update(cx, |c, cx| {
                    c.fit_view(34.0, None, window, cx);
                });
            }
            DemoState::Folded => {
                let branch = self.foldable_branch_id;
                self.canvas.update(cx, |c, cx| {
                    c.toggle_collapse(branch, window, cx);
                    c.fit_view(34.0, None, window, cx);
                });
                self.status_banner =
                    "Folded branch (+2 folded): violet reference cross-link automatically proxies onto the ancestor."
                        .into();
            }
            DemoState::Compact => {
                self.canvas.update(cx, |c, cx| {
                    c.fit_view(34.0, None, window, cx);
                    c.set_zoom(0.46, None, window, cx);
                });
                self.status_banner =
                    "Compact LOD (46% zoom): cards condense to clean headers while canonical measurements remain locked."
                        .into();
            }
            DemoState::Overview => {
                self.canvas.update(cx, |c, cx| {
                    c.fit_view(34.0, None, window, cx);
                    c.set_zoom(0.24, None, window, cx);
                });
                self.status_banner =
                    "Overview LOD (24% zoom): bird's-eye semantic blocks preserve spatial orientation."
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

    fn reposition_synthesis_frame_below_map(&mut self, cx: &mut Context<Self>) {
        let shift_changes = {
            let c = self.canvas.read(cx);
            let eng = c.engine();
            let store = self.store.read(cx);
            let mut tree_bottom = f32::NEG_INFINITY;
            let mut tree_left = f32::INFINITY;
            let mut tree_right = f32::NEG_INFINITY;
            let mut frame_top = f32::INFINITY;
            let mut frame_left = f32::INFINITY;
            let mut frame_right = f32::NEG_INFINITY;
            let mut frame_nodes = Vec::new();
            for (&id, node) in &store.graph().nodes {
                let rect = eng.view().node_rect(store, id);
                let on_tree = id == self.root_id || node.branch_parent.is_some();
                if node.is_container || (node.container.is_some() && !on_tree) {
                    frame_nodes.push((id, node.pos));
                    if let Some(r) = rect {
                        frame_top = frame_top.min(r.top());
                        frame_left = frame_left.min(r.left());
                        frame_right = frame_right.max(r.right());
                    }
                } else if on_tree && let Some(r) = rect {
                    tree_bottom = tree_bottom.max(r.bottom());
                    tree_left = tree_left.min(r.left());
                    tree_right = tree_right.max(r.right());
                }
            }
            if frame_nodes.is_empty() || !tree_bottom.is_finite() || !frame_top.is_finite() {
                Vec::new()
            } else {
                let desired_top = tree_bottom + 56.0;
                let tree_cx = (tree_left + tree_right) * 0.5;
                let frame_cx = (frame_left + frame_right) * 0.5;
                let dx = tree_cx - frame_cx;
                let dy = desired_top - frame_top;
                if dx.abs() < 1.0 && dy.abs() < 1.0 {
                    Vec::new()
                } else {
                    vec![GraphChange::MoveNodes(
                        frame_nodes
                            .into_iter()
                            .map(|(id, p)| (id, CanvasPoint::new(p.x + dx, p.y + dy)))
                            .collect(),
                    )]
                }
            }
        };
        if !shift_changes.is_empty() {
            self.store.update(cx, |s, src_cx| {
                if s.document_mut().apply_changes(&shift_changes).is_ok() {
                    src_cx.notify();
                }
            });
            self.canvas.update(cx, |c, cx| c.sync_now(cx));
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

    fn handle_excerpt_drop(
        &mut self,
        payload: &ExternalDragPayload,
        intent: DropIntent,
        canvas_pos: CanvasPoint,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let accent = self
            .passages
            .iter()
            .find(|p| p.id == payload.id)
            .map_or(AccentColor::Teal, |passage| passage.accent);
        let mut card = StudyCard::excerpt_card(
            &payload.title,
            &payload.body,
            "",
            payload.source_ref.as_deref().unwrap_or("Excerpt"),
            &payload.id,
            accent,
            &["Excerpt"],
        );
        let before = self
            .canvas
            .read(cx)
            .engine()
            .capture_layout_snapshot(self.store.read(cx));
        let result = {
            let layout = self.layout.borrow();
            let layout = &layout.study;
            self.store.update(cx, |store, cx| {
                let result = store.edit_graph(|graph| {
                    if let DropIntent::MergeInto { target } = intent {
                        let node = graph
                            .nodes
                            .get_mut(&target)
                            .filter(|node| {
                                !node.is_container && !node.data.is_frame && !node.hidden
                            })
                            .ok_or_else(|| {
                                CommitError::Validation(format!("Card {target} is unavailable"))
                            })?;
                        node.data.merge_source_card(&card);
                        let size = self.card_measurer.measure(node);
                        layout
                            .reflow_and_fit(graph, Some(target), Some((target, size)))
                            .map_err(|error| CommitError::Validation(error.to_string()))?;
                        return Ok(target);
                    }

                    card.note = "Excerpted via cross-pane drag".into();
                    let mut node = Node::new("study.card", canvas_pos, card)
                        .with_sizing(NodeSizing::fixed_width(256.0));
                    let anchor = match intent {
                        DropIntent::AsChild { parent, side } => {
                            node.branch_parent = Some(parent);
                            node.branch_side = side;
                            node.sibling_order = next_child_sibling_order(graph, Some(parent));
                            Some(parent)
                        }
                        DropIntent::InsertSibling {
                            parent,
                            before_node,
                            after_node,
                            sibling_order,
                            ..
                        } => {
                            node.branch_parent = parent;
                            node.sibling_order = sibling_order;
                            parent.or(before_node).or(after_node)
                        }
                        DropIntent::InsideContainer { container } => {
                            if !graph
                                .nodes
                                .get(&container)
                                .is_some_and(|frame| frame.is_container && !frame.hidden)
                            {
                                return Err(CommitError::Validation(format!(
                                    "Frame {container} is unavailable"
                                )));
                            }
                            node.container = Some(container);
                            node.expand_container = true;
                            None
                        }
                        DropIntent::Canvas { pos } => {
                            node.pos = pos;
                            None
                        }
                        _ => {
                            return Err(CommitError::Validation("Unsupported excerpt drop".into()));
                        }
                    };
                    if let Some(parent) = node.branch_parent {
                        crate::model::study_card(graph, parent)?;
                    }
                    let size = self.card_measurer.measure(&node);
                    let inside_frame = node.container.is_some();
                    let id = graph.add_node(node);
                    if let DropIntent::InsertSibling {
                        parent,
                        before_node,
                        after_node,
                        ..
                    } = intent
                    {
                        insert_sibling_in_order(graph, parent, id, before_node, after_node);
                    }
                    if anchor.is_some() {
                        sync_structural_edges(graph);
                        layout
                            .reflow_and_fit(graph, anchor, Some((id, size)))
                            .map_err(|error| CommitError::Validation(error.to_string()))?;
                    } else if inside_frame {
                        let fits = layout.fit_changes(graph, Some((id, size)));
                        apply_geometry_changes(graph, fits);
                    }
                    Ok(id)
                });
                if result.is_ok() {
                    cx.notify();
                }
                result
            })
        };
        self.status_banner = match result {
            Ok(node) => {
                self.animate_canvas_from_snapshot(&before, cx);
                self.canvas
                    .update(cx, |canvas, cx| canvas.select_node(Some(node), cx));
                if matches!(intent, DropIntent::MergeInto { .. }) {
                    format!("Merged excerpt “{}” and kept its citation.", payload.title)
                } else {
                    format!("Added linked excerpt “{}”.", payload.title)
                }
            }
            Err(error) => format!("Could not drop the excerpt. {error}"),
        };
        cx.notify();
    }

    fn quick_add_excerpt(
        &mut self,
        passage: ReaderPassage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (parent, fallback_pos) = {
            let store = self.store.read(cx);
            let graph = store.graph();
            let pick = self
                .active_node
                .filter(|id| graph.nodes.get(id).is_some_and(|n| !n.is_container))
                .or_else(|| {
                    graph
                        .nodes
                        .get(&self.root_id)
                        .filter(|n| !n.is_container)
                        .map(|_| self.root_id)
                })
                .or_else(|| {
                    graph
                        .nodes
                        .iter()
                        .find(|(_, n)| !n.is_container && n.branch_parent.is_none())
                        .map(|(&id, _)| id)
                })
                .or_else(|| {
                    graph
                        .nodes
                        .iter()
                        .find(|(_, n)| !n.is_container)
                        .map(|(&id, _)| id)
                });
            let pos = pick
                .and_then(|id| graph.nodes.get(&id))
                .map(|n| CanvasPoint::new(n.pos.x + 280.0, n.pos.y))
                .unwrap_or_else(|| {
                    let c = self.canvas.read(cx);
                    let vp_size = c.viewport_size();
                    c.viewport()
                        .canvas_point_at_screen(jellyflow::ViewPoint::new(
                            vp_size.width * 0.5,
                            vp_size.height * 0.5,
                        ))
                        .unwrap_or_default()
                });
            (pick, pos)
        };
        let payload = ExternalDragPayload::new(passage.id, passage.title, passage.quote)
            .with_source_ref(passage.page_ref);
        let intent = match (self.canvas_mode, parent) {
            (CanvasMode::Mindmap, Some(parent_id)) => DropIntent::AsChild {
                parent: parent_id,
                side: BranchSide::Auto,
            },
            _ => DropIntent::Canvas { pos: fallback_pos },
        };
        self.handle_excerpt_drop(&payload, intent, fallback_pos, window, cx);
    }

    fn apply_mindmap_layout(
        &mut self,
        mode: ActiveLayout,
        animate: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.layout.borrow_mut().study.mode = mode;
        let root = self.root_id;
        let compute = move |source: &StudyStore, view: &jellyflow::CanvasView| {
            let layout = StudyLayout {
                root,
                mode,
                sizes: view.measured_node_sizes(),
            };
            layout.layout_changes(source.graph(), None, None)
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
        cx.notify();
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
        self.canvas
            .update(cx, |canvas, cx| canvas.set_profile(mode.profile(), cx));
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

    fn toggle_theme(&mut self, cx: &mut Context<Self>) {
        let next = !self.dark_mode.get();
        self.dark_mode.set(next);
        self.canvas.update(cx, |c, cx| {
            let mut app = *c.appearance();
            app.theme = if next {
                CanvasTheme::dark()
            } else {
                CanvasTheme::light()
            };
            c.set_appearance(app, cx);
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

    fn linked_passage_map(&self, cx: &App) -> FxHashMap<String, NodeId> {
        let mut map = FxHashMap::default();
        for (&id, node) in &self.store.read(cx).graph().nodes {
            for pid in node.data.passage_ids() {
                map.entry(pid.to_owned()).or_insert(id);
            }
        }
        map
    }

    fn active_passage_ids(&self, cx: &App) -> FxHashSet<String> {
        let mut set = FxHashSet::default();
        if let Some(nid) = self.active_node
            && let Some(node) = self.store.read(cx).graph().nodes.get(&nid)
        {
            for pid in node.data.passage_ids() {
                set.insert(pid.to_owned());
            }
        }
        set
    }

    fn render_toolbar(&self, _window: &mut Window, cx: &mut Context<Self>) -> gpui_kit::Div {
        let dark = self.dark_mode.get();
        let bar_bg = if dark {
            hsla(0.62, 0.20, 0.13, 1.0)
        } else {
            hsla(0.0, 0.0, 1.0, 1.0)
        };
        let border = if dark {
            hsla(0.62, 0.16, 0.24, 1.0)
        } else {
            hsla(0.60, 0.16, 0.88, 1.0)
        };
        let text = if dark {
            hsla(0.0, 0.0, 0.93, 1.0)
        } else {
            hsla(0.62, 0.26, 0.18, 1.0)
        };

        let (tool_mode, zoom, lod, focus_root, can_undo, can_redo) = {
            let c = self.canvas.read(cx);
            let eng = c.engine();
            let store = self.store.read(cx);
            let zoom = c.viewport().zoom;
            (
                eng.tool_mode(),
                zoom,
                c.render_options().resolve_lod(zoom),
                eng.view().focus_root(),
                store.document().can_undo(),
                store.document().can_redo(),
            )
        };
        let lod_label = match lod {
            NodeLod::Full => "FULL",
            NodeLod::Compact => "COMPACT",
            NodeLod::Overview => "OVERVIEW",
        };
        let focus_title = focus_root.and_then(|id| {
            self.store
                .read(cx)
                .graph()
                .nodes
                .get(&id)
                .map(|n| n.data.title.clone())
        });

        let active_tag = self.active_tag.borrow().clone();
        let active_layout = self.layout.borrow().study.mode;

        div()
            .min_h(px(46.0))
            .w_full()
            .flex_none()
            .bg(bar_bg)
            .border_b_1()
            .border_color(border)
            .px(px(14.0))
            .py(px(6.0))
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            // Left: Brand + Active Tag Filter / Focus Breadcrumb
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        div()
                            .px(px(9.0))
                            .py(px(4.0))
                            .rounded(px(7.0))
                            .bg(hsla(0.64, 0.72, 0.52, 1.0))
                            .text_size(px(12.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(hsla(0.0, 0.0, 1.0, 1.0))
                            .child("Jellyflow Study Studio"),
                    )
                    .when_some(active_tag, |row, tag| {
                        let tag_click = tag.clone();
                        row.child(
                            div()
                                .id("clear-tag-filter")
                                .px(px(7.5))
                                .py(px(3.0))
                                .rounded(px(99.0))
                                .bg(hsla(0.50, 0.65, 0.42, 1.0))
                                .text_size(px(10.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(hsla(0.0, 0.0, 1.0, 1.0))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.toggle_tag_filter(tag_click.clone(), window, cx);
                                }))
                                .child(format!("#{tag} ×")),
                        )
                    })
                    .when_some(focus_title, |row, title| {
                        row.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .max_w(px(144.0))
                                        .text_ellipsis()
                                        .text_size(px(11.5))
                                        .text_color(hsla(0.62, 0.14, 0.55, 1.0))
                                        .child(format!("Focus / {title}")),
                                )
                                .child(
                                    toolbar_btn("exit-focus", "Exit Focus", true, dark).on_click(
                                        cx.listener(|this, _, window, cx| {
                                            this.canvas.update(cx, |c, cx| {
                                                c.set_focus_root(None, true, window, cx);
                                            });
                                            this.status_banner = "Exited focus hoist mode.".into();
                                            cx.notify();
                                        }),
                                    ),
                                ),
                        )
                    }),
            )
            .child(
                div().flex().items_center().gap(px(4.0)).children(
                    [
                        (
                            "mode-spatial",
                            "Spatial Hypertext",
                            CanvasMode::SpatialHypertext,
                        ),
                        ("mode-mindmap", "Mindmap", CanvasMode::Mindmap),
                    ]
                    .map(|(id, label, mode)| {
                        toolbar_btn(id, label, self.canvas_mode == mode, dark).on_click(
                            cx.listener(move |this, _, _, cx| this.set_canvas_mode(mode, cx)),
                        )
                    }),
                ),
            )
            // Center: Tools + Layout modes + Obstacle Routing + Undo/Redo
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        toolbar_btn("tool-select", "Select", tool_mode == ToolMode::Select, dark)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.canvas
                                    .update(cx, |c, cx| c.set_tool_mode(ToolMode::Select, cx));
                                cx.notify();
                            })),
                    )
                    .child(
                        toolbar_btn("tool-hand", "Hand", tool_mode == ToolMode::Hand, dark)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.canvas
                                    .update(cx, |c, cx| c.set_tool_mode(ToolMode::Hand, cx));
                                cx.notify();
                            })),
                    )
                    .child(
                        toolbar_btn("tool-connect", "Link", tool_mode == ToolMode::Connect, dark)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.canvas
                                    .update(cx, |c, cx| c.set_tool_mode(ToolMode::Connect, cx));
                                cx.notify();
                            })),
                    )
                    .child(
                        toolbar_btn("tool-lasso", "Lasso", tool_mode == ToolMode::Lasso, dark)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.canvas
                                    .update(cx, |c, cx| c.set_tool_mode(ToolMode::Lasso, cx));
                                cx.notify();
                            })),
                    )
                    .child(div().w(px(1.0)).h(px(18.0)).bg(border).mx(px(2.0)))
                    .child(
                        toolbar_btn(
                            "layout-bilateral",
                            "Bilateral",
                            active_layout == ActiveLayout::Bilateral,
                            dark,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.apply_mindmap_layout(ActiveLayout::Bilateral, true, window, cx);
                        })),
                    )
                    .child(
                        toolbar_btn(
                            "layout-right",
                            "Right",
                            active_layout == ActiveLayout::Right,
                            dark,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.apply_mindmap_layout(ActiveLayout::Right, true, window, cx);
                        })),
                    )
                    .child(
                        toolbar_btn(
                            "layout-outline",
                            "Outline",
                            active_layout == ActiveLayout::Outline,
                            dark,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.apply_mindmap_layout(ActiveLayout::Outline, true, window, cx);
                        })),
                    )
                    .child(
                        toolbar_btn(
                            "layout-shoal",
                            "Shoal DAG",
                            active_layout == ActiveLayout::ShoalDag,
                            dark,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.apply_mindmap_layout(ActiveLayout::ShoalDag, true, window, cx);
                        })),
                    )
                    .child(div().w(px(1.0)).h(px(18.0)).bg(border).mx(px(2.0)))
                    .child(
                        toolbar_btn(
                            "route-obstacles",
                            "Ortho Links",
                            self.obstacle_routing_on,
                            dark,
                        )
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
                    .child(div().w(px(1.0)).h(px(18.0)).bg(border).mx(px(2.0)))
                    .child(
                        toolbar_btn("undo", "Undo", false, dark)
                            .opacity(if can_undo { 1.0 } else { 0.45 })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.canvas.update(cx, |c, cx| {
                                    let _ = c.undo(window, cx);
                                });
                                cx.notify();
                            })),
                    )
                    .child(
                        toolbar_btn("redo", "Redo", false, dark)
                            .opacity(if can_redo { 1.0 } else { 0.45 })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.canvas.update(cx, |c, cx| {
                                    let _ = c.redo(window, cx);
                                });
                                cx.notify();
                            })),
                    ),
            )
            .child(self.render_camera_tools(dark, cx))
            // Right: LOD + Zoom + Grid + Theme
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .child(
                        div()
                            .px(px(7.0))
                            .py(px(3.0))
                            .rounded(px(6.0))
                            .bg(if dark {
                                hsla(0.62, 0.24, 0.22, 1.0)
                            } else {
                                hsla(0.60, 0.26, 0.94, 1.0)
                            })
                            .text_size(px(10.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(text)
                            .child(format!("{lod_label} · {}%", (zoom * 100.0).round() as i32)),
                    )
                    .child(
                        toolbar_btn("zoom-out", "−", false, dark).on_click(cx.listener(
                            |this, _, window, cx| {
                                this.canvas.update(cx, |c, cx| {
                                    c.zoom_by(
                                        1.0 / 1.25,
                                        Some(ViewportTransition::FAST),
                                        window,
                                        cx,
                                    );
                                });
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        toolbar_btn("zoom-fit", "Fit", false, dark).on_click(cx.listener(
                            |this, _, window, cx| {
                                this.canvas.update(cx, |c, cx| {
                                    c.fit_view(42.0, Some(ViewportTransition::FAST), window, cx);
                                });
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        toolbar_btn("zoom-in", "+", false, dark).on_click(cx.listener(
                            |this, _, window, cx| {
                                this.canvas.update(cx, |c, cx| {
                                    c.zoom_by(1.25, Some(ViewportTransition::FAST), window, cx);
                                });
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        toolbar_btn("grid", "Grid", false, dark).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.cycle_grid(cx);
                            },
                        )),
                    )
                    .child(
                        toolbar_btn("theme", if dark { "Light" } else { "Dark" }, false, dark)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_theme(cx);
                            })),
                    ),
            )
    }

    fn render_reader_pane(&self, _window: &mut Window, cx: &mut Context<Self>) -> gpui_kit::Div {
        let dark = self.dark_mode.get();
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

        let linked = self.linked_passage_map(cx);
        let active_pids = self.active_passage_ids(cx);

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
                    .px(px(14.0))
                    .py(px(11.0))
                    .bg(header_bg)
                    .border_b_1()
                    .border_color(border)
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_size(px(10.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(AccentColor::Indigo.stripe(dark))
                            .child("SOURCE DOCUMENT · DRAG EXCERPTS TO MINDMAP"),
                    )
                    .child(
                        div()
                            .text_size(px(13.5))
                            .font_weight(FontWeight::BOLD)
                            .text_color(title_col)
                            .child("Spatial Knowledge Engines (v1)"),
                    ),
            )
            // Scrollable passages list
            .child(
                div()
                    .id("reader-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p(px(12.0))
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .children(self.passages.iter().enumerate().map(|(ix, passage)| {
                        let linked_node = linked.get(&passage.id).copied();
                        let is_active = active_pids.contains(&passage.id);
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
                            .p(px(10.0))
                            .rounded(px(9.0))
                            .bg(if is_active {
                                passage.accent.tint(dark)
                            } else if dark {
                                hsla(0.62, 0.16, 0.16, 1.0)
                            } else {
                                hsla(0.0, 0.0, 1.0, 0.96)
                            })
                            .border(px(if is_active { 1.75 } else { 1.0 }))
                            .border_color(if is_active { stripe } else { border })
                            .flex()
                            .items_stretch()
                            .gap(px(9.0))
                            .cursor_grab()
                            .on_drag(p_drag, move |payload, _, _, cx| {
                                cx.new(|_| DragPassageGhost::new(payload.clone(), accent, dark))
                            })
                            .when_some(linked_node, |card, target_node| {
                                card.on_click(cx.listener(move |this, _, window, cx| {
                                    this.canvas.update(cx, |c, cx| {
                                        c.focus_node(
                                            target_node,
                                            true,
                                            Some(ViewportTransition::FAST),
                                            window,
                                            cx,
                                        );
                                    });
                                    cx.notify();
                                }))
                            })
                            .child(
                                div()
                                    .flex_none()
                                    .w(px(3.0))
                                    .rounded_full()
                                    .bg(stripe),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(5.0))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(6.0))
                                            .child(
                                                div()
                                                    .text_size(px(10.0))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(stripe)
                                                    .child(format!(
                                                        "{} · {}",
                                                        passage.page_ref, passage.section
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .id(("excerpt-btn", ix))
                                                    .px(px(6.0))
                                                    .py(px(2.0))
                                                    .rounded(px(5.0))
                                                    .bg(if linked_node.is_some() {
                                                        passage.accent.pill_bg(dark)
                                                    } else {
                                                        stripe
                                                    })
                                                    .text_size(px(9.5))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(if linked_node.is_some() {
                                                        stripe
                                                    } else {
                                                        hsla(0.0, 0.0, 1.0, 1.0)
                                                    })
                                                    .cursor_pointer()
                                                    .on_click(cx.listener({
                                                        let passage = passage.clone();
                                                        move |this, _, window, cx| {
                                                            cx.stop_propagation();
                                                            if let Some(nid) = linked_node {
                                                                this.canvas.update(cx, |c, cx| {
                                                                    c.focus_node(
                                                                        nid,
                                                                        true,
                                                                        Some(ViewportTransition::FAST),
                                                                        window,
                                                                        cx,
                                                                    );
                                                                });
                                                            } else {
                                                                this.quick_add_excerpt(
                                                                    passage.clone(),
                                                                    window,
                                                                    cx,
                                                                );
                                                            }
                                                        }
                                                    }))
                                                    .child(if linked_node.is_some() {
                                                        "Jump"
                                                    } else {
                                                        "+ Excerpt"
                                                    }),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(title_col)
                                            .child(passage.title.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .line_height(px(15.5))
                                            .text_color(muted)
                                            .child(passage.quote.clone()),
                                    ),
                            )
                    })),
            )
    }

    fn render_outline_pane(&self, _window: &mut Window, cx: &mut Context<Self>) -> gpui_kit::Div {
        let dark = self.dark_mode.get();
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
                    .py(px(11.0))
                    .bg(header_bg)
                    .border_b_1()
                    .border_color(border)
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(11.0))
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
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p(px(8.0))
                    .flex()
                    .flex_col()
                    .gap(px(3.0))
                    .children(outline.into_iter().enumerate().filter_map(|(ix, row)| {
                        let store = self.store.read(cx);
                        let node = store.graph().nodes.get(&row.node)?;
                        if node.is_container {
                            return None;
                        }
                        let card_title = node.data.title.clone();
                        let accent = node.data.accent.stripe(dark);
                        let is_selected = selected_nodes.contains(&row.node);
                        let node_id = row.node;
                        let indent = (row.depth as f32 * 14.0).min(70.0);

                        Some(
                            div()
                                .id(("outline-row", ix))
                                .pl(px(8.0 + indent))
                                .pr(px(8.0))
                                .py(px(5.5))
                                .rounded(px(6.0))
                                .bg(if is_selected {
                                    node.data.accent.pill_bg(dark)
                                } else {
                                    hsla(0.0, 0.0, 0.0, 0.0)
                                })
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.canvas.update(cx, |c, cx| {
                                        c.focus_node(
                                            node_id,
                                            true,
                                            Some(ViewportTransition::FAST),
                                            window,
                                            cx,
                                        );
                                    });
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .id(("outline-chevron", ix))
                                        .w(px(14.0))
                                        .text_size(px(10.0))
                                        .text_color(muted)
                                        .when(row.has_children, |d| {
                                            d.on_click(cx.listener(move |this, _, window, cx| {
                                                cx.stop_propagation();
                                                this.canvas.update(cx, |c, cx| {
                                                    c.toggle_collapse(node_id, window, cx);
                                                });
                                                cx.notify();
                                            }))
                                            .child(if row.collapsed { "▸" } else { "▾" })
                                        }),
                                )
                                .child(div().w(px(7.0)).h(px(7.0)).rounded_full().bg(accent))
                                .child(
                                    div()
                                        .flex_1()
                                        .text_size(px(11.5))
                                        .font_weight(if row.depth == 0 || is_selected {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::NORMAL
                                        })
                                        .text_color(text)
                                        .child(card_title),
                                )
                                .when(row.collapsed_descendant_count > 0, |d| {
                                    d.child(
                                        div()
                                            .px(px(5.0))
                                            .py(px(1.0))
                                            .rounded(px(99.0))
                                            .bg(hsla(0.08, 0.86, 0.50, 1.0))
                                            .text_size(px(9.0))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(hsla(0.0, 0.0, 1.0, 1.0))
                                            .child(format!("+{}", row.collapsed_descendant_count)),
                                    )
                                }),
                        )
                    })),
            )
    }

    fn render_status_bar(&self, _cx: &App) -> gpui_kit::Div {
        let dark = self.dark_mode.get();
        div()
            .h(px(26.0))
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
                    .child(self.status_banner.clone()),
            )
            .child(
                div()
                    .text_size(px(10.0))
                    .text_color(if dark {
                        hsla(0.60, 0.10, 0.58, 1.0)
                    } else {
                        hsla(0.62, 0.12, 0.52, 1.0)
                    })
                    .child(
                        "Space+Drag: Pan · Ctrl+Wheel: Zoom · F: Fold · Enter: Focus · Esc: Cancel",
                    ),
            )
    }
}

impl Render for StudyCanvasWorkspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let toolbar = self.render_toolbar(window, cx);
        let reader = self.render_reader_pane(window, cx);
        let outline = self.render_outline_pane(window, cx);
        let status = self.render_status_bar(cx);
        let offscreen = self.canvas.read(cx).is_content_offscreen();
        let dark = self.dark_mode.get();

        div()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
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
                                .size(px(330.0))
                                .size_range(px(230.0)..px(480.0))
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
                                                    this.canvas.update(cx, |canvas, cx| {
                                                        canvas.back_to_content(
                                                            Some(ViewportTransition::FAST),
                                                            window,
                                                            cx,
                                                        );
                                                    });
                                                    cx.notify();
                                                })),
                                            ),
                                        )
                                    })
                                    .when_some(self.search.as_ref(), |pane, search| {
                                        pane.child(self.render_search(search, cx))
                                    })
                                    .when_some(self.context_menu, |pane, req| {
                                        pane.child(self.render_context_menu(req, cx))
                                    }),
                            ),
                        )
                        .child(
                            resizable_panel()
                                .size(px(250.0))
                                .size_range(px(180.0)..px(380.0))
                                .child(outline),
                        ),
                ),
            )
            .child(status)
    }
}

// ---------------------------------------------------------------------------
// Pure Graph Maintenance & Tri-Axis Layout Helpers
// ---------------------------------------------------------------------------

/// Places `new_id` strictly between `before_node` and `after_node` in `parent`'s sibling order,
/// renormalizing sibling orders cleanly (`10, 20, 30, ...`) whenever integer gaps collide.
fn insert_sibling_in_order(
    graph: &mut Graph<StudyCard, (), ()>,
    parent: Option<NodeId>,
    new_id: NodeId,
    before_node: Option<NodeId>,
    after_node: Option<NodeId>,
) {
    let mut siblings: Vec<(i64, NodeId)> = graph
        .nodes
        .iter()
        .filter(|(id, n)| **id != new_id && n.branch_parent == parent)
        .map(|(&id, n)| (n.sibling_order, id))
        .collect();
    siblings.sort_by_key(|&(ord, id)| (ord, id));

    let mut ordered: Vec<NodeId> = siblings.into_iter().map(|(_, id)| id).collect();
    // `before_node` is the sibling immediately preceding the slot; `after_node` immediately follows.
    let insert_idx = if let Some(before) = before_node
        && let Some(pos) = ordered.iter().position(|&id| id == before)
    {
        pos + 1
    } else if let Some(after) = after_node
        && let Some(pos) = ordered.iter().position(|&id| id == after)
    {
        pos
    } else {
        ordered.len()
    };
    ordered.insert(insert_idx, new_id);

    for (ix, id) in ordered.into_iter().enumerate() {
        if let Some(node) = graph.nodes.get_mut(&id) {
            node.sibling_order = (ix as i64 + 1) * 10;
        }
    }
}

fn toolbar_btn(
    id: &'static str,
    label: &'static str,
    active: bool,
    dark: bool,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id(id)
        .px(px(8.0))
        .py(px(4.0))
        .rounded(px(6.0))
        .bg(if active {
            hsla(0.64, 0.72, 0.52, 1.0)
        } else if dark {
            hsla(0.62, 0.18, 0.20, 1.0)
        } else {
            hsla(0.60, 0.18, 0.94, 1.0)
        })
        .text_size(px(11.0))
        .font_weight(if active {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .text_color(if active {
            hsla(0.0, 0.0, 1.0, 1.0)
        } else if dark {
            hsla(0.0, 0.0, 0.88, 1.0)
        } else {
            hsla(0.62, 0.22, 0.24, 1.0)
        })
        .cursor_pointer()
        .child(label)
}

#[cfg(test)]
mod tests {
    use super::*;
    use jellyflow::CanvasSize;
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
        assert!(!chrome::rename_card(&mut seed.store, card, "   ").unwrap());
        assert!(!seed.store.document().can_undo());

        assert!(chrome::rename_card(&mut seed.store, card, "  Close reading  ").unwrap());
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
        let edge = original
            .edges
            .values()
            .find(|edge| edge.kind == EdgeKind::Structural && edge.source == seed.root_id)
            .expect("root has a branch link");
        let child = &original.nodes[&edge.target];
        let middle = seed
            .store
            .document_mut()
            .transaction(|tx| chrome::insert_topic_on_link(tx, edge.id, CanvasPoint::default()))
            .unwrap()
            .0;
        let graph = seed.store.graph();
        assert_eq!(graph.nodes[&middle].branch_parent, Some(edge.source));
        assert_eq!(graph.nodes[&middle].sibling_order, child.sibling_order);
        assert_eq!(graph.nodes[&middle].branch_side, child.branch_side);
        assert_eq!(graph.nodes[&edge.target].branch_parent, Some(middle));
        assert!(!graph.edges.contains_key(&edge.id));
        for (source, target) in [(edge.source, middle), (middle, edge.target)] {
            assert!(
                graph
                    .edges
                    .values()
                    .any(|edge| edge.kind == EdgeKind::Structural
                        && edge.source == source
                        && edge.target == target)
            );
        }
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
        .with_sizing(NodeSizing::fixed(120.0, 80.0))
    }

    fn estimated_size(node: &Node<StudyCard>) -> CanvasSize {
        node.sizing.resolve(None, CanvasSize::new(256.0, 160.0))
    }

    fn drag_with_study_hook(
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
        engine.dispatch_with_hook(
            store,
            CanvasInput::PointerUp(sample(end, 0.2, alt)),
            context,
            |source, event, batch| {
                source
                    .prepare_drop(event, batch, layout, estimated_size)
                    .map(|_| ())
            },
        )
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
        let old_branch = graph.add_edge(make_structural_edge(title_only, child));

        let original = graph.clone();
        let mut store = StudyStore::new(graph);
        let layout = StudyLayout::new(target);
        let mut engine = CanvasEngine::new(CanvasMode::Mindmap.profile());
        let mut selection = Selection::default();
        selection.select_node(title_only, SelectionMode::Replace);
        selection.select_node(excerpt, SelectionMode::Add);
        engine.set_selection(&store, selection);
        let effects = drag_with_study_hook(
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
        assert!(!merged.edges.contains_key(&old_branch));
        assert!(
            merged
                .edges
                .values()
                .any(|e| e.kind == EdgeKind::Structural && e.source == target && e.target == child)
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
        let store = StudyStore::new(graph);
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
            let request = CanvasEvent::DropRequested {
                preview: DropPreview::new(
                    DropIntent::MergeInto {
                        target: destination,
                    },
                    Some(destination),
                    None,
                ),
                drag_roots: dragged.clone(),
                dragging_nodes: dragged,
                external_payload_id: None,
            };
            let mut batch = ChangeBatch::default();
            assert!(
                store
                    .prepare_drop(&request, &mut batch, &layout, estimated_size)
                    .is_err()
            );
            assert!(batch.is_empty());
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
        let mut engine = CanvasEngine::new(CanvasMode::Mindmap.profile());
        let effects = drag_with_study_hook(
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
        frame_node.sizing = NodeSizing::fixed(230.0, 185.0);
        let frame = graph.add_node(frame_node);
        let mut target_node = card("New parent", 405.0, 115.0);
        target_node.container = Some(frame);
        let parent = graph.add_node(target_node);
        let old_parent = graph.add_node(card("Old parent", 70.0, 382.0));
        let mut moved_node = card("Child", 80.0, 102.0).with_branch_parent(old_parent, 10);
        moved_node.expand_container = true;
        let moved = graph.add_node(moved_node);
        let edge = graph.add_edge(make_structural_edge(old_parent, moved));
        let reference = graph.add_edge(Edge::reference(moved, old_parent));
        let original = graph.clone();
        let mut store = StudyStore::new(graph);
        let mut engine = CanvasEngine::new(CanvasMode::Mindmap.profile());
        let effects = drag_with_study_hook(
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
        assert!(!dropped.edges.contains_key(&edge));
        assert!(
            dropped
                .edges
                .values()
                .any(|edge| edge.kind == EdgeKind::Structural
                    && edge.source == parent
                    && edge.target == moved)
        );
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

        insert_sibling_in_order(&mut graph, Some(parent), mid_id, Some(a_id), Some(b_id));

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
