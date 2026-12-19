//! Interactive PBR Shader Graph Studio workspace over `FlowCanvas` + `gpui-kit`.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::base::SelectableText;
use gpui_kit::base::input::{Input, InputEditorStyle, InputEvent, InputState};
use gpui_kit::{
    AppContext as _, ClipboardItem, Context, Div, Entity, FocusHandle, Focusable as _, FontWeight,
    Hsla, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render, Stateful,
    StatefulInteractiveElement as _, Styled as _, Window, div, hsla, prelude::FluentBuilder as _,
    px,
};
use jellyflow::{
    ApplyOutcome, CanvasEvent, CanvasInput, CanvasPoint, CanvasProfile, CanvasSize, CanvasView,
    ChangeBatch, CommitError, ConnectionEndpoint, ContextMenuRequest, DropCommitOutcome,
    DropIntent, DropRequest, EdgeAnchor, EdgeId, EdgeKind, EdgePathAnchor, EdgeRoute, EmphasisMode,
    GraphChange, HitTarget, InputContext, ModifiersState, Node, NodeId, NodeSizing, PointerButton,
    PointerSample, PortCapacity, PortDirection, ToolMode, ViewPoint, ViewSize, ViewportTransition,
    WireDrop,
};
use jellyflow_gpui_kit::{
    CanvasAppearance, CanvasTheme, FlowCanvas, FlowCanvasEvent, MiniMapNodeStyle,
    edge_hover_action_renderer, minimap_style_resolver, selection_overlay_renderer,
};
use jellyflow_layout::{
    ContainerFitGeometry, ContainerFitMode, ContainerFitOptions, DistributeAxis, EdgeRouteRequest,
    EdgeRouteResult, GroupPadding, LayoutAlgorithm, LayoutApplyOptions, LayoutConstraints,
    LayoutError, LayoutGeometry, LayoutRequest, LayoutSpacing, NodeAlignment, align_nodes,
    distribute_nodes, fit_containers, group_bounds_in_view, layout, route_edges,
};

use crate::model::{
    NodeTemplate, PortType, ShaderGraph, ShaderNode, ShaderNodeKind, ShaderStore,
    build_initial_shader_graph, evaluate_pbr_preview_sphere, generate_wgsl_with_diagnostics,
};
use crate::nodes::{AnimateFlowCell, build_shader_edge_style_resolver, build_shader_node_renderer};

const SPHERE_GRID_SIZE: usize = 40;
const SPHERE_CELL_PX: f32 = 4.0;

const COMMENT_PADDING: GroupPadding = GroupPadding {
    top: 48.0,
    right: 26.0,
    bottom: 24.0,
    left: 26.0,
};

/// Startup showcase mode (used interactively and for automated multi-state DX12 verification).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ShaderDemoState {
    #[default]
    Default,
    Connect,
    Cut,
    Compact,
    Animated,
    Shoal,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum WireStylePreset {
    #[default]
    Noodle,
    Taut,
    Step,
}

impl WireStylePreset {
    fn next(self) -> Self {
        match self {
            Self::Noodle => Self::Taut,
            Self::Taut => Self::Step,
            Self::Step => Self::Noodle,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Noodle => "Wire: Noodle",
            Self::Taut => "Wire: Taut",
            Self::Step => "Wire: Step",
        }
    }

    fn edge_route(self) -> EdgeRoute {
        match self {
            Self::Noodle => EdgeRoute::shader_noodle(),
            Self::Taut => EdgeRoute::shader_taut(),
            Self::Step => EdgeRoute::workflow_smooth_step(),
        }
    }
}

#[derive(Debug, Clone)]
struct QuickAddMenu {
    wire: WireDrop,
    origin_dir: PortDirection,
    origin_ty: PortType,
    templates: Vec<NodeTemplate>,
    query: String,
}

impl QuickAddMenu {
    fn filtered(&self) -> Vec<NodeTemplate> {
        let q = self.query.trim().to_ascii_lowercase();
        if q.is_empty() {
            return self.templates.clone();
        }
        self.templates
            .iter()
            .copied()
            .filter(|t| t.label().to_ascii_lowercase().contains(&q))
            .collect()
    }
}

#[derive(Default)]
struct NodeSearch {
    hits: Vec<NodeId>,
    next: usize,
}

enum StudioAction {
    Rename(NodeId),
    Mute(Vec<NodeId>, bool),
    Lock(Vec<NodeId>, bool),
    Dissolve(Vec<NodeId>),
    DeleteNodes(Vec<NodeId>),
    InsertReroute(EdgeId, ViewPoint),
    RouteWire(EdgeId),
    DeleteWire(EdgeId),
    AddNode(NodeTemplate, CanvasPoint),
    Align,
    Group,
    Layout,
    Fit,
}

pub struct ShaderGraphWorkspace {
    store: Entity<ShaderStore>,
    canvas: Entity<FlowCanvas<ShaderStore>>,
    animate_flow: AnimateFlowCell,
    wire_preset: WireStylePreset,
    selected_node: Option<NodeId>,
    quick_add: Option<QuickAddMenu>,
    quick_add_focus: FocusHandle,
    context_menu: Option<ContextMenuRequest>,
    context_menu_focus: FocusHandle,
    search: Option<NodeSearch>,
    search_input: Entity<InputState>,
    rename_input: Entity<InputState>,
    lineage_emphasis: bool,
    status_banner: String,
    initial_settle_pass: u8,
    demo_state: ShaderDemoState,
    // Anchors for CLI demo presets.
    noise_out_port: jellyflow::PortId,
    color_ramp_node: NodeId,
    cut_target_edges: Vec<EdgeId>,
    // Cached preview sphere & WGSL keyed by store revisions.
    cached_rev: (u64, u64, u64),
    cached_sphere: Vec<Option<Hsla>>,
    cached_wgsl: String,
    cached_has_cycle: bool,
    spawn_counter: usize,
}

