//! Interactive PBR Shader Graph Studio workspace over `FlowCanvas` + `gpui-kit`.

use crate::model::{
    NodeTemplate, ShaderStore, evaluate_pbr_preview_sphere, generate_wgsl_with_diagnostics,
};
use crate::nodes::AnimateFlowCell;
use editing::RenameExit;
use gpui_kit::base::input::InputState;
use gpui_kit::{Context, Entity, FocusHandle, Focusable as _, Hsla, Window};
use jellyflow::{
    CanvasEvent, CanvasPoint, ContextMenuRequest, DocumentStamp, DropIntent, EdgeId, EditReconcile,
    EditSession, NodeId, ViewPoint,
};
use jellyflow_gpui_kit::{FlowCanvas, FlowCanvasEvent};
use jellyflow_layout::{GroupPadding, LayoutScratch};
use quick_add::QuickAddMenu;
use wires::WireStylePreset;

mod commands;
mod editing;
mod inspector;
#[cfg(test)]
mod interaction_tests;
mod layout;
mod quick_add;
mod render;
mod setup;
#[cfg(test)]
mod tests;
mod toolbar;
mod wires;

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
    initial_preview: Option<NodeId>,
    rename: Option<EditSession<String>>,
    layout_scratch: LayoutScratch,
    initial_document: DocumentStamp,
    initial_history_epoch: u64,
    last_param_step: Option<std::time::Instant>,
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
    synced: DocumentStamp,
    cached_sphere: Vec<Option<Hsla>>,
    cached_wgsl: String,
    cached_has_cycle: bool,
    spawn_counter: usize,
}

impl ShaderGraphWorkspace {
    fn can_settle_initial_state(&self, store: &ShaderStore) -> bool {
        self.initial_document == DocumentStamp::of(store)
            && self.initial_history_epoch == store.history_epoch()
    }

    fn inspector_node(&self, cx: &Context<Self>) -> Option<NodeId> {
        self.canvas
            .read(cx)
            .selection()
            .nodes
            .into_iter()
            .next()
            .or(self.initial_preview)
            .filter(|node| self.store.read(cx).graph().nodes.contains_key(node))
    }

    fn reconcile_document(&mut self, cx: &mut Context<Self>) {
        let version = DocumentStamp::of(self.store.read(cx));
        let delta = version.changed_since(&self.synced);
        if delta.is_empty() {
            return;
        }
        let replaced = self.synced.key != version.key;
        self.synced = version;
        if delta.topology {
            let graph = self.store.read(cx).graph();
            if replaced
                || self
                    .initial_preview
                    .is_some_and(|id| !graph.nodes.contains_key(&id))
                || !self.canvas.read(cx).selection().nodes.is_empty()
            {
                self.initial_preview = None;
            }
            if let Some(session) = &mut self.rename {
                let live = graph
                    .nodes
                    .get(&session.target())
                    .map(|node| &node.data.title);
                if matches!(
                    session.reconcile(version.key, live),
                    EditReconcile::Missing | EditReconcile::WrongDocument
                ) {
                    self.rename = None;
                }
            }
            self.canvas.update(cx, |canvas, cx| canvas.sync_now(cx));
        }
        if delta.topology_or_geometry_changed() {
            self.sync_wire_style(cx);
        }
        if delta.topology || delta.content {
            let graph = self.store.read(cx).graph();
            self.cached_sphere = evaluate_pbr_preview_sphere(graph, SPHERE_GRID_SIZE);
            let codegen = generate_wgsl_with_diagnostics(graph);
            self.cached_wgsl = codegen.source;
            self.cached_has_cycle = codegen.has_cycle;
            self.refresh_search(cx);
        }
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
                    if !self.can_settle_initial_state(self.store.read(cx)) {
                        self.initial_settle_pass = 2;
                        return;
                    }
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
                self.last_param_step = None;
                self.dismiss_quick_add(window, cx);
                self.context_menu = None;
                self.reconcile_document(cx);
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
                self.finish_rename(RenameExit::Suspend, window, cx);
                self.dismiss_quick_add(window, cx);
                self.context_menu = Some(*request);
                window.focus(&self.context_menu_focus, cx);
                cx.notify();
            }
            FlowCanvasEvent::Engine(ev) => match ev {
                CanvasEvent::SelectionChanged { selection, .. } => {
                    self.dismiss_quick_add(window, cx);
                    if self
                        .active_rename_target()
                        .is_some_and(|id| !selection.nodes.contains(&id))
                    {
                        self.finish_rename(RenameExit::Suspend, window, cx);
                    }
                    self.initial_preview = None;
                    self.last_param_step = None;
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
                    self.reconcile_document(cx);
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
                        self.reconcile_document(cx);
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
}
