use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use jellyflow::{
    CanvasPoint, EdgeFacts, EdgeId, Graph, GraphChange, GraphPolicy, GraphSource, GraphStore,
    NodeFacts, NodeId, Port, PortFacts, PortId,
};
use jellyflow_open_gpui::{
    CanvasDataSource, GraphCanvas, InputPreset, NodeCard, NodeContext, NodeDef, NodeRegistry,
};
use open_gpui::{
    AppContext, Context, IntoElement, Modifiers, MouseButton, ParentElement, Render, Styled,
    TestAppContext, Window, div, point, px, size,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct DemoData {
    label: String,
    value: f32,
}

struct DemoNode {
    ctx: NodeContext,
}

impl Render for DemoNode {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let data = self.ctx.data::<DemoData>(cx).unwrap_or(DemoData {
            label: "Node".into(),
            value: 0.0,
        });
        NodeCard::new(data.label)
            .width(200.0)
            .row(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(self.ctx.port("in", cx))
                    .child(self.ctx.port("out", cx)),
            )
            .build(&self.ctx, cx)
    }
}

fn demo_registry() -> NodeRegistry {
    let mut reg = NodeRegistry::new();
    reg.register(
        NodeDef::new(
            "demo.node",
            "Demo",
            DemoData {
                label: "Demo".into(),
                value: 1.0,
            },
            |ctx, _, cx| cx.new(|_| DemoNode { ctx }),
        )
        .input("in", "In")
        .output("out", "Out"),
    );
    reg
}

