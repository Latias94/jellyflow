//! Three-pane reading + spatial mindmap + synchronized outline workspace.

mod chrome;

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::rc::Rc;

use gpui_kit::base::input::{InputEvent, InputState};
use gpui_kit::component::resizable::{h_resizable, resizable_panel};
use gpui_kit::{
    App, AppContext as _, Context, Entity, Focusable as _, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _, Window,
    div, hsla, prelude::FluentBuilder as _, px,
};
use jellyflow::{
    BranchSide, CanvasEvent, CanvasPoint, CanvasSize, ContextMenuRequest, DropIntent, EdgeId,
    EdgeKind, EdgeRoute, EmphasisMode, Graph, GraphChange, Node, NodeId, NodeLod, NodeSizing,
    ToolMode, ViewportTransition,
};
use jellyflow_gpui::{
    CanvasAppearance, CanvasTheme, ExternalDragPayload, FlowCanvas, FlowCanvasEvent, GridStyle,
    MiniMapNodeStyle, edge_hover_action_renderer, minimap_style_resolver,
    selection_overlay_renderer,
};
use jellyflow_layout::{
    GroupPadding, LayoutAlgorithm, LayoutOptions, LayoutResult, LayoutSpacing, MindMapMode,
    fit_containers_to_members, fit_containers_with_sizes, layout, layout_mindmap_tree,
    route_obstacles_into_changes,
};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::cards::{
    ActiveTagCell, CardInteractions, DragPassageGhost, ThemeModeCell, build_study_card_renderer,
};
use crate::model::{
    AccentColor, ReaderPassage, StudyCard, StudyStore, build_initial_study_workspace,
    make_structural_edge,
};
use chrome::CardSearch;

const CONTAINER_PADDING: GroupPadding = GroupPadding {
    top: 60.0,
    right: 24.0,
    bottom: 22.0,
    left: 24.0,
};