impl ShaderGraphWorkspace {
    pub fn new(demo_state: ShaderDemoState, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let seed = build_initial_shader_graph();
        let animate_flow: AnimateFlowCell =
            Rc::new(Cell::new(demo_state == ShaderDemoState::Animated));

        let initial_rev = {
            let r = seed.store.revisions();
            (r.topology, r.geometry, r.content)
        };
        let initial_sphere = evaluate_pbr_preview_sphere(seed.store.graph(), SPHERE_GRID_SIZE);
        let initial_codegen = generate_wgsl_with_diagnostics(seed.store.graph());

        let store = cx.new(|_| seed.store);
        let search_input = cx.new(|cx| studio_input("Title, subtitle, or socket", window, cx));
        let rename_input = cx.new(|cx| studio_input("Node title", window, cx));
        let renderer = build_shader_node_renderer(rename_input.clone());
        let edge_resolver = build_shader_edge_style_resolver(animate_flow.clone());

        let minimap_resolver = minimap_style_resolver(|src: &Entity<ShaderStore>, target, cx| {
            let Some(node) = src.read(cx).graph().nodes.get(&target.node) else {
                return MiniMapNodeStyle::default();
            };
            if target.is_container {
                let is_surface =
                    node.data.title.contains("Surface") || node.data.title.contains("Shading");
                let hue = if is_surface { 0.73 } else { 0.56 };
                MiniMapNodeStyle::default()
                    .with_fill(hsla(hue, 0.34, 0.24, 0.30))
                    .with_border(hsla(hue, 0.55, 0.48, 0.65))
            } else if let ShaderNodeKind::Reroute(ty) = node.data.kind {
                MiniMapNodeStyle::default().with_fill(ty.color())
            } else {
                let c = node.data.category().badge_color();
                MiniMapNodeStyle::default().with_fill(hsla(
                    c.h,
                    c.s,
                    c.l,
                    if target.selected { 1.0 } else { 0.85 },
                ))
            }
        });

        let workspace = cx.weak_entity();
        let selection_renderer = selection_overlay_renderer({
            let workspace = workspace.clone();
            move |src: &Entity<ShaderStore>, ctx, _, app| {
                let graph = src.read(app).graph();
                let nodes = &ctx.selected_nodes;
                let mut actions = Vec::from(node_state_actions(graph, nodes));
                if nodes.iter().filter(|id| is_shader_node(graph, id)).count() >= 2 {
                    actions.extend([
                        ("Align", StudioAction::Align),
                        ("Group", StudioAction::Group),
                    ]);
                }
                studio_panel()
                    .mb(px(5.0))
                    .p(px(3.0))
                    .flex()
                    .gap(px(2.0))
                    .children(actions.into_iter().map(|(label, action)| {
                        let workspace = workspace.clone();
                        chrome_button(label, label).on_click(move |_, window, app| {
                            let _ = workspace
                                .update(app, |this, cx| this.run_action(&action, window, cx));
                        })
                    }))
            }
        });
        let wire_renderer =
            edge_hover_action_renderer(move |_: &Entity<ShaderStore>, ctx, _, _| {
                let workspace = workspace.clone();
                let action = StudioAction::InsertReroute(ctx.edge, ctx.screen_pos);
                chrome_button("wire-add-reroute", "+")
                    .w(px(22.0))
                    .h(px(22.0))
                    .px(px(0.0))
                    .rounded_full()
                    .bg(hsla(0.62, 0.25, 0.13, 1.0))
                    .border_1()
                    .border_color(hsla(0.54, 0.62, 0.54, 0.95))
                    .text_size(px(15.0))
                    .on_click(move |_, window, app| {
                        let _ =
                            workspace.update(app, |this, cx| this.run_action(&action, window, cx));
                    })
            });

        let mut profile = CanvasProfile::shader_graph();
        profile.bindings.context_menu = true;
        profile.scene.compact_zoom = Some(0.48);
        profile.scene.overview_zoom = Some(0.24);
        profile.scene.minimap_size = ViewSize::new(196.0, 132.0);
        profile.scene.minimap_margin_px = 16.0;
        let appearance = CanvasAppearance::default()
            .with_theme(
                CanvasTheme::dark()
                    .with_background(hsla(0.62, 0.24, 0.085, 1.0))
                    .with_grid(hsla(0.62, 0.18, 0.24, 0.45)),
            )
            .with_grid_spacing(24.0)
            .with_edge_stroke_width(2.3);
        let canvas = cx.new(|cx| {
            FlowCanvas::new("shader-graph-canvas", store.clone(), renderer, cx)
                .with_profile(profile)
                .with_appearance(appearance)
                .with_edge_style_resolver(edge_resolver)
                .with_drop_handler(commit_shader_splice)
                .with_minimap_style_resolver(minimap_resolver)
                .with_selection_overlay_renderer(selection_renderer)
                .with_edge_hover_action_renderer(wire_renderer)
        });

        cx.subscribe_in(&canvas, window, Self::on_canvas_event)
            .detach();
        cx.subscribe_in(&search_input, window, Self::on_search_input)
            .detach();
        cx.subscribe_in(&rename_input, window, |this, _, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.finish_rename(true, window, cx);
            }
        })
        .detach();
        window.focus(&canvas.read(cx).focus_handle(cx), cx);

        let quick_add_focus = cx.focus_handle();
        let context_menu_focus = cx.focus_handle();

        Self {
            store,
            canvas,
            animate_flow,
            wire_preset: WireStylePreset::Noodle,
            selected_node: Some(seed.color_ramp_node),
            quick_add: None,
            quick_add_focus,
            context_menu: None,
            context_menu_focus,
            search: None,
            search_input,
            rename_input,
            lineage_emphasis: false,
            status_banner: "Drag typed sockets to wire (incompatible ports dim live), double-click wires for Reroute knots, drop nodes onto wires to splice (1 Undo), or slice with Cut / Ctrl+RightDrag.".into(),
            initial_settle_pass: 0,
            demo_state,
            noise_out_port: seed.noise_out_port,
            color_ramp_node: seed.color_ramp_node,
            cut_target_edges: seed.cut_target_edges,
            cached_rev: initial_rev,
            cached_sphere: initial_sphere,
            cached_wgsl: initial_codegen.source,
            cached_has_cycle: initial_codegen.has_cycle,
            spawn_counter: 0,
        }
    }

    fn refresh_shader_outputs(&mut self, cx: &mut Context<Self>) {
        let rev = {
            let r = self.store.read(cx).revisions();
            (r.topology, r.geometry, r.content)
        };
        if rev != self.cached_rev {
            let graph = self.store.read(cx).graph();
            self.cached_sphere = evaluate_pbr_preview_sphere(graph, SPHERE_GRID_SIZE);
            let codegen = generate_wgsl_with_diagnostics(graph);
            self.cached_wgsl = codegen.source;
            self.cached_has_cycle = codegen.has_cycle;
            self.cached_rev = rev;
            self.refresh_search(cx);
        }
    }

    fn settle_initial_state(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let container_changes = {
            let c = self.canvas.read(cx);
            let store = self.store.read(cx);
            let geometry = ContainerFitGeometry::from_view(store, c.engine().view());
            fit_containers(store, &geometry, &comment_fit_options())
        };
        if !container_changes.is_empty() {
            let batch = ChangeBatch::new(container_changes);
            self.store.update(cx, |s, src_cx| {
                if matches!(s.apply_change_batch(&batch), ApplyOutcome::Applied(_)) {
                    // Keep initial history clean so Undo starts from the settled studio layout.
                    s.clear_history();
                    src_cx.notify();
                }
            });
        }

        // Fit viewport cleanly with generous breathing room.
        self.canvas.update(cx, |c, cx| {
            c.fit_view(46.0, None, window, cx);
            if !matches!(
                self.demo_state,
                ShaderDemoState::Default | ShaderDemoState::Shoal
            ) {
                let _ = c.select_node(Some(self.color_ramp_node), cx);
            }
        });

        match self.demo_state {
            ShaderDemoState::Default => {}
            ShaderDemoState::Animated => {
                self.animate_flow.set(true);
                self.status_banner =
                    "Flow Animation ON — colored marching-dash pulses stream along typed shader wires.".into();
                self.canvas.update(cx, |_, cx| cx.notify());
            }
            ShaderDemoState::Compact => {
                // Zoom cleanly into Compact LOD band (`zoom = 0.40`).
                self.canvas.update(cx, |c, cx| {
                    c.set_zoom(0.40, None, window, cx);
                });
                self.status_banner =
                    "Compact Semantic LOD (zoom 40%) — crisp color-coded shader pills with zero text clutter.".into();
            }
            ShaderDemoState::Connect => {
                // Arm a live connection wire from Simplex fBm's Float output into open canvas space
                // so compatible f32/vector-splat inputs glow while Texture2D, outputs & cycle-forming
                // inputs dim to 24%!
                self.canvas.update(cx, |c, cx| {
                    let src = self.store.read(cx);
                    let Some(anchor) = c.engine().view().port_anchor(src, self.noise_out_port)
                    else {
                        return;
                    };
                    let start_canvas = anchor.point;
                    let target_canvas =
                        CanvasPoint::new(start_canvas.x + 260.0, start_canvas.y + 270.0);
                    let viewport = c.viewport();
                    if let (Some(start), Some(target)) = (
                        viewport.screen_point_for_canvas(start_canvas),
                        viewport.screen_point_for_canvas(target_canvas),
                    ) {
                        preview_pointer_drag(c, start, [target], cx);
                    }
                });
                self.status_banner =
                    "Live Connect Mode (Float f32) — f32 & vector-splat inputs glow white; Texture2D, outputs & cycle-forming ports dim live!".into();
            }
            ShaderDemoState::Cut => {
                // Arm an active red knife-cut stroke cleanly inside the open gap between the two
                // Comment Groups (`x ≈ 776..796`) crossing the main cross-group wires!
                self.canvas.update(cx, |c, cx| {
                    c.set_tool_mode(ToolMode::Cut, cx);
                    let mut ys = Vec::new();
                    {
                        let engine = c.engine();
                        for &eid in &self.cut_target_edges {
                            if let Some(route) = engine.view().edge_route(eid)
                                && let Ok(mid) = route.path.sample(EdgePathAnchor::Center)
                            {
                                ys.push(mid.point.y);
                            }
                        }
                    }
                    let (min_y, max_y) = if ys.len() >= 2 {
                        (ys[0].min(ys[1]) - 70.0, ys[0].max(ys[1]) + 70.0)
                    } else {
                        (70.0, 420.0)
                    };
                    let p0_canvas = CanvasPoint::new(774.0, min_y);
                    let p1_canvas = CanvasPoint::new(798.0, max_y);
                    let viewport = c.viewport();
                    if let (Some(start), Some(end)) = (
                        viewport.screen_point_for_canvas(p0_canvas),
                        viewport.screen_point_for_canvas(p1_canvas),
                    ) {
                        let mid = ViewPoint::new(
                            f32::midpoint(start.x, end.x) + 8.0,
                            f32::midpoint(start.y, end.y),
                        );
                        preview_pointer_drag(c, start, [mid, end], cx);
                    }
                });
                self.status_banner =
                    "Knife Cut Tool active — release to sever all red highlighted wires in 1 atomic Undo step!".into();
            }
            ShaderDemoState::Shoal => {
                // Apply synchronous port-ratio-aware Shoal DAG layout + fit viewport so automated
                // screenshots capture the exact post-Shoal layout cleanly.
                let changes = {
                    let c = self.canvas.read(cx);
                    let src = self.store.read(cx);
                    shoal_layout_changes(src, c.engine().view())
                };
                self.status_banner = match changes {
                    Ok(changes) => {
                        let batch = ChangeBatch::new(changes);
                        let outcome = self.store.update(cx, |s, src_cx| {
                            let outcome = s.apply_change_batch(&batch);
                            if matches!(outcome, ApplyOutcome::Applied(_)) {
                                src_cx.notify();
                            }
                            outcome
                        });
                        match outcome {
                            ApplyOutcome::Rejected(error) => format!("Cannot apply Shoal layout: {error}"),
                            _ => "Shoal Port-Aware Compound DAG Layout — ports ordered by measured vertical ratios.".into(),
                        }
                    }
                    Err(error) => format!("Cannot compute Shoal layout: {error}"),
                };
                self.canvas.update(cx, |c, cx| {
                    c.sync_now(cx);
                    c.fit_view(46.0, None, window, cx);
                });
            }
        }
        self.refresh_shader_outputs(cx);
        cx.notify();
    }

    fn on_canvas_event(
        &mut self,
        _canvas: &Entity<FlowCanvas<ShaderStore>>,
        event: &FlowCanvasEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            FlowCanvasEvent::GeometryMeasured => {
                if self.initial_settle_pass < 2 {
                    let (measured_count, total_nodes) = {
                        let c = self.canvas.read(cx);
                        let store = self.store.read(cx);
                        (
                            c.engine().view().measured_node_sizes().len(),
                            store.graph().nodes.len(),
                        )
                    };
                    if self.initial_settle_pass == 0 && measured_count < total_nodes {
                        self.initial_settle_pass = 1;
                        self.canvas.update(cx, |c, cx| {
                            c.fit_view(46.0, None, window, cx);
                        });
                        return;
                    }
                    self.initial_settle_pass = 2;
                    self.settle_initial_state(window, cx);
                }
            }
            FlowCanvasEvent::GraphMutated => {
                self.quick_add = None;
                self.context_menu = None;
                self.prune_inspector_node(cx);
                self.refresh_shader_outputs(cx);
                cx.notify();
            }
            FlowCanvasEvent::MutationRejected(error) => {
                self.status_banner = format!("Cannot apply canvas edit: {error}");
                cx.notify();
            }
            FlowCanvasEvent::WireDropped(wire) => {
                self.open_quick_add_for_wire(*wire, window, cx);
            }
            FlowCanvasEvent::ContextMenu(request) => {
                self.finish_rename(false, window, cx);
                self.quick_add = None;
                self.context_menu = Some(*request);
                window.focus(&self.context_menu_focus, cx);
                cx.notify();
            }
            FlowCanvasEvent::Engine(ev) => match ev {
                CanvasEvent::SelectionChanged { selection, .. } => {
                    self.quick_add = None;
                    if self
                        .canvas
                        .read(cx)
                        .editing_node()
                        .is_some_and(|id| !selection.nodes.contains(&id))
                    {
                        self.finish_rename(false, window, cx);
                    }
                    // Update inspector unconditionally so deselecting clears stale node state.
                    self.selected_node = selection.nodes.iter().copied().next();
                    cx.notify();
                }
                CanvasEvent::EdgeDoubleClicked { edge, view_pos } => {
                    self.run_action(&StudioAction::InsertReroute(*edge, *view_pos), window, cx);
                }
                CanvasEvent::EditRequested(node) => self.begin_rename(*node, window, cx),
                CanvasEvent::ViewportChanged { .. } => cx.notify(),
                CanvasEvent::EdgesCut { edges } => {
                    self.status_banner = format!(
                        "Knife sliced {} wire(s) cleanly — press Ctrl+Z to restore atomically.",
                        edges.len()
                    );
                    self.refresh_shader_outputs(cx);
                    cx.notify();
                }
                CanvasEvent::DropCommitted {
                    preview,
                    drag_roots,
                    ..
                } => {
                    if matches!(preview.intent, DropIntent::SpliceEdge { .. })
                        && let Some(&nid) = drag_roots.first()
                    {
                        let title = self
                            .store
                            .read(cx)
                            .graph()
                            .nodes
                            .get(&nid)
                            .map_or("Node", |n| n.data.title.as_str())
                            .to_owned();
                        self.status_banner = format!(
                            "Spliced \"{title}\" cleanly into wire in 1 atomic Undo transaction."
                        );
                        self.refresh_shader_outputs(cx);
                        cx.notify();
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }

    fn focus_canvas(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.canvas.read(cx).focus_handle(cx), cx);
    }

    fn prune_inspector_node(&mut self, cx: &Context<Self>) {
        if self
            .selected_node
            .is_some_and(|id| !self.store.read(cx).graph().nodes.contains_key(&id))
        {
            self.selected_node = None;
        }
    }

    fn handle_workspace_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mods = event.keystroke.modifiers;
        match event.keystroke.key.as_str() {
            "f" if (mods.platform || mods.control) && !mods.shift && !mods.alt => {
                self.toggle_search(window, cx);
            }
            "escape" if self.context_menu.is_some() => {
                self.context_menu = None;
                self.focus_canvas(window, cx);
                cx.notify();
            }
            "escape" if self.canvas.read(cx).editing_node().is_some() => {
                self.finish_rename(false, window, cx);
            }
            "escape" if self.search.is_some() && self.quick_add.is_none() => {
                self.toggle_search(window, cx);
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn toggle_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.context_menu = None;
        self.quick_add = None;
        self.finish_rename(false, window, cx);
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

    fn set_lineage_emphasis(&mut self, cx: &mut Context<Self>) {
        let mode = if self.lineage_emphasis {
            EmphasisMode::selection_lineage(true, true)
        } else {
            EmphasisMode::None
        };
        self.canvas
            .update(cx, |canvas, cx| canvas.set_emphasis_mode(mode, cx));
    }

    fn refresh_search(&mut self, cx: &mut Context<Self>) {
        let Some(search) = &mut self.search else {
            return;
        };
        let query = self.search_input.read(cx).value();
        let hits = shader_search_hits(self.store.read(cx).graph(), query.as_ref());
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

    fn on_search_input(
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
            InputEvent::PressEnter { .. } => {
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

    fn begin_rename(&mut self, node: NodeId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(title) = self
            .store
            .read(cx)
            .graph()
            .nodes
            .get(&node)
            .map(|n| n.data.title.clone())
        else {
            return;
        };
        self.canvas.update(cx, |canvas, cx| {
            if canvas.viewport().zoom < 0.50 {
                canvas.focus_node(node, true, None, window, cx);
            } else if !canvas.selection().nodes.contains(&node) {
                let _ = canvas.select_node(Some(node), cx);
            }
            canvas.set_editing_node(Some(node), cx);
        });
        if self.canvas.read(cx).editing_node() == Some(node) {
            self.rename_input.update(cx, |input, cx| {
                input.set_value(title, window, cx);
                input.select_all(window, cx);
                input.focus(window, cx);
            });
            cx.notify();
        }
    }

    fn finish_rename(&mut self, commit: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(node) = self.canvas.read(cx).editing_node() else {
            return;
        };
        if commit {
            let value = self.rename_input.read(cx).value();
            let updated = self.store.update(cx, |store, cx| {
                let result = rename_shader_node(store, node, value.as_ref());
                if matches!(result, Ok(true)) {
                    cx.notify();
                }
                result
            });
            match updated {
                Ok(true) => self.refresh_shader_outputs(cx),
                Err(error) => self.status_banner = format!("Cannot rename node: {error}"),
                Ok(false) => {}
            }
        }
        self.canvas
            .update(cx, |canvas, cx| canvas.set_editing_node(None, cx));
        self.focus_canvas(window, cx);
        cx.notify();
    }

    fn run_action(&mut self, action: &StudioAction, window: &mut Window, cx: &mut Context<Self>) {
        self.context_menu = None;
        self.focus_canvas(window, cx);
        match action {
            StudioAction::Rename(node) => self.begin_rename(*node, window, cx),
            StudioAction::Mute(nodes, muted) => {
                let result = self.store.update(cx, |store, cx| {
                    let result = store.set_nodes_muted(nodes.iter().copied(), *muted);
                    if matches!(result, Ok(true)) {
                        cx.notify();
                    }
                    result
                });
                if let Err(error) = result {
                    self.status_banner = format!("Cannot change bypass: {error}");
                }
            }
            StudioAction::Lock(nodes, locked) => {
                let result = self.store.update(cx, |store, cx| {
                    let result = store.set_nodes_locked(nodes.iter().copied(), *locked);
                    if matches!(result, Ok(true)) {
                        cx.notify();
                    }
                    result
                });
                if let Err(error) = result {
                    self.status_banner = format!("Cannot change lock: {error}");
                }
            }
            StudioAction::Dissolve(nodes) => {
                let result = self.store.update(cx, |store, cx| {
                    let result = dissolve_shader_nodes(store, nodes);
                    if result.is_ok() {
                        cx.notify();
                    }
                    result
                });
                self.status_banner = match result {
                    Ok(()) => format!(
                        "Dissolved {} node(s). Undo restores the original wiring.",
                        nodes.len()
                    ),
                    Err(error) => format!("Cannot dissolve node: {error}"),
                };
            }
            StudioAction::DeleteNodes(nodes) => {
                self.delete_graph_items(nodes.iter().copied(), [], cx)
            }
            StudioAction::DeleteWire(edge) => self.delete_graph_items([], [*edge], cx),
            StudioAction::InsertReroute(edge, pos) => {
                if let Some(pos) = pos.to_canvas_point(self.canvas.read(cx).viewport()) {
                    self.insert_reroute_on_edge(*edge, pos, cx);
                }
            }
            StudioAction::RouteWire(edge) => self.route_wire(*edge, window, cx),
            StudioAction::AddNode(template, pos) => self.spawn_node(*template, *pos, cx),
            StudioAction::Align => self.run_alignment(NodeAlignment::Left, window, cx),
            StudioAction::Group => self.wrap_selection_in_group(cx),
            StudioAction::Layout => self.run_shoal_dag_layout(window, cx),
            StudioAction::Fit => self.canvas.update(cx, |canvas, cx| {
                canvas.fit_view(46.0, Some(ViewportTransition::FAST), window, cx);
            }),
        }
        self.canvas.update(cx, |canvas, cx| canvas.sync_now(cx));
        self.prune_inspector_node(cx);
        self.refresh_shader_outputs(cx);
        cx.notify();
    }

    fn delete_graph_items(
        &mut self,
        nodes: impl IntoIterator<Item = NodeId>,
        edges: impl IntoIterator<Item = EdgeId>,
        cx: &mut Context<Self>,
    ) {
        self.store.update(cx, |store, cx| {
            if store.delete(nodes, edges).changed {
                cx.notify();
            }
        });
    }

    fn insert_reroute_on_edge(
        &mut self,
        edge_id: EdgeId,
        canvas_pos: CanvasPoint,
        cx: &mut Context<Self>,
    ) {
        let ty = {
            let g = self.store.read(cx).graph();
            g.edges
                .get(&edge_id)
                .and_then(|e| match e.source_anchor {
                    EdgeAnchor::Port(pid) => g.ports.get(&pid).map(|p| p.data.ty),
                    _ => None,
                })
                .unwrap_or(PortType::Float)
        };
        let (node, ports) = NodeTemplate::Reroute(ty).build_node_and_ports(canvas_pos);
        let in_pid = ports
            .iter()
            .find(|p| p.direction == PortDirection::In)
            .map(|p| p.id);
        let out_pid = ports
            .iter()
            .find(|p| p.direction == PortDirection::Out)
            .map(|p| p.id);
        if let (Some(in_p), Some(out_p)) = (in_pid, out_pid) {
            let result = self.store.update(cx, |s, src_cx| {
                let res = s.insert_node_onto_edge(
                    edge_id,
                    node,
                    ports,
                    EdgeAnchor::Port(in_p),
                    EdgeAnchor::Port(out_p),
                );
                if res.is_ok() {
                    src_cx.notify();
                }
                res
            });
            if let Ok((new_nid, _, _)) = result {
                self.selected_node = Some(new_nid);
                self.canvas.update(cx, |c, cx| {
                    let _ = c.select_node(Some(new_nid), cx);
                });
                self.status_banner = format!(
                    "Inserted {} Reroute Knot onto wire (1 atomic Undo step).",
                    ty.label()
                );
                self.refresh_shader_outputs(cx);
                cx.notify();
            }
        }
    }

    fn open_quick_add_for_wire(
        &mut self,
        wire: WireDrop,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let origin_info = {
            let g = self.store.read(cx).graph();
            match wire.from.anchor {
                EdgeAnchor::Port(pid) => g.ports.get(&pid).map(|p| (p.direction, p.data.ty)),
                _ => None,
            }
        };
        let Some((origin_dir, origin_ty)) = origin_info else {
            return;
        };
        self.context_menu = None;
        let mut templates: Vec<NodeTemplate> = NodeTemplate::ALL
            .iter()
            .copied()
            .filter(|t| t.matches_wire(origin_dir, origin_ty))
            .collect();
        templates.push(NodeTemplate::Reroute(origin_ty));
        self.quick_add = Some(QuickAddMenu {
            wire,
            origin_dir,
            origin_ty,
            templates,
            query: String::new(),
        });
        window.focus(&self.quick_add_focus, cx);
        self.status_banner = format!(
            "Wire dropped ({}) — type to filter, Enter to spawn & wire, or Esc to cancel.",
            origin_ty.label()
        );
        cx.notify();
    }

    fn handle_quick_add_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = self.quick_add.as_mut() else {
            return;
        };
        cx.stop_propagation();
        let key = event.keystroke.key.as_str();
        match key {
            "escape" => {
                self.quick_add = None;
                let canvas_focus = gpui_kit::Focusable::focus_handle(self.canvas.read(cx), cx);
                window.focus(&canvas_focus, cx);
                cx.notify();
            }
            "enter" => {
                if let Some(first) = menu.filtered().into_iter().next() {
                    self.commit_quick_add(first, window, cx);
                }
            }
            "backspace" => {
                menu.query.pop();
                cx.notify();
            }
            _ => {
                if !event.keystroke.modifiers.control
                    && !event.keystroke.modifiers.platform
                    && !event.keystroke.modifiers.alt
                    && let Some(ch) = event.keystroke.key_char.as_deref()
                {
                    for c in ch.chars() {
                        if !c.is_control() {
                            menu.query.push(c);
                        }
                    }
                    cx.notify();
                }
            }
        }
    }

    fn commit_quick_add(
        &mut self,
        template: NodeTemplate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = self.quick_add.take() else {
            return;
        };
        let Some(match_key) = template.find_matching_port_key(menu.origin_dir, menu.origin_ty)
        else {
            return;
        };
        let (node, ports) = template.build_node_and_ports(menu.wire.canvas_pos);
        let new_nid = node.id;
        let target_pid = ports.iter().find(|p| p.key == match_key).map(|p| p.id);
        let Some(target_pid) = target_pid else {
            return;
        };
        let wire_origin = menu.wire.from;
        let route = self.wire_preset.edge_route();
        let res = self.store.update(cx, |s, src_cx| {
            let r = s.transaction(|tx| {
                tx.add_node_with_ports(node, ports)?;
                let new_ep = ConnectionEndpoint::port(new_nid, target_pid);
                let (src_ep, dst_ep) = match menu.origin_dir {
                    PortDirection::Out => (wire_origin, new_ep),
                    PortDirection::In => (new_ep, wire_origin),
                };
                let (eid, _) = tx.connect(src_ep, dst_ep, EdgeKind::Flow)?;
                tx.set_edge_route(eid, route, None)?;
                Ok(())
            });
            if r.is_ok() {
                src_cx.notify();
            }
            r
        });
        if res.is_ok() {
            self.selected_node = Some(new_nid);
            let canvas_focus = gpui_kit::Focusable::focus_handle(self.canvas.read(cx), cx);
            window.focus(&canvas_focus, cx);
            self.canvas.update(cx, |c, cx| {
                let _ = c.select_node(Some(new_nid), cx);
            });
            self.status_banner =
                format!("Spawned & wired {} atomically at cursor.", template.label());
            self.refresh_shader_outputs(cx);
            cx.notify();
        }
    }

    fn cycle_wire_style(&mut self, cx: &mut Context<Self>) {
        let next = self.wire_preset.next();
        let route = next.edge_route();
        let changes = self
            .store
            .read(cx)
            .graph()
            .edges
            .keys()
            .copied()
            .map(|edge| GraphChange::SetEdgeRoute {
                edge,
                route,
                waypoints: None,
            })
            .collect();
        let batch = ChangeBatch::new(changes);
        let outcome = self.store.update(cx, |s, src_cx| {
            let outcome = s.apply_change_batch(&batch);
            if !matches!(outcome, ApplyOutcome::Rejected(_)) {
                s.set_default_edge_route(Some(route));
            }
            if matches!(outcome, ApplyOutcome::Applied(_)) {
                src_cx.notify();
            }
            outcome
        });
        if let ApplyOutcome::Rejected(error) = outcome {
            self.status_banner = format!("Cannot switch wire style: {error}");
        } else {
            self.wire_preset = next;
            self.status_banner = format!("Switched shader wires to {}.", next.label());
        }
        self.canvas.update(cx, |_, cx| cx.notify());
        cx.notify();
    }

    fn spawn_standalone_node(&mut self, template: NodeTemplate, cx: &mut Context<Self>) {
        self.spawn_counter += 1;
        let offset = (self.spawn_counter % 6) as f32 * 28.0;
        let pos = CanvasPoint::new(620.0 + offset, 430.0 + offset * 0.6);
        self.spawn_node(template, pos, cx);
    }

    fn spawn_node(&mut self, template: NodeTemplate, pos: CanvasPoint, cx: &mut Context<Self>) {
        let (node, ports) = template.build_node_and_ports(pos);
        let new_nid = node.id;
        let res = self.store.update(cx, |s, src_cx| {
            let r = s.add_node_with_ports(node, ports);
            if r.is_ok() {
                src_cx.notify();
            }
            r
        });
        if res.is_ok() {
            self.selected_node = Some(new_nid);
            self.canvas.update(cx, |c, cx| {
                let _ = c.select_node(Some(new_nid), cx);
            });
            self.status_banner = format!(
                "Added {} — drag it directly onto any compatible wire to splice it inline!",
                template.label()
            );
            self.refresh_shader_outputs(cx);
            cx.notify();
        }
    }

    fn run_shoal_dag_layout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let result = self.canvas.update(cx, |c, cx| {
            c.apply_layout_animated_report(window, cx, shoal_layout_changes)
        });
        match result {
            Ok(ApplyOutcome::Applied(_)) => {
                self.status_banner =
                    "Applied animated port-aware Shoal compound DAG auto-layout.".into();
                self.refresh_shader_outputs(cx);
            }
            Err(error) => self.status_banner = format!("Cannot compute Shoal layout: {error}"),
            _ => return,
        }
        cx.notify();
    }

    fn route_wire(&mut self, edge: EdgeId, window: &mut Window, cx: &mut Context<Self>) {
        let result = self.canvas.update(cx, |c, cx| {
            c.apply_layout_animated_report(window, cx, |src, view| {
                let request = EdgeRouteRequest::new([edge])
                    .with_geometry(LayoutGeometry::from_view(src, view));
                route_edges(src, &request).map(EdgeRouteResult::into_changes)
            })
        });
        match result {
            Ok(ApplyOutcome::Applied(_)) => self.status_banner = "Routed wire around cards.".into(),
            Err(error) => self.status_banner = format!("Cannot route wire: {error}"),
            _ => {}
        }
    }

    fn run_alignment(
        &mut self,
        alignment: NodeAlignment,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let targets = self.alignment_targets(cx);
        if targets.len() < 2 {
            self.status_banner = "Select 2+ shader nodes to align.".into();
            cx.notify();
            return;
        }
        let applied = self.canvas.update(cx, |c, cx| {
            c.apply_layout_animated(window, cx, |src, view| {
                let sizes = view.measured_node_sizes();
                let mut changes: Vec<GraphChange> = align_nodes(
                    src,
                    targets.iter().copied(),
                    alignment,
                    &sizes,
                    CanvasSize::new(190.0, 96.0),
                )
                .into_iter()
                .collect();
                if let Some(GraphChange::MoveNodes(moves)) = changes.first() {
                    let geometry = ContainerFitGeometry::after_moves(src, view, moves);
                    changes.extend(fit_containers(src, &geometry, &comment_fit_options()));
                }
                Ok::<_, ()>(changes)
            })
        });
        if let Ok(true) = applied {
            self.status_banner = format!("Aligned {} selected nodes cleanly.", targets.len());
            cx.notify();
        }
    }

    fn run_distribute(
        &mut self,
        axis: DistributeAxis,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let targets = self.alignment_targets(cx);
        if targets.len() < 3 {
            self.status_banner = "Select 3+ shader nodes to distribute evenly.".into();
            cx.notify();
            return;
        }
        let applied = self.canvas.update(cx, |c, cx| {
            c.apply_layout_animated(window, cx, |src, view| {
                let sizes = view.measured_node_sizes();
                let mut changes: Vec<GraphChange> = distribute_nodes(
                    src,
                    targets.iter().copied(),
                    axis,
                    &sizes,
                    CanvasSize::new(190.0, 96.0),
                )
                .into_iter()
                .collect();
                if let Some(GraphChange::MoveNodes(moves)) = changes.first() {
                    let geometry = ContainerFitGeometry::after_moves(src, view, moves);
                    changes.extend(fit_containers(src, &geometry, &comment_fit_options()));
                }
                Ok::<_, ()>(changes)
            })
        });
        if let Ok(true) = applied {
            self.status_banner = format!("Distributed {} selected nodes evenly.", targets.len());
            cx.notify();
        }
    }

    fn wrap_selection_in_group(&mut self, cx: &mut Context<Self>) {
        let selected = self.alignment_targets(cx);
        if selected.is_empty() {
            self.status_banner = "Select 1+ shader nodes to wrap in a Comment Group frame.".into();
            cx.notify();
            return;
        }
        let bounds = {
            let c = self.canvas.read(cx);
            let src = self.store.read(cx);
            group_bounds_in_view(
                src,
                c.engine().view(),
                selected.iter().copied(),
                COMMENT_PADDING,
            )
        };
        let Some(rect) = bounds else {
            return;
        };
        let mut group = Node::new(
            "comment_group",
            rect.origin,
            ShaderNode {
                title: "Custom Shader Group".into(),
                subtitle: format!("{} nodes", selected.len()),
                kind: ShaderNodeKind::CommentGroup,
                param_a: 0.0,
                param_a_label: "",
                param_a_range: (0.0, 1.0, 0.1),
                param_b: 0.0,
                param_b_label: "",
                param_b_range: (0.0, 1.0, 0.1),
            },
        )
        .with_sizing(NodeSizing::fixed(rect.size.width, rect.size.height));
        group.z_index = -10;
        group.is_container = true;
        let gid = group.id;
        let res = self.store.update(cx, |s, src_cx| {
            let r = s.transaction(|tx| {
                tx.add_node_with_ports(group, std::iter::empty())?;
                for &nid in &selected {
                    tx.set_container(nid, Some(gid))?;
                }
                Ok(())
            });
            if r.is_ok() {
                src_cx.notify();
            }
            r
        });
        if res.is_ok() {
            self.status_banner = format!(
                "Grouped {} shader node(s) into a Comment Frame (1 atomic Undo).",
                selected.len()
            );
            cx.notify();
        }
    }

    /// Returns strictly the currently selected non-container nodes (never silently moves unselected nodes).
    fn alignment_targets(&self, cx: &Context<Self>) -> Vec<NodeId> {
        let c = self.canvas.read(cx);
        let g = self.store.read(cx).graph();
        c.selection()
            .nodes
            .into_iter()
            .filter(|id| is_shader_node(g, id))
            .collect()
    }

    fn nudge_param(
        &mut self,
        node_id: NodeId,
        is_param_b: bool,
        delta_sign: f32,
        cx: &mut Context<Self>,
    ) {
        let updated = self.store.update(cx, |s, src_cx| {
            let ok = s
                .update_node_data(node_id, |next| {
                    if is_param_b {
                        let (lo, hi, step) = next.param_b_range;
                        next.param_b = (next.param_b + step * delta_sign).clamp(lo, hi);
                    } else {
                        let (lo, hi, step) = next.param_a_range;
                        next.param_a = (next.param_a + step * delta_sign).clamp(lo, hi);
                    }
                })
                .is_ok();
            if ok {
                src_cx.notify();
            }
            ok
        });
        if updated {
            self.refresh_shader_outputs(cx);
            cx.notify();
        }
    }

    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let canvas = self.canvas.read(cx);
        let active_tool = canvas.tool_mode();
        let flow_on = self.animate_flow.get();
        let zoom_pct = (canvas.viewport().zoom * 100.0).round() as i32;
        let can_back = canvas.can_navigate_back();
        let can_forward = canvas.can_navigate_forward();
        let can_undo = self.store.read(cx).can_undo();
        let can_redo = self.store.read(cx).can_redo();

        let btn = |id: &'static str, label: &'static str, active: bool| {
            let (bg, border, fg) = if active {
                (
                    hsla(0.54, 0.72, 0.30, 0.95),
                    hsla(0.54, 0.88, 0.62, 0.95),
                    hsla(0.0, 0.0, 1.0, 1.0),
                )
            } else {
                (
                    hsla(0.62, 0.20, 0.16, 0.95),
                    hsla(0.62, 0.18, 0.28, 0.90),
                    hsla(0.60, 0.14, 0.86, 0.95),
                )
            };
            div()
                .id(id)
                .px(px(8.0))
                .py(px(4.0))
                .rounded(px(6.0))
                .bg(bg)
                .border_1()
                .border_color(border)
                .text_size(px(10.5))
                .font_weight(if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(fg)
                .whitespace_nowrap()
                .cursor_pointer()
                .hover(|s| s.bg(hsla(0.62, 0.24, 0.22, 0.98)))
                .child(label)
        };

        let sep = || {
            div()
                .w(px(1.0))
                .h(px(18.0))
                .mx(px(1.0))
                .bg(hsla(0.62, 0.18, 0.25, 0.85))
        };

        div()
            .w_full()
            .min_h(px(46.0))
            .px(px(12.0))
            .py(px(6.0))
            .bg(hsla(0.62, 0.24, 0.105, 1.0))
            .border_b_1()
            .border_color(hsla(0.62, 0.18, 0.22, 0.95))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(6.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(5.0))
                    // Studio title
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .mr(px(4.0))
                            .child(
                                div()
                                    .w(px(9.0))
                                    .h(px(9.0))
                                    .rounded_full()
                                    .bg(hsla(0.73, 0.88, 0.72, 1.0)),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(hsla(0.0, 0.0, 0.96, 1.0))
                                    .whitespace_nowrap()
                                    .child("Jellyflow Shader Studio"),
                            ),
                    )
                    .child(sep())
                    // Tool modes
                    .child(btn("tool-select", "Select", active_tool == ToolMode::Select).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.canvas.update(cx, |c, cx| c.set_tool_mode(ToolMode::Select, cx));
                            cx.notify();
                        }),
                    ))
                    .child(btn("tool-hand", "Hand", active_tool == ToolMode::Hand).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.canvas.update(cx, |c, cx| c.set_tool_mode(ToolMode::Hand, cx));
                            cx.notify();
                        }),
                    ))
                    .child(btn("tool-cut", "Cut", active_tool == ToolMode::Cut).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.canvas.update(cx, |c, cx| c.set_tool_mode(ToolMode::Cut, cx));
                            this.status_banner =
                                "Knife Cut active — drag across wires to sever them in 1 atomic Undo.".into();
                            cx.notify();
                        }),
                    ))
                    .child(btn("tool-lasso", "Lasso", active_tool == ToolMode::Lasso).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.canvas.update(cx, |c, cx| c.set_tool_mode(ToolMode::Lasso, cx));
                            cx.notify();
                        }),
                    ))
                    .child(sep())
                    // Layout, Wire Style & Align
                    .child(btn("layout-shoal", "Shoal DAG", false).on_click(cx.listener(
                        |this, _, window, cx| {
                            this.run_shoal_dag_layout(window, cx);
                        },
                    )))
                    .child(btn("wire-style", self.wire_preset.label(), false).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.cycle_wire_style(cx);
                        }),
                    ))
                    .child(btn("align-left", "Align L", false).on_click(cx.listener(
                        |this, _, window, cx| {
                            this.run_alignment(NodeAlignment::Left, window, cx);
                        },
                    )))
                    .child(btn("align-top", "Align T", false).on_click(cx.listener(
                        |this, _, window, cx| {
                            this.run_alignment(NodeAlignment::Top, window, cx);
                        },
                    )))
                    .child(btn("dist-h", "Dist H", false).on_click(cx.listener(
                        |this, _, window, cx| {
                            this.run_distribute(DistributeAxis::Horizontal, window, cx);
                        },
                    )))
                    .child(btn("wrap-group", "Group", false).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.wrap_selection_in_group(cx);
                        },
                    )))
                    .child(sep())
                    // Quick Spawn & Flow Anim
                    .child(btn("add-mul", "+ Mul", false).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.spawn_standalone_node(NodeTemplate::Multiply, cx);
                        },
                    )))
                    .child(btn("add-inv", "+ Inv", false).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.spawn_standalone_node(NodeTemplate::Invert, cx);
                        },
                    )))
                    .child(btn("toggle-flow", "Flow", flow_on).on_click(cx.listener(
                        |this, _, _, cx| {
                            let next = !this.animate_flow.get();
                            this.animate_flow.set(next);
                            this.status_banner = if next {
                                "Flow Animation ON — marching-dash pulses streaming along typed wires.".into()
                            } else {
                                "Flow Animation OFF — back to zero idle frame ticks.".into()
                            };
                            this.canvas.update(cx, |_, cx| cx.notify());
                            cx.notify();
                        },
                    )))
                    .child(
                        btn("toggle-lineage", "Lineage", self.lineage_emphasis)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.lineage_emphasis = !this.lineage_emphasis;
                                if this.search.is_some() {
                                    this.refresh_search(cx);
                                } else {
                                    this.set_lineage_emphasis(cx);
                                }
                                cx.notify();
                            })),
                    )
                    .child(btn("btn-dissolve", "Dissolve", false).on_click(cx.listener(
                        |this, _, window, cx| {
                            let Some(nid) = this.selected_node else {
                                this.status_banner =
                                    "Select a shader node or Reroute knot to dissolve without breaking wires.".into();
                                cx.notify();
                                return;
                            };
                            this.run_action(&StudioAction::Dissolve(vec![nid]), window, cx);
                        },
                    ))),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .child(btn("btn-find", "Find", self.search.is_some()).on_click(cx.listener(
                        |this, _, window, cx| this.toggle_search(window, cx),
                    )))
                    .child(
                        btn("btn-undo", "Undo", false)
                            .opacity(if can_undo { 1.0 } else { 0.42 })
                            .on_click(cx.listener(|this, _, window, cx| {
                                if this.canvas.update(cx, |c, cx| c.undo(window, cx)) {
                                    this.refresh_shader_outputs(cx);
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        btn("btn-redo", "Redo", false)
                            .opacity(if can_redo { 1.0 } else { 0.42 })
                            .on_click(cx.listener(|this, _, window, cx| {
                                if this.canvas.update(cx, |c, cx| c.redo(window, cx)) {
                                    this.refresh_shader_outputs(cx);
                                    cx.notify();
                                }
                            })),
                    )
                    .child(btn("btn-fit", "Fit", false).on_click(cx.listener(
                        |this, _, window, cx| this.run_action(&StudioAction::Fit, window, cx),
                    )))
                    .child(
                        btn("camera-back", "←", false)
                            .aria_label("Previous camera view")
                            .opacity(if can_back { 1.0 } else { 0.42 })
                            .when(can_back, |button| button.on_click(cx.listener(|this, _, window, cx| {
                                this.canvas.update(cx, |canvas, cx| canvas.navigate_back(Some(ViewportTransition::FAST), window, cx));
                                cx.notify();
                            }))),
                    )
                    .child(
                        btn("camera-forward", "→", false)
                            .aria_label("Next camera view")
                            .opacity(if can_forward { 1.0 } else { 0.42 })
                            .when(can_forward, |button| button.on_click(cx.listener(|this, _, window, cx| {
                                this.canvas.update(cx, |canvas, cx| canvas.navigate_forward(Some(ViewportTransition::FAST), window, cx));
                                cx.notify();
                            }))),
                    )
                    .child(
                        div()
                            .px(px(7.0))
                            .py(px(4.0))
                            .rounded(px(5.0))
                            .bg(hsla(0.62, 0.22, 0.14, 1.0))
                            .text_size(px(10.5))
                            .text_color(hsla(0.60, 0.14, 0.78, 1.0))
                            .child(format!("{zoom_pct}%")),
                    ),
            )
    }

    fn render_inspector(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let grid_size = SPHERE_GRID_SIZE;
        let cell_px = SPHERE_CELL_PX;
        let mut sphere_box = div()
            .w(px(grid_size as f32 * cell_px))
            .h(px(grid_size as f32 * cell_px))
            .flex()
            .flex_col();

        for row in 0..grid_size {
            let mut row_div = div().flex().h(px(cell_px));
            for col in 0..grid_size {
                let color = self
                    .cached_sphere
                    .get(row * grid_size + col)
                    .copied()
                    .flatten();
                let mut cell = div().w(px(cell_px)).h(px(cell_px));
                if let Some(hsla_col) = color {
                    cell = cell.bg(hsla_col);
                }
                row_div = row_div.child(cell);
            }
            sphere_box = sphere_box.child(row_div);
        }

        let selected_info = self.selected_node.and_then(|nid| {
            self.store
                .read(cx)
                .graph()
                .nodes
                .get(&nid)
                .map(|n| (nid, n.data.clone()))
        });
        let (node_count, edge_count) = {
            let g = self.store.read(cx).graph();
            (
                g.nodes
                    .values()
                    .filter(|n| !n.data.is_comment_group())
                    .count(),
                g.edges.len(),
            )
        };

        let legend_pill = |ty: PortType| {
            div()
                .flex()
                .items_center()
                .gap(px(4.0))
                .px(px(6.0))
                .py(px(2.0))
                .rounded(px(99.0))
                .bg(hsla(0.62, 0.20, 0.145, 0.95))
                .border_1()
                .border_color(hsla(0.62, 0.18, 0.24, 0.85))
                .child(div().w(px(6.5)).h(px(6.5)).rounded_full().bg(ty.color()))
                .child(
                    div()
                        .text_size(px(9.0))
                        .text_color(hsla(0.60, 0.14, 0.84, 0.95))
                        .child(ty.label()),
                )
        };

        let wgsl_copy = self.cached_wgsl.clone();
        let wgsl_selection_tint = hsla(0.54, 0.88, 0.62, 0.28);

        div()
            .w(px(372.0))
            .h_full()
            .bg(hsla(0.62, 0.24, 0.10, 1.0))
            .border_l_1()
            .border_color(hsla(0.62, 0.18, 0.22, 0.95))
            .p(px(12.0))
            .flex()
            .flex_col()
            .gap(px(10.0))
            .overflow_hidden()
            // 1. Live PBR Material Preview Swatch.
            .child(
                div()
                    .w_full()
                    .rounded(px(10.0))
                    .bg(hsla(0.62, 0.24, 0.075, 1.0))
                    .border_1()
                    .border_color(hsla(0.62, 0.18, 0.23, 0.95))
                    .p(px(10.0))
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(hsla(0.0, 0.0, 0.94, 1.0))
                                    .child("Live PBR Material Preview"),
                            )
                            .child(
                                div()
                                    .text_size(px(9.5))
                                    .text_color(hsla(0.54, 0.78, 0.68, 0.92))
                                    .child(format!("{node_count} nodes · {edge_count} wires")),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(px(184.0))
                            .rounded(px(8.0))
                            .bg(hsla(0.63, 0.26, 0.06, 1.0))
                            .border_1()
                            .border_color(hsla(0.62, 0.18, 0.19, 0.9))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(sphere_box),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(5.0))
                            .child(legend_pill(PortType::Float))
                            .child(legend_pill(PortType::Vec2))
                            .child(legend_pill(PortType::Vec3))
                            .child(legend_pill(PortType::Vec4))
                            .child(legend_pill(PortType::Texture2D)),
                    ),
            )
            // 2. Selected Node Inspector & Parameter Steppers.
            .child(
                div()
                    .w_full()
                    .rounded(px(10.0))
                    .bg(hsla(0.62, 0.22, 0.125, 1.0))
                    .border_1()
                    .border_color(hsla(0.62, 0.18, 0.24, 0.95))
                    .p(px(10.0))
                    .flex()
                    .flex_col()
                    .gap(px(7.0))
                    .when_some(selected_info.clone(), |panel, (nid, data)| {
                        panel
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.0))
                                            .child(
                                                div()
                                                    .w(px(7.0))
                                                    .h(px(7.0))
                                                    .rounded_full()
                                                    .bg(data.category().badge_color()),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.5))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(hsla(0.0, 0.0, 0.95, 1.0))
                                                    .child(data.title.clone()),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(9.5))
                                            .text_color(hsla(0.60, 0.14, 0.68, 0.9))
                                            .child(data.subtitle.clone()),
                                    ),
                            )
                            .when(data.has_param_a(), |p| {
                                p.child(self.render_param_stepper(
                                    nid,
                                    false,
                                    data.param_a_label,
                                    data.param_a,
                                    cx,
                                ))
                            })
                            .when(data.has_param_b(), |p| {
                                p.child(self.render_param_stepper(
                                    nid,
                                    true,
                                    data.param_b_label,
                                    data.param_b,
                                    cx,
                                ))
                            })
                            .when(!data.has_param_a() && !data.has_param_b(), |p| {
                                p.child(
                                    div()
                                        .text_size(px(10.0))
                                        .text_color(hsla(0.60, 0.12, 0.65, 0.9))
                                        .child("No scalar parameters on this node."),
                                )
                            })
                    })
                    .when(selected_info.is_none(), |panel| {
                        panel.child(
                            div()
                                .text_size(px(10.0))
                                .text_color(hsla(0.60, 0.12, 0.65, 0.9))
                                .child("Select a node to inspect parameters."),
                        )
                    }),
            )
            // 3. Live Topological WGSL Fragment Shader Preview + Copy WGSL + Selectable Lines.
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.0))
                    .w_full()
                    .rounded(px(10.0))
                    .bg(hsla(0.62, 0.25, 0.075, 1.0))
                    .border_1()
                    .border_color(hsla(0.62, 0.18, 0.22, 0.95))
                    .p(px(10.0))
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .overflow_hidden()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(hsla(0.54, 0.82, 0.72, 1.0))
                                    .child("Live WGSL Fragment Shader (Preview)"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .text_size(px(9.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(if self.cached_has_cycle {
                                                hsla(0.02, 0.86, 0.64, 0.98)
                                            } else {
                                                hsla(0.43, 0.75, 0.58, 0.95)
                                            })
                                            .child(if self.cached_has_cycle {
                                                "Cycle Detected"
                                            } else {
                                                "DAG Valid"
                                            }),
                                    )
                                    .child(
                                        div()
                                            .id("copy-wgsl-btn")
                                            .px(px(6.0))
                                            .py(px(2.0))
                                            .rounded(px(4.5))
                                            .bg(hsla(0.62, 0.20, 0.18, 0.95))
                                            .border_1()
                                            .border_color(hsla(0.62, 0.18, 0.30, 0.9))
                                            .text_size(px(9.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(hsla(0.60, 0.14, 0.88, 0.98))
                                            .cursor_pointer()
                                            .hover(|s| s.bg(hsla(0.54, 0.56, 0.30, 0.95)))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.write_to_clipboard(ClipboardItem::new_string(
                                                    wgsl_copy.clone(),
                                                ));
                                                this.status_banner =
                                                    "Copied generated WGSL fragment shader to clipboard."
                                                        .into();
                                                cx.notify();
                                            }))
                                            .child("Copy WGSL"),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .id("wgsl-code-scroll")
                            .flex_1()
                            .min_h(px(0.0))
                            .overflow_y_scroll()
                            .cursor_text()
                            .flex()
                            .flex_col()
                            .gap(px(2.5))
                            .children(self.cached_wgsl.lines().enumerate().map(|(ix, line)| {
                                let col = if line.trim_start().starts_with("//") {
                                    hsla(0.60, 0.14, 0.52, 0.95)
                                } else if line.trim_start().starts_with("@")
                                    || line.trim_start().starts_with("fn ")
                                    || line.trim_start().starts_with("return ")
                                {
                                    hsla(0.73, 0.82, 0.78, 0.98)
                                } else {
                                    hsla(0.57, 0.26, 0.84, 0.95)
                                };
                                div()
                                    .text_size(px(9.2))
                                    .text_color(col)
                                    .child(
                                        SelectableText::new(("wgsl-line", ix), line.to_owned())
                                            .selection_color(wgsl_selection_tint),
                                    )
                            })),
                    ),
            )
    }

    fn render_param_stepper(
        &self,
        node_id: NodeId,
        is_param_b: bool,
        label: &'static str,
        value: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let dec_id = if is_param_b {
            "param-b-dec"
        } else {
            "param-a-dec"
        };
        let inc_id = if is_param_b {
            "param-b-inc"
        } else {
            "param-a-inc"
        };
        let step_btn = |id: &'static str, text: &'static str| {
            div()
                .id(id)
                .w(px(22.0))
                .h(px(20.0))
                .rounded(px(4.0))
                .bg(hsla(0.62, 0.20, 0.20, 1.0))
                .border_1()
                .border_color(hsla(0.62, 0.18, 0.32, 0.9))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(11.0))
                .font_weight(FontWeight::BOLD)
                .text_color(hsla(0.0, 0.0, 0.92, 1.0))
                .cursor_pointer()
                .hover(|s| s.bg(hsla(0.54, 0.62, 0.34, 1.0)))
                .child(text)
        };
        div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_size(px(10.5))
                    .text_color(hsla(0.60, 0.14, 0.78, 0.95))
                    .child(label),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        step_btn(dec_id, "-").on_click(cx.listener(move |this, _, _, cx| {
                            this.nudge_param(node_id, is_param_b, -1.0, cx);
                        })),
                    )
                    .child(
                        div()
                            .w(px(44.0))
                            .text_size(px(10.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(0.54, 0.88, 0.74, 1.0))
                            .flex()
                            .justify_center()
                            .child(format!("{value:.2}")),
                    )
                    .child(
                        step_btn(inc_id, "+").on_click(cx.listener(move |this, _, _, cx| {
                            this.nudge_param(node_id, is_param_b, 1.0, cx);
                        })),
                    ),
            )
    }

    fn render_quick_add_popup(
        &self,
        menu: &QuickAddMenu,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let clamped = self.canvas.read(cx).clamp_overlay_pos(
            menu.wire.view_pos,
            ViewSize::new(228.0, 268.0),
            12.0,
        );
        let left = clamped.x;
        let top = clamped.y;
        let filtered = menu.filtered();

        div()
            .id("quick-add-popup")
            .track_focus(&self.quick_add_focus)
            .on_key_down(cx.listener(Self::handle_quick_add_key_down))
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(228.0))
            .rounded(px(9.0))
            .bg(hsla(0.62, 0.24, 0.13, 0.98))
            .border_1()
            .border_color(menu.origin_ty.color())
            .p(px(6.0))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(
                div()
                    .px(px(6.0))
                    .py(px(4.0))
                    .border_b_1()
                    .border_color(hsla(0.62, 0.18, 0.24, 0.9))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(10.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(0.0, 0.0, 0.94, 1.0))
                            .child(format!("Add Compatible ({})", menu.origin_ty.label())),
                    )
                    .child(
                        div()
                            .id("quick-add-close")
                            .text_size(px(10.0))
                            .text_color(hsla(0.60, 0.14, 0.65, 1.0))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.quick_add = None;
                                cx.notify();
                            }))
                            .child("Esc"),
                    ),
            )
            // Live keyboard search filter box
            .child(
                div()
                    .px(px(7.0))
                    .py(px(4.0))
                    .rounded(px(5.0))
                    .bg(hsla(0.62, 0.26, 0.09, 1.0))
                    .border_1()
                    .border_color(hsla(0.62, 0.18, 0.28, 0.9))
                    .text_size(px(10.0))
                    .text_color(if menu.query.is_empty() {
                        hsla(0.60, 0.12, 0.52, 0.95)
                    } else {
                        hsla(0.0, 0.0, 0.95, 1.0)
                    })
                    .child(if menu.query.is_empty() {
                        "Type to filter · Enter to add...".to_owned()
                    } else {
                        format!("{}|", menu.query)
                    }),
            )
            .when(filtered.is_empty(), |box_el| {
                box_el.child(
                    div()
                        .px(px(7.0))
                        .py(px(6.0))
                        .text_size(px(10.0))
                        .text_color(hsla(0.60, 0.12, 0.58, 0.9))
                        .child("No matching compatible nodes."),
                )
            })
            .children(filtered.into_iter().enumerate().map(|(idx, tmpl)| {
                div()
                    .id(("quick-add-item", idx))
                    .px(px(7.0))
                    .py(px(5.0))
                    .rounded(px(5.0))
                    .bg(if idx == 0 {
                        hsla(0.54, 0.42, 0.20, 0.82)
                    } else {
                        hsla(0.0, 0.0, 0.0, 0.0)
                    })
                    .cursor_pointer()
                    .hover(|s| s.bg(hsla(0.54, 0.50, 0.26, 0.95)))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.commit_quick_add(tmpl, window, cx);
                    }))
                    .child(
                        div()
                            .w(px(6.5))
                            .h(px(6.5))
                            .rounded_full()
                            .bg(tmpl.category().badge_color()),
                    )
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(hsla(0.0, 0.0, 0.92, 0.96))
                            .child(tmpl.label()),
                    )
            }))
    }

    fn render_search(&self, search: &NodeSearch, cx: &mut Context<Self>) -> impl IntoElement {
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

    fn render_context_menu(
        &self,
        request: ContextMenuRequest,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let graph = self.store.read(cx).graph();
        let node = match request.target {
            HitTarget::Node(node) | HitTarget::Resize(node, _) | HitTarget::Connect(node, _) => {
                Some(node)
            }
            HitTarget::Port(port) => graph.ports.get(&port).map(|port| port.node),
            _ => None,
        };
        let (heading, rows): (&str, Vec<(&str, Option<StudioAction>)>) = if let Some(node) = node {
            let mut rows: Vec<_> = [("Rename  F2", Some(StudioAction::Rename(node)))]
                .into_iter()
                .chain(
                    node_state_actions(graph, &[node])
                        .into_iter()
                        .map(|(label, action)| (label, Some(action))),
                )
                .collect();
            let group = (!self.alignment_targets(cx).is_empty()).then_some(StudioAction::Group);
            rows.insert(rows.len() - 1, ("Group Selected", group));
            ("Node", rows)
        } else if let HitTarget::Edge(edge)
        | HitTarget::Bend(edge)
        | HitTarget::Reconnect(edge, _) = request.target
        {
            (
                "Wire",
                vec![
                    (
                        "Insert Reroute Knot",
                        Some(StudioAction::InsertReroute(edge, request.view_pos)),
                    ),
                    ("Route Around Cards", Some(StudioAction::RouteWire(edge))),
                    ("Delete Wire", Some(StudioAction::DeleteWire(edge))),
                ],
            )
        } else {
            (
                "Quick Add Node",
                NodeTemplate::ALL
                    .iter()
                    .map(|&template| {
                        (
                            template.label(),
                            Some(StudioAction::AddNode(template, request.canvas_pos)),
                        )
                    })
                    .chain([
                        ("Shoal DAG Layout", Some(StudioAction::Layout)),
                        ("Fit View", Some(StudioAction::Fit)),
                    ])
                    .collect(),
            )
        };
        let pos = self.canvas.read(cx).clamp_overlay_pos(
            request.view_pos,
            ViewSize::new(204.0, 36.0 + rows.len() as f32 * 26.0),
            8.0,
        );
        studio_panel()
            .id("shader-context-menu")
            .occlude()
            .track_focus(&self.context_menu_focus)
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.context_menu = None;
                cx.notify();
            }))
            .absolute()
            .left(px(pos.x))
            .top(px(pos.y))
            .w(px(204.0))
            .p(px(5.0))
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(24.0))
                    .px(px(7.0))
                    .flex()
                    .items_center()
                    .border_b_1()
                    .border_color(hsla(0.62, 0.18, 0.28, 1.0))
                    .text_size(px(10.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(0.60, 0.16, 0.68, 1.0))
                    .child(heading.to_owned()),
            )
            .children(rows.into_iter().map(|(label, action)| {
                chrome_button(label.to_owned(), label.to_owned())
                    .h(px(26.0))
                    .justify_start()
                    .when(action.is_none(), |row| row.opacity(0.40))
                    .when_some(action, |row, action| {
                        row.on_click(cx.listener(move |this, _, window, cx| {
                            this.run_action(&action, window, cx)
                        }))
                    })
            }))
    }
}