#[open_gpui::test]
fn canvas_mounts_measures_drags_and_connects_ports(cx: &mut TestAppContext) {
    let registry = demo_registry();
    let mut graph = Graph::new();
    let n1 = registry
        .spawn_into(&mut graph, "demo.node", CanvasPoint::new(40.0, 60.0))
        .unwrap();
    let n2 = registry
        .spawn_into(&mut graph, "demo.node", CanvasPoint::new(360.0, 60.0))
        .unwrap();
    let p1_out = graph.find_port(n1, "out").unwrap().id;
    let p2_in = graph.find_port(n2, "in").unwrap().id;

    let store = cx.new(|_| GraphStore::new(graph));
    let store_clone = store.clone();
    let reg_clone = registry.clone();

    let win = cx.open_window(size(px(1000.0), px(700.0)), move |_window, cx| {
        GraphCanvas::new(store_clone, reg_clone, cx).with_input_preset(InputPreset::Mouse)
    });
    let mut visual = open_gpui::VisualTestContext::from_window(win.into(), cx);
    visual.run_until_parked();
    let canvas_entity = win.entity(&visual).unwrap();

    // After first render + paint, both nodes are mounted and measured!
    let (mounted, p1_anchor, p2_anchor) = visual.update(|_, cx| {
        let canvas = canvas_entity.read(cx);
        let mounted = canvas.mounted_node_count();
        let store_ref = store.read(cx);
        let a1 = canvas.view().port_anchor(store_ref, p1_out);
        let a2 = canvas.view().port_anchor(store_ref, p2_in);
        (mounted, a1, a2)
    });
    assert_eq!(mounted, 2);
    let a1 = p1_anchor.expect("p1 measured");
    let a2 = p2_anchor.expect("p2 measured");

    // Drag wire from p1_out to p2_in -> creates a real edge!
    visual.simulate_mouse_down(
        point(px(a1.point.x), px(a1.point.y)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.simulate_mouse_move(
        point(px(a2.point.x), px(a2.point.y)),
        Some(MouseButton::Left),
        Modifiers::none(),
    );
    visual.simulate_mouse_up(
        point(px(a2.point.x), px(a2.point.y)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.run_until_parked();

    let edge_count = visual.update(|_, cx| store.read(cx).graph().edges.len());
    assert_eq!(edge_count, 1, "dragging wire between ports creates an edge");

    // Drag node 1 header by (+50, +30)
    visual.simulate_mouse_down(
        point(px(100.0), px(72.0)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.simulate_mouse_move(
        point(px(150.0), px(102.0)),
        Some(MouseButton::Left),
        Modifiers::none(),
    );
    visual.simulate_mouse_up(
        point(px(150.0), px(102.0)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.run_until_parked();

    let pos_after = visual.update(|_, cx| store.read(cx).graph().nodes[&n1].pos);
    assert!((pos_after.x - 90.0).abs() < 2.0, "got {pos_after:?}");
    assert!((pos_after.y - 90.0).abs() < 2.0, "got {pos_after:?}");
}

/// Minimal controlled external domain proving zero-ceremony external ownership.
struct ExternalDomain {
    inner: GraphStore,
    changes_received: Arc<AtomicUsize>,
}

impl GraphSource for ExternalDomain {
    fn revision(&self) -> u64 {
        self.inner.revision()
    }
    fn node(&self, id: NodeId) -> Option<NodeFacts<'_>> {
        self.inner.node(id)
    }
    fn for_each_node(&self, f: &mut dyn FnMut(NodeFacts<'_>)) {
        self.inner.for_each_node(f);
    }
    fn port(&self, id: PortId) -> Option<PortFacts<'_>> {
        self.inner.port(id)
    }
    fn for_each_node_port(&self, node: NodeId, f: &mut dyn FnMut(PortFacts<'_>)) {
        self.inner.for_each_node_port(node, f);
    }
    fn edge(&self, id: EdgeId) -> Option<EdgeFacts<'_>> {
        self.inner.edge(id)
    }
    fn for_each_edge(&self, f: &mut dyn FnMut(EdgeFacts<'_>)) {
        self.inner.for_each_edge(f);
    }
    fn for_each_port_edge(&self, port: PortId, f: &mut dyn FnMut(EdgeId)) {
        self.inner.for_each_port_edge(port, f);
    }
    fn for_each_node_edge(&self, node: NodeId, f: &mut dyn FnMut(EdgeId)) {
        self.inner.for_each_node_edge(node, f);
    }
}

impl CanvasDataSource for ExternalDomain {
    fn node_data(&self, id: NodeId) -> Option<&Value> {
        self.inner.node_data(id)
    }
    fn policy(&self) -> GraphPolicy {
        self.inner.policy()
    }
    fn validate_connection(&self, from: PortId, to: PortId) -> Result<(), String> {
        self.inner.validate_connection(from, to)
    }
    fn apply_changes(&mut self, changes: &[GraphChange]) {
        self.changes_received
            .fetch_add(changes.len(), Ordering::SeqCst);
        let _ = self.inner.apply_changes(changes);
    }
    fn update_node_data(
        &mut self,
        node: NodeId,
        coalesce_key: Option<&str>,
        f: &mut dyn FnMut(&mut Value),
    ) {
        CanvasDataSource::update_node_data(&mut self.inner, node, coalesce_key, f);
    }
    fn add_port(&mut self, port: Port) {
        CanvasDataSource::add_port(&mut self.inner, port);
    }
    fn remove_port(&mut self, port: PortId) {
        CanvasDataSource::remove_port(&mut self.inner, port);
    }
}

#[open_gpui::test]
fn controlled_external_domain_receives_changes_directly(cx: &mut TestAppContext) {
    let registry = demo_registry();
    let mut graph = Graph::new();
    let n1 = registry
        .spawn_into(&mut graph, "demo.node", CanvasPoint::new(50.0, 50.0))
        .unwrap();
    let counter = Arc::new(AtomicUsize::new(0));
    let domain = cx.new(|_| ExternalDomain {
        inner: GraphStore::new(graph),
        changes_received: Arc::clone(&counter),
    });

    let win = cx.open_window(size(px(800.0), px(600.0)), move |_window, cx| {
        GraphCanvas::new(domain, registry, cx)
    });
    let mut visual = open_gpui::VisualTestContext::from_window(win.into(), cx);
    visual.run_until_parked();
    let canvas_entity = win.entity(&visual).unwrap();

    visual.update(|_, cx| {
        canvas_entity.update(cx, |canvas, cx| {
            canvas.apply_changes(
                &[GraphChange::MoveNodes(vec![(
                    n1,
                    CanvasPoint::new(120.0, 140.0),
                )])],
                cx,
            );
        });
    });
    assert_eq!(counter.load(Ordering::SeqCst), 1);
    let _ = Rc::new(());
}