const MINDMAP_SPACING: LayoutSpacing = LayoutSpacing {
    nodesep: 34.0,
    ranksep: 86.0,
    edgesep: 22.0,
};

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
enum ActiveLayout {
    Bilateral,
    Right,
    Outline,
    ShoalDag,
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
    active_layout: ActiveLayout,
    obstacle_routing_on: bool,
    dark_mode: ThemeModeCell,
    status_banner: String,
    initial_settle_pass: u8,
    pending_reflow_anchor: Option<NodeId>,
    pending_container_fit: bool,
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
        let canvas = cx.new(|cx| {
            FlowCanvas::new("study-flow-canvas", store.clone(), renderer, cx)
                .with_mindmap_preset()
                .with_appearance(appearance)
                .with_context_menu(true)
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
            active_layout: ActiveLayout::Bilateral,
            obstacle_routing_on: false,
            dark_mode,
            status_banner: "Drag passages onto the mindmap · Right-click for actions · F2 renames the selected card.".into(),
            initial_settle_pass: 0,
            pending_reflow_anchor: None,
            pending_container_fit: false,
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
                if self.initial_settle_pass < 2 {
                    let (measured_count, total_nodes) = {
                        let c = self.canvas.read(cx);
                        let store = self.store.read(cx);
                        (
                            c.engine().view.measured_node_sizes().len(),
                            store.graph().nodes.len(),
                        )
                    };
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
                    return;
                }
                if let Some(anchor) = self.pending_reflow_anchor.take() {
                    self.reflow_mindmap(Some(anchor), window, cx);
                }
                if self.pending_container_fit {
                    self.pending_container_fit = false;
                    self.refit_all_containers(cx);
                }
            }
            FlowCanvasEvent::Engine(CanvasEvent::SelectionChanged { selection, .. }) => {
                self.active_node = selection.nodes.iter().next().copied();
                cx.notify();
            }
            FlowCanvasEvent::Engine(CanvasEvent::NodeDoubleClicked { node, .. }) => {
                let has_children = {
                    let c = self.canvas.read(cx);
                    !c.engine().view.branch_children(Some(*node)).is_empty()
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
                dragged_nodes,
                external_payload_id,
            }) => {
                if external_payload_id.is_none() {
                    match preview.intent {
                        DropIntent::MergeInto { target } => {
                            self.merge_cards_into(dragged_nodes, target, window, cx);
                        }
                        DropIntent::AsChild { parent, .. } => {
                            self.sync_edges_and_reflow(Some(parent), window, cx);
                        }
                        DropIntent::InsertSibling { parent, .. } => {
                            self.sync_edges_and_reflow(parent, window, cx);
                        }
                        DropIntent::InsideContainer { .. } => {
                            self.refit_all_containers(cx);
                        }
                        _ => {}
                    }
                }
                cx.notify();
            }
            FlowCanvasEvent::ExternalDrop {
                payload,
                intent,
                canvas_pos,
            } => {
                self.handle_excerpt_drop(payload, *intent, *canvas_pos, window, cx);
            }
            FlowCanvasEvent::GraphMutated => {
                self.reconcile_selection_after_mutation(cx);
                cx.notify();
            }
            FlowCanvasEvent::MutationRejected(report) => {
                self.status_banner = format!(
                    "Graph update rejected: {}",
                    report.error.as_deref().unwrap_or("policy check failed")
                );
                cx.notify();
            }
            _ => {}
        }
    }

    fn settle_initial_state(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Re-pack with real GPUI DirectWrite measured card heights so zero overlap occurs.
        self.apply_mindmap_layout(ActiveLayout::Bilateral, None, false, window, cx);
        self.reposition_synthesis_frame_below_map(cx);
        // Reset user undo baseline cleanly in O(1) AFTER initial measured layout settles.
        self.store.update(cx, |s, src_cx| {
            s.clear_history();
            src_cx.notify();
        });
        self.canvas.update(cx, |c, cx| c.sync_now(cx));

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
                .engine()
                .view
                .selection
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
            let tree_scope = mindmap_branch_scope(store.graph(), self.root_id);
            let mut tree_bottom = f32::NEG_INFINITY;
            let mut tree_left = f32::INFINITY;
            let mut tree_right = f32::NEG_INFINITY;
            let mut frame_top = f32::INFINITY;
            let mut frame_left = f32::INFINITY;
            let mut frame_right = f32::NEG_INFINITY;
            let mut frame_nodes = Vec::new();
            for (&id, node) in &store.graph().nodes {
                let rect = eng.view.node_rect(store, id);
                if node.is_container || (node.container.is_some() && !tree_scope.contains(&id)) {
                    frame_nodes.push((id, node.pos));
                    if let Some(r) = rect {
                        frame_top = frame_top.min(r.top());
                        frame_left = frame_left.min(r.left());
                        frame_right = frame_right.max(r.right());
                    }
                } else if tree_scope.contains(&id)
                    && let Some(r) = rect
                {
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
                if s.apply_changes(&shift_changes).is_ok() {
                    src_cx.notify();
                }
            });
            self.canvas.update(cx, |c, cx| c.sync_now(cx));
        }
    }

    fn sync_edges_and_reflow(
        &mut self,
        anchor: Option<NodeId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (before, measured) = {
            let c = self.canvas.read(cx);
            let eng = c.engine();
            let store = self.store.read(cx);
            (
                eng.capture_layout_snapshot(store),
                eng.view.measured_node_sizes(),
            )
        };
        let mode = self.active_layout;
        let root_id = self.root_id;
        let mutated = self.store.update(cx, |store, src_cx| {
            let ok = store
                .mutate(|graph| {
                    sync_structural_edges_in_graph(graph);
                    apply_layout_in_graph(graph, root_id, mode, anchor, &measured);
                    fit_all_containers_in_graph(graph, &measured);
                })
                .is_ok();
            if ok {
                src_cx.notify();
            }
            ok
        });
        if mutated {
            self.animate_canvas_from_snapshot(&before, window, cx);
        }
    }

    fn refit_all_containers(&mut self, cx: &mut Context<Self>) {
        let measured = self.canvas.read(cx).engine().view.measured_node_sizes();
        self.store.update(cx, |store, src_cx| {
            let changed = store
                .mutate(|graph| fit_all_containers_in_graph(graph, &measured))
                .is_ok();
            if changed {
                src_cx.notify();
            }
        });
        self.canvas.update(cx, |c, cx| c.sync_now(cx));
    }

    fn animate_canvas_from_snapshot(
        &mut self,
        before: &FxHashMap<NodeId, CanvasPoint>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.canvas.update(cx, |c, cx| {
            let started = {
                let mut eng = c.engine_mut();
                eng.session.layout_animator_mut().reduce_motion = cx.reduce_motion();
                let store = self.store.read(cx);
                eng.sync(store);
                eng.animate_layout_from(before, store)
            };
            if started {
                // Request next frame via notify -> render schedules tick cleanly.
                let _ = window;
            }
            cx.notify();
        });
    }

    fn merge_cards_into(
        &mut self,
        dragged: &[NodeId],
        target: NodeId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let source_cards: Vec<(NodeId, StudyCard)> = {
            let store = self.store.read(cx);
            dragged
                .iter()
                .copied()
                .filter(|&id| id != target)
                .filter_map(|id| store.graph().nodes.get(&id).map(|n| (id, n.data.clone())))
                .collect()
        };
        if source_cards.is_empty() {
            return;
        }
        let (before, measured) = {
            let c = self.canvas.read(cx);
            let eng = c.engine();
            let store = self.store.read(cx);
            (
                eng.capture_layout_snapshot(store),
                eng.view.measured_node_sizes(),
            )
        };
        let mode = self.active_layout;
        let root_id = self.root_id;

        // Combine content merge, provenance preservation, deletion, structural-edge repair, and
        // immediate layout into ONE atomic Undo entry.
        let merged = self.store.update(cx, |store, src_cx| {
            let res = store.mutate(|graph| {
                let deleted_ids: FxHashSet<NodeId> =
                    source_cards.iter().map(|(id, _)| *id).collect();
                if let Some(dst_node) = graph.nodes.get_mut(&target) {
                    for (_, src_card) in &source_cards {
                        dst_node.data.merge_source_card(src_card);
                    }
                }
                // Reparent any children of deleted cards onto `target` so subtrees are preserved.
                for node in graph.nodes.values_mut() {
                    if let Some(bp) = node.branch_parent
                        && deleted_ids.contains(&bp)
                    {
                        node.branch_parent = Some(target);
                    }
                }
                for &id in &deleted_ids {
                    graph.nodes.remove(&id);
                }
                graph.edges.retain(|_, e| {
                    !deleted_ids.contains(&e.source) && !deleted_ids.contains(&e.target)
                });
                graph.ports.retain(|_, p| !deleted_ids.contains(&p.node));

                sync_structural_edges_in_graph(graph);
                apply_layout_in_graph(graph, root_id, mode, Some(target), &measured);
                fit_all_containers_in_graph(graph, &measured);
            });
            if res.is_ok() {
                src_cx.notify();
            }
            res.is_ok()
        });

        if merged {
            // Wait for GPUI to measure the taller merged card text, then perform one anchor-stable
            // follow-up reflow so neighboring siblings never overlap.
            self.pending_reflow_anchor = Some(target);
            self.animate_canvas_from_snapshot(&before, window, cx);
            self.canvas.update(cx, |c, cx| {
                c.select_node(Some(target), cx);
            });
            self.status_banner =
                "Merged card & source links into target in a single atomic Undo transaction."
                    .into();
        }
        cx.notify();
    }

    fn handle_excerpt_drop(
        &mut self,
        payload: &ExternalDragPayload,
        intent: DropIntent,
        canvas_pos: CanvasPoint,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let passage = self.passages.iter().find(|p| p.id == payload.id).cloned();
        let accent = passage.as_ref().map_or(AccentColor::Teal, |p| p.accent);
        let citation = payload
            .source_ref
            .clone()
            .unwrap_or_else(|| "Excerpt".into());

        let (before, measured) = {
            let c = self.canvas.read(cx);
            let eng = c.engine();
            let store = self.store.read(cx);
            (
                eng.capture_layout_snapshot(store),
                eng.view.measured_node_sizes(),
            )
        };
        let mode = self.active_layout;
        let root_id = self.root_id;

        // Merge directly into existing card if dropped on its center while preserving ALL sources!
        if let DropIntent::MergeInto { target } = intent {
            let merged = self.store.update(cx, |store, src_cx| {
                let res = store.mutate(|graph| {
                    if let Some(dst_node) = graph.nodes.get_mut(&target) {
                        dst_node
                            .data
                            .merge_external_excerpt(&payload.id, &citation, &payload.body);
                    }
                });
                if res.is_ok() {
                    src_cx.notify();
                }
                res.is_ok()
            });
            if merged {
                self.pending_reflow_anchor = Some(target);
                self.canvas.update(cx, |c, cx| {
                    c.sync_now(cx);
                    c.select_node(Some(target), cx);
                });
                self.status_banner = format!(
                    "Merged excerpt '{}' into card while keeping all Reader links.",
                    payload.title
                );
            }
            cx.notify();
            return;
        }

        let card = StudyCard::excerpt_card(
            payload.title.clone(),
            payload.body.clone(),
            "Excerpted via cross-pane drag",
            citation,
            payload.id.clone(),
            accent,
            &["Excerpt"],
        );
        let initial_pos = match intent {
            DropIntent::Canvas { pos } => pos,
            DropIntent::AsChild { parent, .. } => self
                .store
                .read(cx)
                .graph()
                .nodes
                .get(&parent)
                .map_or(canvas_pos, |n| CanvasPoint::new(n.pos.x + 280.0, n.pos.y)),
            _ => canvas_pos,
        };
        let mut node =
            Node::new("study.card", initial_pos, card).with_sizing(NodeSizing::fixed_width(256.0));
        let mut reflow_anchor: Option<NodeId> = None;
        let mut dropped_in_container = false;

        match intent {
            DropIntent::AsChild { parent, side } => {
                let next_order =
                    next_child_sibling_order(self.store.read(cx).graph(), Some(parent));
                node.branch_parent = Some(parent);
                node.branch_side = side;
                node.sibling_order = next_order;
                reflow_anchor = Some(parent);
            }
            DropIntent::InsertSibling {
                parent,
                sibling_order,
                ..
            } => {
                node.branch_parent = parent;
                node.sibling_order = sibling_order;
                reflow_anchor = parent;
            }
            DropIntent::InsideContainer { container } => {
                node.container = Some(container);
                node.expand_container = true;
                dropped_in_container = true;
            }
            DropIntent::Canvas { pos } => {
                node.pos = pos;
            }
            _ => {}
        }

        let created = self.store.update(cx, |store, src_cx| {
            let res = store.mutate(|graph| {
                let new_id = graph.add_node(node);
                if let DropIntent::InsertSibling {
                    parent,
                    before_node,
                    after_node,
                    ..
                } = intent
                {
                    insert_sibling_in_order(graph, parent, new_id, before_node, after_node);
                }
                sync_structural_edges_in_graph(graph);
                if reflow_anchor.is_some() {
                    let mut sizes = measured.clone();
                    sizes.insert(new_id, CanvasSize::new(256.0, 148.0));
                    apply_layout_in_graph(graph, root_id, mode, reflow_anchor, &sizes);
                }
                if dropped_in_container {
                    let mut sizes = measured.clone();
                    sizes.insert(new_id, CanvasSize::new(256.0, 148.0));
                    fit_all_containers_in_graph(graph, &sizes);
                }
                new_id
            });
            if res.is_ok() {
                src_cx.notify();
            }
            res
        });

        let new_id = match created {
            Ok(id) => id,
            Err(err) => {
                self.status_banner = format!("Could not add excerpt: {err}");
                cx.notify();
                return;
            }
        };

        if let Some(anchor) = reflow_anchor {
            self.pending_reflow_anchor = Some(anchor);
            self.animate_canvas_from_snapshot(&before, window, cx);
        } else {
            if dropped_in_container {
                self.pending_container_fit = true;
            }
            self.canvas.update(cx, |c, cx| c.sync_now(cx));
        }

        // Unify selection through `FlowCanvas::select_node` so Outline, Reader, Toolbar, and
        // `Delete`/`F` shortcuts all target the newly created excerpt card.
        self.canvas.update(cx, |c, cx| {
            c.select_node(Some(new_id), cx);
        });
        self.status_banner = format!(
            "Created linked excerpt '{}' on canvas ({}).",
            payload.title,
            match intent {
                DropIntent::AsChild { .. } => "child branch",
                DropIntent::InsertSibling { .. } => "sibling slot",
                DropIntent::InsideContainer { .. } => "inside frame",
                _ => "free canvas",
            }
        );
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
        let intent = match parent {
            Some(parent_id) => DropIntent::AsChild {
                parent: parent_id,
                side: BranchSide::Auto,
            },
            None => DropIntent::Canvas { pos: fallback_pos },
        };
        self.handle_excerpt_drop(&payload, intent, fallback_pos, window, cx);
    }

    fn reflow_mindmap(
        &mut self,
        anchor: Option<NodeId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.apply_mindmap_layout(self.active_layout, anchor, true, window, cx);
    }

    fn apply_mindmap_layout(
        &mut self,
        mode: ActiveLayout,
        anchor: Option<NodeId>,
        animate: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.active_layout = mode;
        let root_id = self.root_id;
        let compute = move |source: &StudyStore, view: &jellyflow::CanvasView| {
            let measured = view.measured_node_sizes();
            let scope = mindmap_branch_scope(source.graph(), root_id);
            if scope.is_empty() {
                return Ok::<Vec<GraphChange>, jellyflow_layout::LayoutError>(Vec::new());
            }
            let opts = build_mindmap_layout_options(
                source.graph(),
                root_id,
                mode,
                anchor,
                scope,
                measured.clone(),
            );
            let res = run_active_layout(source, mode, &opts)?;
            let mut changes = vec![res.into_move_change()];
            let fit_opts = LayoutOptions::default().with_node_sizes(measured);
            changes.extend(fit_containers_to_members(
                source,
                &res,
                &fit_opts,
                CONTAINER_PADDING,
            ));
            Ok(changes)
        };

        if animate {
            self.canvas.update(cx, |c, cx| {
                let _ = c.apply_layout_animated(window, cx, compute);
            });
        } else {
            let changes = {
                let c = self.canvas.read(cx);
                let store = self.store.read(cx);
                compute(store, &c.engine().view).unwrap_or_default()
            };
            if !changes.is_empty() {
                self.store.update(cx, |s, src_cx| {
                    if s.apply_changes(&changes).is_ok() {
                        src_cx.notify();
                    }
                });
                self.canvas.update(cx, |c, cx| c.sync_now(cx));
            }
        }
        cx.notify();
    }

    fn toggle_obstacle_routing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
            let opts = LayoutOptions::default()
                .with_node_sizes(c.engine().view.measured_node_sizes())
                .with_spacing(LayoutSpacing {
                    nodesep: 24.0,
                    ranksep: 48.0,
                    edgesep: 18.0,
                });
            route_obstacles_into_changes(store, &live_ref_edges, &opts).unwrap_or_default()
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
            let ok = s.apply_changes(&changes).is_ok();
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
        let _ = window;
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
            let zoom = eng.view.viewport.zoom;
            (
                eng.session.tool_mode(),
                zoom,
                c.render_options().resolve_lod(zoom),
                eng.view.focus_root(),
                store.can_undo(),
                store.can_redo(),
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
                            self.active_layout == ActiveLayout::Bilateral,
                            dark,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.apply_mindmap_layout(
                                ActiveLayout::Bilateral,
                                None,
                                true,
                                window,
                                cx,
                            );
                        })),
                    )
                    .child(
                        toolbar_btn(
                            "layout-right",
                            "Right",
                            self.active_layout == ActiveLayout::Right,
                            dark,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.apply_mindmap_layout(ActiveLayout::Right, None, true, window, cx);
                        })),
                    )
                    .child(
                        toolbar_btn(
                            "layout-outline",
                            "Outline",
                            self.active_layout == ActiveLayout::Outline,
                            dark,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.apply_mindmap_layout(
                                ActiveLayout::Outline,
                                None,
                                true,
                                window,
                                cx,
                            );
                        })),
                    )
                    .child(
                        toolbar_btn(
                            "layout-shoal",
                            "Shoal DAG",
                            self.active_layout == ActiveLayout::ShoalDag,
                            dark,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.apply_mindmap_layout(
                                ActiveLayout::ShoalDag,
                                None,
                                true,
                                window,
                                cx,
                            );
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
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.toggle_obstacle_routing(window, cx);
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
            (
                eng.view.build_outline_projection(),
                eng.view.selection.nodes.clone(),
            )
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

        div()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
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

/// Collects mindmap tree nodes strictly along the branch axis (`branch_parent`) without mixing
/// container membership or dragging unrelated free canvas cards into the tree.
fn mindmap_branch_scope(
    graph: &Graph<StudyCard, (), ()>,
    preferred_root: NodeId,
) -> BTreeSet<NodeId> {
    let mut children_map: FxHashMap<NodeId, Vec<NodeId>> = FxHashMap::default();
    for (&id, node) in &graph.nodes {
        if let Some(parent) = node.branch_parent
            && graph.nodes.contains_key(&parent)
        {
            children_map.entry(parent).or_default().push(id);
        }
    }

    let mut roots: Vec<NodeId> = Vec::new();
    if graph.nodes.contains_key(&preferred_root) {
        roots.push(preferred_root);
    }
    for (&id, node) in &graph.nodes {
        if !node.is_container
            && node.branch_parent.is_none()
            && children_map.contains_key(&id)
            && !roots.contains(&id)
        {
            roots.push(id);
        }
    }

    let mut scope = BTreeSet::new();
    let mut queue: VecDeque<NodeId> = roots.into_iter().collect();
    while let Some(id) = queue.pop_front() {
        if !scope.insert(id) {
            continue;
        }
        if let Some(kids) = children_map.get(&id) {
            for &child in kids {
                if !scope.contains(&child) {
                    queue.push_back(child);
                }
            }
        }
    }
    scope
}

/// Synchronizes `EdgeKind::Structural` edges with every node's `branch_parent` while leaving
/// `EdgeKind::Reference` and `EdgeKind::Flow` edges untouched.
fn sync_structural_edges_in_graph(graph: &mut Graph<StudyCard, (), ()>) {
    let mut desired: FxHashSet<(NodeId, NodeId)> = FxHashSet::default();
    for (&id, node) in &graph.nodes {
        if let Some(parent) = node.branch_parent
            && parent != id
            && graph.nodes.contains_key(&parent)
        {
            desired.insert((parent, id));
        }
    }

    let mut present: FxHashSet<(NodeId, NodeId)> = FxHashSet::default();
    graph.edges.retain(|_, edge| {
        if edge.kind != EdgeKind::Structural {
            return true;
        }
        let pair = (edge.source, edge.target);
        desired.contains(&pair) && present.insert(pair)
    });

    for (src, dst) in desired {
        if !present.contains(&(src, dst)) {
            graph.add_edge(make_structural_edge(src, dst));
        }
    }
}

fn next_child_sibling_order(graph: &Graph<StudyCard, (), ()>, parent: Option<NodeId>) -> i64 {
    graph
        .nodes
        .values()
        .filter(|n| n.branch_parent == parent)
        .map(|n| n.sibling_order)
        .max()
        .map_or(10, |max_order| max_order.saturating_add(10))
}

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

fn build_mindmap_layout_options(
    graph: &Graph<StudyCard, (), ()>,
    root_id: NodeId,
    mode: ActiveLayout,
    anchor: Option<NodeId>,
    scope: BTreeSet<NodeId>,
    measured: BTreeMap<NodeId, CanvasSize>,
) -> LayoutOptions {
    let mut opts = LayoutOptions::default()
        .with_scope(scope)
        .with_spacing(MINDMAP_SPACING)
        .with_node_sizes(measured);
    if let Some(a) = anchor.filter(|id| graph.nodes.contains_key(id)) {
        opts = opts.with_anchor_node(a);
    } else if graph.nodes.contains_key(&root_id) && mode != ActiveLayout::ShoalDag {
        opts = opts.with_anchor_node(root_id);
    }
    opts
}

fn run_active_layout<S: jellyflow::GraphSource + ?Sized>(
    source: &S,
    mode: ActiveLayout,
    opts: &LayoutOptions,
) -> Result<LayoutResult, jellyflow_layout::LayoutError> {
    match mode {
        ActiveLayout::Bilateral => layout_mindmap_tree(
            source,
            &opts.clone().with_mindmap_mode(MindMapMode::Bilateral),
        ),
        ActiveLayout::Right => {
            layout_mindmap_tree(source, &opts.clone().with_mindmap_mode(MindMapMode::Right))
        }
        ActiveLayout::Outline => layout_mindmap_tree(
            source,
            &opts.clone().with_mindmap_mode(MindMapMode::IndentOutline),
        ),
        ActiveLayout::ShoalDag => layout(source, LayoutAlgorithm::Dag, opts),
    }
}

fn apply_layout_in_graph(
    graph: &mut Graph<StudyCard, (), ()>,
    root_id: NodeId,
    mode: ActiveLayout,
    anchor: Option<NodeId>,
    measured: &BTreeMap<NodeId, CanvasSize>,
) {
    let scope = mindmap_branch_scope(graph, root_id);
    if scope.is_empty() {
        return;
    }
    let opts = build_mindmap_layout_options(graph, root_id, mode, anchor, scope, measured.clone());
    if let Ok(res) = run_active_layout(graph, mode, &opts) {
        for placed in &res.nodes {
            if let Some(node) = graph.nodes.get_mut(&placed.node) {
                node.pos = placed.pos;
            }
        }
    }
}

fn fit_all_containers_in_graph(
    graph: &mut Graph<StudyCard, (), ()>,
    measured: &BTreeMap<NodeId, CanvasSize>,
) {
    let changes = fit_containers_with_sizes(
        graph,
        measured,
        CanvasSize::new(256.0, 120.0),
        CONTAINER_PADDING,
    );
    for change in changes {
        match change {
            GraphChange::MoveNodes(moves) => {
                for (id, pos) in moves {
                    if let Some(node) = graph.nodes.get_mut(&id) {
                        node.pos = pos;
                    }
                }
            }
            GraphChange::ResizeNode { node, sizing } => {
                if let Some(target) = graph.nodes.get_mut(&node) {
                    target.sizing = sizing;
                }
            }
            _ => {}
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
        assert!(!seed.store.can_undo());

        assert!(chrome::rename_card(&mut seed.store, card, "  Close reading  ").unwrap());
        seed.store.set_nodes_muted([card], true).unwrap();
        seed.store.set_nodes_locked([card], true).unwrap();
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
        assert!(!seed.store.can_undo());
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
        assert!(!seed.store.can_undo());
    }

    #[test]
    fn merge_preserves_all_sources_and_undoes_in_one_step() {
        let mut seed = build_initial_study_workspace();
        let mut p1_node = None;
        let mut p2_node = None;
        for (&id, node) in &seed.store.graph().nodes {
            if node.data.passage_ids().any(|p| p == "p1") {
                p1_node = Some(id);
            }
            if node.data.passage_ids().any(|p| p == "p2") {
                p2_node = Some(id);
            }
        }
        let target = p1_node.expect("p1 card exists");
        let source = p2_node.expect("p2 card exists");
        let orig_count = seed.store.graph().nodes.len();
        assert!(!seed.store.can_undo());

        let src_card = seed.store.graph().nodes[&source].data.clone();
        seed.store
            .mutate(|graph| {
                graph
                    .nodes
                    .get_mut(&target)
                    .unwrap()
                    .data
                    .merge_source_card(&src_card);
                graph.nodes.remove(&source);
                graph
                    .edges
                    .retain(|_, e| e.source != source && e.target != source);
                sync_structural_edges_in_graph(graph);
            })
            .expect("atomic merge succeeds");

        let merged_sources: Vec<&str> = seed.store.graph().nodes[&target]
            .data
            .passage_ids()
            .collect();
        assert!(merged_sources.contains(&"p1"));
        assert!(merged_sources.contains(&"p2"));
        assert_eq!(seed.store.graph().nodes.len(), orig_count - 1);

        // Single Undo restores source card, target sources, and node count atomically.
        assert!(seed.store.undo());
        assert_eq!(seed.store.graph().nodes.len(), orig_count);
        assert!(seed.store.graph().nodes.contains_key(&source));
        assert_eq!(seed.store.graph().nodes[&target].data.sources.len(), 1);
        assert!(!seed.store.can_undo());
    }

    #[test]
    fn reparent_syncs_structural_edges_without_touching_references() {
        let mut seed = build_initial_study_workspace();
        let ref_edges_before: BTreeSet<EdgeId> = seed
            .store
            .graph()
            .edges
            .iter()
            .filter(|(_, e)| e.kind == EdgeKind::Reference)
            .map(|(&id, _)| id)
            .collect();
        assert_eq!(ref_edges_before.len(), 3);

        let moved = seed
            .store
            .graph()
            .nodes
            .iter()
            .find(|(_, n)| n.branch_parent == Some(seed.foldable_branch_id))
            .map(|(&id, _)| id)
            .expect("foldable branch has child");

        seed.store
            .mutate(|graph| {
                graph.nodes.get_mut(&moved).unwrap().branch_parent = Some(seed.root_id);
                sync_structural_edges_in_graph(graph);
            })
            .expect("reparent + edge sync succeeds");

        let structural_parents: Vec<NodeId> = seed
            .store
            .graph()
            .edges
            .values()
            .filter(|e| e.kind == EdgeKind::Structural && e.target == moved)
            .map(|e| e.source)
            .collect();
        assert_eq!(structural_parents, vec![seed.root_id]);

        let ref_edges_after: BTreeSet<EdgeId> = seed
            .store
            .graph()
            .edges
            .iter()
            .filter(|(_, e)| e.kind == EdgeKind::Reference)
            .map(|(&id, _)| id)
            .collect();
        assert_eq!(ref_edges_before, ref_edges_after);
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
        let mut seed = build_initial_study_workspace();
        let free_id = seed
            .store
            .add_node(Node::new(
                "study.card",
                CanvasPoint::new(1200.0, 900.0),
                StudyCard::topic("Free Floating Note", "", AccentColor::Amber),
            ))
            .expect("add free card");
        let scope = mindmap_branch_scope(seed.store.graph(), seed.root_id);
        assert!(scope.contains(&seed.root_id));
        assert!(scope.contains(&seed.foldable_branch_id));
        assert!(!scope.contains(&free_id));
    }
}