impl Render for ShaderGraphWorkspace {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.refresh_shader_outputs(cx);

        div()
            .size_full()
            .capture_key_down(cx.listener(Self::handle_workspace_key))
            .bg(hsla(0.62, 0.24, 0.085, 1.0))
            .flex()
            .flex_col()
            .child(self.render_toolbar(cx))
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.0))
                    .w_full()
                    .flex()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .h_full()
                            .relative()
                            .child(self.canvas.clone())
                            .when_some(self.quick_add.as_ref(), |pane, menu| {
                                pane.child(self.render_quick_add_popup(menu, cx))
                            })
                            .when_some(self.search.as_ref(), |pane, search| {
                                pane.child(self.render_search(search, cx))
                            })
                            .when_some(self.context_menu, |pane, request| {
                                pane.child(self.render_context_menu(request, cx))
                            }),
                    )
                    .child(self.render_inspector(cx)),
            )
            .child(
                div()
                    .w_full()
                    .h(px(26.0))
                    .px(px(12.0))
                    .bg(hsla(0.62, 0.24, 0.095, 1.0))
                    .border_t_1()
                    .border_color(hsla(0.62, 0.18, 0.21, 0.95))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(10.0))
                            .text_color(hsla(0.60, 0.16, 0.76, 0.95))
                            .child(self.status_banner.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(9.5))
                            .text_color(hsla(0.60, 0.14, 0.58, 0.95))
                            .child("Blueprint Preset · Ctrl+C/V/D · Ctrl+Z/Y · Ctrl+RightDrag Cut"),
                    ),
            )
    }
}

