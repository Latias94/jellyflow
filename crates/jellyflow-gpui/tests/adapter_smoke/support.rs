use gpui::{
    AnyWindowHandle, AppContext as _, Context, EmptyView, Entity, FocusHandle,
    InteractiveElement as _, IntoElement, Keystroke, Modifiers, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, TestAppContext, VisualTestContext, Window, div,
    px, size,
};
use jellyflow::{
    ApplyOutcome, CanvasPoint, ChangeBatch, CommitError, EdgeFacts, GraphCommandTarget,
    GraphRevisions, GraphSource, GraphStore, NodeFacts, NodeId, PortFacts, PortId,
};
use jellyflow_gpui::{ExternalDragPayload, FlowCanvas};
use std::cell::Cell;

pub(super) fn mount_canvas<S: GraphCommandTarget + 'static>(
    cx: &mut TestAppContext,
    canvas_builder: impl FnOnce(&mut gpui::Context<FlowCanvas<S>>) -> FlowCanvas<S> + 'static,
) -> (AnyWindowHandle, VisualTestContext, Entity<FlowCanvas<S>>) {
    let window = cx.open_window(size(px(900.0), px(640.0)), |_window, cx| canvas_builder(cx));
    let canvas = window.root(cx).expect("canvas created");
    let handle: AnyWindowHandle = window.into();
    let mut vcx = VisualTestContext::from_window(handle, cx);
    vcx.refresh().expect("refresh test window");
    (handle, vcx, canvas)
}

pub(super) struct CanvasWithSidePane {
    pub(super) canvas: Entity<FlowCanvas<GraphStore>>,
    pub(super) side_focus: FocusHandle,
}

impl Render for CanvasWithSidePane {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .child(
                div()
                    .id("drag-source")
                    .w(px(120.0))
                    .h_full()
                    .flex_shrink_0()
                    .track_focus(&self.side_focus)
                    .on_drag(
                        ExternalDragPayload::new("excerpt", "Title").with_body("Body"),
                        |_, _, _, cx| cx.new(|_| EmptyView),
                    ),
            )
            .child(div().flex_1().h_full().child(self.canvas.clone()))
    }
}

pub(super) fn mount_with_side_pane(
    cx: &mut TestAppContext,
    canvas: Entity<FlowCanvas<GraphStore>>,
) -> (AnyWindowHandle, VisualTestContext, FocusHandle) {
    let side_focus = cx.update(|cx| cx.focus_handle());
    let window = cx.open_window(size(px(900.0), px(640.0)), {
        let side_focus = side_focus.clone();
        move |_, _| CanvasWithSidePane { canvas, side_focus }
    });
    let handle = window.into();
    let mut vcx = VisualTestContext::from_window(handle, cx);
    vcx.refresh().unwrap();
    (handle, vcx, side_focus)
}

pub(super) fn secondary_keystroke(key: &str, shift: bool) -> Keystroke {
    Keystroke {
        modifiers: Modifiers {
            control: !cfg!(target_os = "macos"),
            platform: cfg!(target_os = "macos"),
            shift,
            ..Modifiers::default()
        },
        key: key.to_owned(),
        key_char: None,
    }
}

pub(super) struct RejectingStore {
    pub(super) port_scans: Cell<usize>,
    pub(super) inner: GraphStore<String, (), ()>,
}

impl GraphSource for RejectingStore {
    fn source_id(&self) -> jellyflow::GraphId {
        self.inner.source_id()
    }
    fn revisions(&self) -> Option<GraphRevisions> {
        Some(self.inner.revisions())
    }
    fn node(&self, id: NodeId) -> Option<NodeFacts<'_>> {
        self.inner.node(id)
    }
    fn for_each_node(&self, f: &mut dyn FnMut(NodeFacts<'_>)) {
        self.inner.for_each_node(f);
    }
    fn edge(&self, id: jellyflow::EdgeId) -> Option<EdgeFacts<'_>> {
        self.inner.edge(id)
    }
    fn for_each_edge(&self, f: &mut dyn FnMut(EdgeFacts<'_>)) {
        self.inner.for_each_edge(f);
    }
    fn port(&self, id: PortId) -> Option<PortFacts<'_>> {
        self.inner.port(id)
    }
    fn for_each_port(&self, f: &mut dyn FnMut(PortFacts<'_>)) {
        self.inner.for_each_port(f);
    }
    fn for_each_node_port(&self, node: NodeId, f: &mut dyn FnMut(PortFacts<'_>)) {
        self.port_scans.set(self.port_scans.get() + 1);
        self.inner.for_each_node_port(node, f);
    }
    fn for_each_node_edge(&self, node: NodeId, f: &mut dyn FnMut(jellyflow::EdgeId)) {
        self.inner.for_each_node_edge(node, f);
    }
    fn for_each_port_edge(&self, port: PortId, f: &mut dyn FnMut(jellyflow::EdgeId)) {
        self.inner.for_each_port_edge(port, f);
    }
}

impl GraphCommandTarget for RejectingStore {
    // A legacy custom target may support clipboard commands without an availability hint.
    fn copy_selection(&mut self, nodes: &[NodeId]) -> bool {
        self.inner.copy_to_clipboard(nodes.iter().copied())
    }

    fn paste_clipboard(&mut self, step: CanvasPoint) -> jellyflow::PasteOutcome {
        self.inner.paste_from_clipboard(step)
    }

    fn apply_change_batch(&mut self, _batch: &ChangeBatch) -> ApplyOutcome {
        ApplyOutcome::Rejected(CommitError::Store("read-only document".into()))
    }
}