fn preview_pointer_drag(
    canvas: &FlowCanvas<ShaderStore>,
    start: ViewPoint,
    path: impl IntoIterator<Item = ViewPoint>,
    cx: &mut Context<FlowCanvas<ShaderStore>>,
) {
    let viewport_size = canvas.viewport_size();
    let sample = |pos, click_count| {
        PointerSample::new(
            pos,
            PointerButton::Left,
            ModifiersState::default(),
            viewport_size,
            0.0,
            click_count,
        )
    };
    // Leave the startup demo gesture active for the first painted frame.
    canvas.source().update(cx, |source, _| {
        let mut engine = canvas.engine_mut();
        let context = InputContext::default();
        engine.dispatch(source, CanvasInput::PointerDown(sample(start, 1)), context);
        for pos in path {
            engine.dispatch(source, CanvasInput::PointerMove(sample(pos, 0)), context);
        }
    });
    cx.notify();
}

fn comment_fit_options() -> ContainerFitOptions {
    ContainerFitOptions::new(ContainerFitMode::Tight, COMMENT_PADDING)
}

fn shoal_layout_changes(
    store: &ShaderStore,
    view: &CanvasView,
) -> Result<Vec<GraphChange>, LayoutError> {
    let mut request = LayoutRequest::shoal()
        .with_geometry(LayoutGeometry::from_view(store, view))
        .with_constraints(LayoutConstraints::default().with_group_padding(COMMENT_PADDING));
    if let LayoutAlgorithm::Shoal(options) = &mut request.algorithm {
        options.spacing = LayoutSpacing {
            nodesep: 32.0,
            ranksep: 72.0,
            edgesep: 20.0,
        };
    }
    let result = layout(store, &request)?;
    let apply = LayoutApplyOptions::fitted(&request.geometry, comment_fit_options());
    Ok(result.into_changes(store, &apply))
}

fn studio_input(
    placeholder: &'static str,
    window: &mut Window,
    cx: &mut Context<InputState>,
) -> InputState {
    let mut input = InputState::new(window, cx).placeholder(placeholder);
    input.set_editor_style(InputEditorStyle {
        foreground: hsla(0.60, 0.14, 0.95, 1.0),
        muted_foreground: hsla(0.60, 0.16, 0.67, 1.0),
        selection: hsla(0.53, 0.61, 0.47, 0.45),
        caret: hsla(0.53, 0.80, 0.74, 1.0),
        ..Default::default()
    });
    input
}

fn studio_panel() -> Div {
    div()
        .rounded(px(8.0))
        .bg(hsla(0.62, 0.23, 0.135, 0.99))
        .border_1()
        .border_color(hsla(0.62, 0.19, 0.35, 0.95))
        .shadow_md()
}

fn chrome_button(
    id: impl Into<gpui_kit::ElementId>,
    label: impl Into<gpui_kit::SharedString>,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .flex()
        .justify_center()
        .items_center()
        .px(px(7.0))
        .py(px(3.0))
        .rounded(px(5.0))
        .text_size(px(11.0))
        .text_color(hsla(0.60, 0.14, 0.90, 1.0))
        .whitespace_nowrap()
        .cursor_pointer()
        .hover(|style| style.bg(hsla(0.54, 0.37, 0.24, 1.0)))
        .child(label.into())
}

fn is_shader_node(graph: &ShaderGraph, id: &NodeId) -> bool {
    graph
        .nodes
        .get(id)
        .is_some_and(|node| !node.data.is_comment_group())
}

fn node_state_actions(graph: &ShaderGraph, nodes: &[NodeId]) -> [(&'static str, StudioAction); 4] {
    let all_muted = nodes
        .iter()
        .all(|id| graph.nodes.get(id).is_some_and(|node| node.muted));
    let all_locked = nodes.iter().all(|id| {
        graph
            .nodes
            .get(id)
            .is_some_and(|node| node.draggable == Some(false))
    });
    [
        (
            if all_muted { "Unmute" } else { "Mute" },
            StudioAction::Mute(nodes.to_vec(), !all_muted),
        ),
        (
            if all_locked { "Unlock" } else { "Lock" },
            StudioAction::Lock(nodes.to_vec(), !all_locked),
        ),
        ("Dissolve", StudioAction::Dissolve(nodes.to_vec())),
        ("Delete", StudioAction::DeleteNodes(nodes.to_vec())),
    ]
}

fn shader_search_hits(graph: &ShaderGraph, query: &str) -> Vec<NodeId> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return Vec::new();
    }
    let matches = |text: &str| text.to_lowercase().contains(&query);
    let mut hits: Vec<_> = graph
        .nodes
        .values()
        .filter(|node| matches(&node.data.title) || matches(&node.data.subtitle))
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

fn rename_shader_node(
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

fn dissolve_shader_nodes(
    store: &mut ShaderStore,
    nodes: &[NodeId],
) -> Result<(), jellyflow::StoreError> {
    if let [node] = nodes {
        store.dissolve_node(*node)?;
        return Ok(());
    }
    store.transaction(|tx| {
        for &node in nodes {
            tx.dissolve_node(node)?;
        }
        Ok(())
    })
}

fn commit_shader_splice(store: &mut ShaderStore, request: DropRequest) -> DropCommitOutcome {
    let (None, DropIntent::SpliceEdge { edge, .. }) =
        (request.external_payload_id, request.preview.intent)
    else {
        return DropCommitOutcome::Unhandled;
    };
    let &[node] = request.drag_roots.as_slice() else {
        return DropCommitOutcome::Rejected(CommitError::Validation(
            "Wire splicing requires exactly one shader node.".into(),
        ));
    };
    let Some((input, output)) = find_compatible_splice_ports(store.graph(), edge, node) else {
        return DropCommitOutcome::Rejected(CommitError::Validation(
            "The node has no available compatible sockets for this wire.".into(),
        ));
    };
    let mut batch = request.default_batch;
    batch.changes.push(GraphChange::SpliceNodeOntoEdge {
        edge,
        node,
        in_anchor: EdgeAnchor::Port(input),
        out_anchor: EdgeAnchor::Port(output),
        allow_replace_existing: false,
    });
    match store.apply_change_batch(&batch) {
        ApplyOutcome::Applied(receipt) => DropCommitOutcome::Committed {
            receipt,
            semantic_completed: true,
        },
        ApplyOutcome::Rejected(error) => DropCommitOutcome::Rejected(error),
        _ => DropCommitOutcome::Noop,
    }
}

/// Finds a non-destructive, slot-ordered compatible `(in_port, out_port)` pair on `node_id` for
/// splicing into `edge_id`.
///
/// Prefers unconnected compatible inputs in deterministic `(slot, id)` order and refuses to
/// overwrite an already-wired `PortCapacity::Single` input so dragging a busy node over an
/// unrelated wire never silently destroys its existing connections.
pub fn find_compatible_splice_ports(
    graph: &crate::model::ShaderGraph,
    edge_id: EdgeId,
    node_id: NodeId,
) -> Option<(jellyflow::PortId, jellyflow::PortId)> {
    let edge = graph.edges.get(&edge_id)?;
    if edge.source == node_id || edge.target == node_id {
        return None;
    }
    let (EdgeAnchor::Port(sp), EdgeAnchor::Port(tp)) = (edge.source_anchor, edge.target_anchor)
    else {
        return None;
    };
    let src_ty = graph.ports.get(&sp)?.data.ty;
    let dst_ty = graph.ports.get(&tp)?.data.ty;

    let mut in_ports: Vec<_> = graph
        .ports
        .values()
        .filter(|p| p.node == node_id && p.direction == PortDirection::In)
        .collect();
    let mut out_ports: Vec<_> = graph
        .ports
        .values()
        .filter(|p| p.node == node_id && p.direction == PortDirection::Out)
        .collect();
    in_ports.sort_by_key(|p| (p.data.slot, p.id));
    out_ports.sort_by_key(|p| (p.data.slot, p.id));

    let is_port_wired = |pid: jellyflow::PortId| {
        graph.edges.values().any(|e| {
            e.id != edge_id
                && (e.source_anchor == EdgeAnchor::Port(pid)
                    || e.target_anchor == EdgeAnchor::Port(pid))
        })
    };

    // Only accept inputs that are either free OR multi-capacity so splicing is non-destructive.
    let matched_in = in_ports.iter().find(|p| {
        src_ty.can_connect_to(p.data.ty)
            && (p.capacity != PortCapacity::Single || !is_port_wired(p.id))
    })?;
    let matched_out = out_ports.iter().find(|p| {
        p.data.ty.can_connect_to(dst_ty)
            && (p.capacity != PortCapacity::Single || !is_port_wired(p.id))
    })?;
    Some((matched_in.id, matched_out.id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{
        NodeTemplate, PortType, build_initial_shader_graph, generate_wgsl,
        generate_wgsl_with_diagnostics,
    };
    use jellyflow::{CanvasEffects, CanvasEngine};

    fn drag_onto_wire(store: &mut ShaderStore, node: NodeId, edge: EdgeId) -> CanvasEffects {
        let mut engine = CanvasEngine::new(CanvasProfile::shader_graph());
        let viewport_size = ViewSize::new(1760.0, 940.0);
        let mount = engine.begin_frame(store, viewport_size);
        engine.finish_frame(store, mount, []);
        let start = engine
            .view()
            .node_rect(store, node)
            .and_then(|rect| rect.center())
            .expect("the dragged node has a canvas rect");
        let target = engine
            .view()
            .edge_route(edge)
            .expect("the wire is routed")
            .path
            .sample(EdgePathAnchor::Center)
            .expect("the wire has a midpoint")
            .point;
        let viewport = engine.viewport();
        let pointer = |pos, timestamp_secs| {
            PointerSample::new(
                viewport.screen_point_for_canvas(pos).unwrap(),
                PointerButton::Left,
                ModifiersState::default(),
                viewport_size,
                timestamp_secs,
                1,
            )
        };
        let context = InputContext::default();
        engine.dispatch(
            store,
            CanvasInput::PointerDown(pointer(start, 1.0)),
            context,
        );
        engine.dispatch(
            store,
            CanvasInput::PointerMove(pointer(target, 1.1)),
            context,
        );
        engine.dispatch_with_drop_handler(
            store,
            CanvasInput::PointerUp(pointer(target, 1.2)),
            context,
            commit_shader_splice,
        )
    }

    #[test]
    fn port_type_compatibility_rules_enforce_shader_casts_and_reject_invalid_pairs() {
        assert!(PortType::Float.can_connect_to(PortType::Float));
        assert!(PortType::Float.can_connect_to(PortType::Vec3));
        assert!(PortType::Float.can_connect_to(PortType::Vec4));
        assert!(PortType::Vec4.can_connect_to(PortType::Vec3));
        assert!(PortType::Vec3.can_connect_to(PortType::Vec4));
        assert!(PortType::Texture2D.can_connect_to(PortType::Texture2D));

        assert!(!PortType::Vec2.can_connect_to(PortType::Vec3));
        assert!(!PortType::Float.can_connect_to(PortType::Texture2D));
        assert!(!PortType::Texture2D.can_connect_to(PortType::Vec4));
    }

    #[test]
    fn double_click_reroute_insertion_and_undo_redo_are_atomic() {
        let mut seed = build_initial_shader_graph();
        let edge_id = seed.cut_target_edges[0];
        let orig_nodes = seed.store.graph().nodes.len();
        let orig_edges = seed.store.graph().edges.len();

        let (node, ports) = NodeTemplate::Reroute(PortType::Float)
            .build_node_and_ports(CanvasPoint::new(760.0, 120.0));
        let in_p = ports
            .iter()
            .find(|p| p.direction == PortDirection::In)
            .unwrap()
            .id;
        let out_p = ports
            .iter()
            .find(|p| p.direction == PortDirection::Out)
            .unwrap()
            .id;

        let (nid, e1, e2) = seed
            .store
            .insert_node_onto_edge(
                edge_id,
                node,
                ports,
                EdgeAnchor::Port(in_p),
                EdgeAnchor::Port(out_p),
            )
            .expect("insert reroute onto edge");
        assert_eq!(seed.store.graph().nodes.len(), orig_nodes + 1);
        assert_eq!(seed.store.graph().edges.len(), orig_edges + 1);
        assert!(seed.store.graph().edges.contains_key(&e1));
        assert!(seed.store.graph().edges.contains_key(&e2));
        assert!(!seed.store.graph().edges.contains_key(&edge_id));

        assert!(seed.store.undo());
        assert_eq!(seed.store.graph().nodes.len(), orig_nodes);
        assert_eq!(seed.store.graph().edges.len(), orig_edges);
        assert!(seed.store.graph().edges.contains_key(&edge_id));
        assert!(!seed.store.graph().nodes.contains_key(&nid));

        assert!(seed.store.redo());
        assert!(seed.store.graph().nodes.contains_key(&nid));
        assert!(seed.store.graph().edges.contains_key(&e1));
        assert!(seed.store.graph().edges.contains_key(&e2));
    }

    #[test]
    fn drop_on_edge_splice_prefers_free_slot_and_rejects_already_occupied_inputs() {
        let mut seed = build_initial_shader_graph();
        let edge_id = seed.cut_target_edges[0]; // Simplex Noise (Float) -> Color Ramp (Float)
        let original_pos = CanvasPoint::new(670.0, 615.0);
        let (node, ports) = NodeTemplate::Multiply.build_node_and_ports(original_pos);
        let mul_in_a = ports.iter().find(|p| p.key == "a").unwrap().id;
        let mul_in_b = ports.iter().find(|p| p.key == "b").unwrap().id;
        let mul_id = seed
            .store
            .add_node_with_ports(node, ports)
            .expect("add multiply node");

        // Fresh Multiply selects slot 0 (`a`) deterministically.
        let (in_p, _) = find_compatible_splice_ports(seed.store.graph(), edge_id, mul_id)
            .expect("multiply node must be splice-compatible with Float wire");
        assert_eq!(in_p, mul_in_a, "must select free slot 0 first");

        // If slot 0 (`a`) is already wired, splice skips to free slot 1 (`b`) non-destructively!
        let noise_src = seed.store.graph().ports[&seed.noise_out_port].node;
        let (wire_a, _) = seed
            .store
            .connect(
                ConnectionEndpoint::port(noise_src, seed.noise_out_port),
                ConnectionEndpoint::port(mul_id, mul_in_a),
                EdgeKind::Flow,
            )
            .expect("wire slot a");
        let (in_p2, _) = find_compatible_splice_ports(seed.store.graph(), edge_id, mul_id)
            .expect("must fall back to free slot b");
        assert_eq!(
            in_p2, mul_in_b,
            "must skip occupied slot a and use free slot b"
        );

        // Once BOTH compatible single inputs are occupied, splice returns None (non-destructive).
        let (wire_b, _) = seed
            .store
            .connect(
                ConnectionEndpoint::port(noise_src, seed.noise_out_port),
                ConnectionEndpoint::port(mul_id, mul_in_b),
                EdgeKind::Flow,
            )
            .expect("wire slot b");
        assert!(
            find_compatible_splice_ports(seed.store.graph(), edge_id, mul_id).is_none(),
            "must refuse destructive splice when all compatible single inputs are wired"
        );

        let before = seed.store.revisions();
        let rejected = drag_onto_wire(&mut seed.store, mul_id, edge_id);
        assert!(matches!(
            rejected.apply_outcome,
            Some(ApplyOutcome::Rejected(CommitError::Validation(_)))
        ));
        assert!(
            rejected
                .events
                .iter()
                .all(|event| !matches!(event, CanvasEvent::DropCommitted { .. }))
        );
        assert_eq!(seed.store.revisions(), before);
        assert_eq!(seed.store.graph().nodes[&mul_id].pos, original_pos);
        for edge in [edge_id, wire_a, wire_b] {
            assert!(seed.store.graph().edges.contains_key(&edge));
        }

        // Free just slot B and complete the same gesture in one undo step.
        assert!(seed.store.undo());
        assert!(!seed.store.graph().edges.contains_key(&wire_b));
        let applied = drag_onto_wire(&mut seed.store, mul_id, edge_id);
        let Some(ApplyOutcome::Applied(receipt)) = &applied.apply_outcome else {
            panic!("splice must apply: {applied:?}");
        };
        assert!(applied.events.iter().any(|event| matches!(event,
            CanvasEvent::DropCommitted { preview, .. } if preview.target_edge == Some(edge_id)
        )));
        assert_eq!(receipt.summary.removed_edges, [edge_id]);
        assert_eq!(receipt.summary.added_edges.len(), 2);
        let graph = seed.store.graph();
        assert!(graph.edges.contains_key(&wire_a));
        assert!(
            receipt
                .summary
                .added_edges
                .iter()
                .any(|id| graph.edges[id].target_anchor == EdgeAnchor::Port(mul_in_b))
        );
        assert_ne!(graph.nodes[&mul_id].pos, original_pos);

        let wgsl = generate_wgsl(graph);
        assert!(wgsl.contains("mul"), "WGSL must emit spliced Multiply node");
        assert!(wgsl.contains("irid_ramp("));
        assert!(
            wgsl.contains(".rgb"),
            "WGSL must emit Vec4->Vec3 implicit cast"
        );

        assert!(seed.store.undo());
        let graph = seed.store.graph();
        assert_eq!(graph.nodes[&mul_id].pos, original_pos);
        assert!(graph.edges.contains_key(&edge_id));
        assert!(graph.edges.contains_key(&wire_a));
        assert!(
            receipt
                .summary
                .added_edges
                .iter()
                .all(|id| !graph.edges.contains_key(id))
        );
    }

    #[test]
    fn search_matches_titles_subtitles_and_socket_labels() {
        let seed = build_initial_shader_graph();
        let graph = seed.store.graph();
        let master = graph
            .nodes
            .values()
            .find(|node| node.data.kind == ShaderNodeKind::PbrMaster)
            .unwrap();
        assert_eq!(
            shader_search_hits(graph, "  cOLOr rAMp  "),
            vec![seed.color_ramp_node]
        );
        assert_eq!(
            shader_search_hits(graph, "fragment output"),
            vec![master.id]
        );
        assert_eq!(shader_search_hits(graph, "BASE COLOR"), vec![master.id]);
        assert!(shader_search_hits(graph, " ").is_empty());
        assert!(shader_search_hits(graph, "not present").is_empty());
    }

    #[test]
    fn rename_commit_trims_draft_and_records_only_actual_changes() {
        let mut seed = build_initial_shader_graph();
        let node = seed.color_ramp_node;
        let original = seed.store.graph().nodes[&node].data.title.clone();
        assert!(!rename_shader_node(&mut seed.store, node, "   ").unwrap());
        assert!(!rename_shader_node(&mut seed.store, node, &original).unwrap());
        assert!(!seed.store.can_undo());

        assert!(rename_shader_node(&mut seed.store, node, "  New Ramp  ").unwrap());
        assert_eq!(seed.store.graph().nodes[&node].data.title, "New Ramp");
        assert!(seed.store.undo());
        assert_eq!(seed.store.graph().nodes[&node].data.title, original);
        assert!(!seed.store.can_undo());
    }

    #[test]
    fn multi_node_mute_lock_and_dissolve_each_use_one_undo_step() {
        let mut seed = build_initial_shader_graph();
        let edge = seed.cut_target_edges[0];
        let (node, ports) = NodeTemplate::Reroute(PortType::Float)
            .build_node_and_ports(CanvasPoint::new(760.0, 120.0));
        let in_anchor = EdgeAnchor::Port(
            ports
                .iter()
                .find(|p| p.direction == PortDirection::In)
                .unwrap()
                .id,
        );
        let out_anchor = EdgeAnchor::Port(
            ports
                .iter()
                .find(|p| p.direction == PortDirection::Out)
                .unwrap()
                .id,
        );
        let (knot, upstream, downstream) = seed
            .store
            .insert_node_onto_edge(edge, node, ports, in_anchor, out_anchor)
            .unwrap();
        let nodes = [seed.color_ramp_node, knot];
        seed.store.set_nodes_muted([knot], true).unwrap();
        seed.store
            .set_nodes_locked([seed.color_ramp_node], true)
            .unwrap();
        seed.store.clear_history();
        let wired = seed.store.graph().edges.clone();
        let ports = seed.store.graph().ports.clone();

        assert!(seed.store.set_nodes_muted(nodes, true).unwrap());
        assert!(seed.store.set_nodes_locked(nodes, true).unwrap());
        assert!(nodes.iter().all(|id| {
            let n = &seed.store.graph().nodes[id];
            n.muted && n.draggable == Some(false) && n.resizable == Some(false)
        }));
        assert!(seed.store.undo());
        assert_eq!(
            seed.store.graph().nodes[&seed.color_ramp_node].draggable,
            Some(false)
        );
        assert_ne!(seed.store.graph().nodes[&knot].draggable, Some(false));
        assert!(nodes.iter().all(|id| seed.store.graph().nodes[id].muted));
        assert!(seed.store.undo());
        assert!(!seed.store.graph().nodes[&seed.color_ramp_node].muted);
        assert!(seed.store.graph().nodes[&knot].muted);
        assert!(!seed.store.can_undo());

        dissolve_shader_nodes(&mut seed.store, &[knot]).unwrap();
        assert!(!seed.store.graph().nodes.contains_key(&knot));
        assert!(!seed.store.graph().edges.contains_key(&upstream));
        assert!(!seed.store.graph().edges.contains_key(&downstream));
        assert!(seed.store.graph().edges.values().any(|edge| {
            edge.source_anchor == wired[&upstream].source_anchor
                && edge.target_anchor == wired[&downstream].target_anchor
        }));
        assert!(seed.store.undo());
        assert_eq!(seed.store.graph().edges, wired);
        assert_eq!(seed.store.graph().ports, ports);
        assert!(seed.store.graph().nodes[&knot].muted);
        assert!(!seed.store.can_undo());
        assert!(seed.store.redo());
        assert!(!seed.store.graph().nodes.contains_key(&knot));
    }

    #[test]
    fn wgsl_avoids_reserved_in_handles_texture_reroute_and_reports_cycles() {
        let mut seed = build_initial_shader_graph();
        let codegen = generate_wgsl_with_diagnostics(seed.store.graph());
        assert!(
            !codegen.has_cycle,
            "initial shader graph must be a valid DAG"
        );
        assert!(
            codegen.source.contains("fn fs_main(input: VertexOut)"),
            "WGSL must avoid reserved keyword `in`"
        );
        assert!(
            !codegen.source.contains("(in: VertexOut)") && !codegen.source.contains("in.uv"),
            "WGSL must never emit reserved identifier `in`"
        );
        assert!(
            codegen.source.contains("clamp(") && codegen.source.contains("-("),
            "WGSL must match CPU preview UVScroll Y-offset and PBR roughness blend"
        );

        // Insert a disconnected Vec2 Reroute and a Texture2D Reroute onto the Plasma Map wire:
        // neither may emit invalid WGSL `let ...: vec2<f32> = 0.0` or `let ...: texture_2d<f32>`.
        let (vec2_rr, vec2_ports) = NodeTemplate::Reroute(PortType::Vec2)
            .build_node_and_ports(CanvasPoint::new(100.0, 500.0));
        seed.store
            .add_node_with_ports(vec2_rr, vec2_ports)
            .expect("add disconnected vec2 reroute");

        let tex_edge = seed
            .store
            .graph()
            .edges
            .values()
            .find(|e| {
                matches!(e.source_anchor, EdgeAnchor::Port(pid)
                    if seed.store.graph().ports.get(&pid).is_some_and(|p| p.data.ty == PortType::Texture2D))
            })
            .expect("texture edge exists")
            .id;
        let (tex_rr, tex_ports) = NodeTemplate::Reroute(PortType::Texture2D)
            .build_node_and_ports(CanvasPoint::new(300.0, 340.0));
        let tex_in = tex_ports
            .iter()
            .find(|p| p.direction == PortDirection::In)
            .unwrap()
            .id;
        let tex_out = tex_ports
            .iter()
            .find(|p| p.direction == PortDirection::Out)
            .unwrap()
            .id;
        seed.store
            .insert_node_onto_edge(
                tex_edge,
                tex_rr,
                tex_ports,
                EdgeAnchor::Port(tex_in),
                EdgeAnchor::Port(tex_out),
            )
            .expect("insert Texture2D reroute");

        let wgsl = generate_wgsl(seed.store.graph());
        assert!(
            wgsl.contains("vec2<f32> = vec2<f32>(0.0)"),
            "disconnected Vec2 reroute must use typed zero fallback: {wgsl}"
        );
        assert!(
            !wgsl.contains("let rr") || !wgsl.contains(": texture_2d<f32> ="),
            "Texture2D reroute must never emit illegal `let ...: texture_2d<f32>` binding: {wgsl}"
        );

        // Non-Flow Reference edge creating a back-link must NOT trip cycle detection;
        // a Flow cycle in a raw graph MUST set `has_cycle == true`.
        let mut cyc_graph = seed.store.graph().clone();
        let (n1, p1) = NodeTemplate::Invert.build_node_and_ports(CanvasPoint::new(50.0, 600.0));
        let (n2, p2) = NodeTemplate::Invert.build_node_and_ports(CanvasPoint::new(250.0, 600.0));
        let n1_id = cyc_graph.add_node(n1);
        let n2_id = cyc_graph.add_node(n2);
        for p in p1.into_iter().chain(p2) {
            cyc_graph.add_port(p);
        }
        let mut e_a = jellyflow::Edge::between_nodes(n1_id, n2_id);
        e_a.kind = EdgeKind::Flow;
        let mut e_b = jellyflow::Edge::between_nodes(n2_id, n1_id);
        e_b.kind = EdgeKind::Flow;
        cyc_graph.add_edge(e_a);
        cyc_graph.add_edge(e_b);
        let cyc_codegen = generate_wgsl_with_diagnostics(&cyc_graph);
        assert!(
            cyc_codegen.has_cycle,
            "Flow cycle must report has_cycle == true"
        );
        assert!(cyc_codegen.source.contains("WARNING: cycle detected"));
    }

    #[test]
    fn pbr_preview_sphere_and_wgsl_reflect_live_graph_wiring() {
        let seed = build_initial_shader_graph();
        let sphere = evaluate_pbr_preview_sphere(seed.store.graph(), 16);
        assert_eq!(sphere.len(), 256);
        let lit_pixels = sphere.iter().filter(|p| p.is_some()).count();
        assert!(
            lit_pixels > 150,
            "sphere must cover circular center of swatch"
        );

        let wgsl = generate_wgsl(seed.store.graph());
        assert!(wgsl.contains("@fragment"));
        assert!(wgsl.contains("fbm("));
        assert!(wgsl.contains("pbr_brdf("));
        assert!(wgsl.contains("mix("));
    }
}
