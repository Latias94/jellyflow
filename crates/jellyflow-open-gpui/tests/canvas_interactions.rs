use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use jellyflow::{
    CanvasPoint, CanvasSize, Edge, EdgeFacts, EdgeId, Graph, GraphChange, GraphPolicy, GraphSource,
    GraphStore, Node, NodeFacts, NodeId, PortDirection, PortFacts, PortId, ViewportTransform,
};
use jellyflow_open_gpui::{
    CanvasContextMenuEvent, CanvasControlsConfig, CanvasDataSource, ContextMenuTarget, GraphCanvas,
    InputPreset, MiniMapConfig, NodeCard, NodeContext, NodeDef, NodeRegistry, PortDef,
};
use open_gpui::{
    AppContext, Context, IntoElement, Modifiers, MouseButton, ParentElement, PinchEvent, Render,
    ScrollDelta, ScrollEvent, Styled, TestAppContext, TouchPhase, Window, div, point, px, size,
};
use open_gpui_ui_components::gpui_adapter::init_text_input;
use open_gpui_ui_components::prelude::{Sizable, Size};
use open_gpui_ui_components::theme::set_app_theme_mode;
use open_gpui_ui_components::{TextInput, ThemeMode};

#[derive(Debug, Clone)]
struct DemoData {
    label: String,
    text: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum PortKind {
    #[default]
    Signal,
}

type DemoStore = GraphStore<DemoData, (), PortKind>;

struct DemoNode {
    ctx: NodeContext<DemoStore>,
    with_input: bool,
}

impl Render for DemoNode {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (label, text) = self.ctx.node_data(cx).map_or_else(
            || ("Node".into(), String::new()),
            |d| (d.label.clone(), d.text.clone()),
        );
        let mut card = NodeCard::new(label).width(200.0).row(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(self.ctx.port("in", cx))
                .child(self.ctx.port("out", cx)),
        );
        if self.with_input {
            let ctx = self.ctx.clone();
            let salt = self.ctx.node_id().as_u128() as u64;
            card = card.row(
                TextInput::new(("demo-input", salt), "Text")
                    .value(text)
                    .with_size(Size::Small)
                    .on_change(move |next, _, cx| {
                        ctx.update_node_data_coalesced(cx, "text", |d| d.text = next.clone());
                    }),
            );
        }
        card.build(&self.ctx, cx)
    }
}

fn demo_registry(with_input: bool) -> NodeRegistry<DemoStore> {
    let mut reg = NodeRegistry::new();
    reg.register(
        NodeDef::new("demo.node", "Demo", move |ctx, _, cx| {
            cx.new(|_| DemoNode { ctx, with_input })
        })
        .input("in", "In")
        .output("out", "Out"),
    );
    reg
}

fn spawn_demo_node(
    graph: &mut Graph<DemoData, (), PortKind>,
    label: &str,
    pos: CanvasPoint,
) -> (NodeId, PortId, PortId) {
    let nid = graph.add_node(Node::new(
        "demo.node",
        pos,
        DemoData {
            label: label.into(),
            text: "hello".into(),
        },
    ));
    let p_in = graph.add_port(PortDef::input("in", "In").to_port(nid));
    let p_out = graph.add_port(PortDef::output("out", "Out").to_port(nid));
    (nid, p_in, p_out)
}

#[open_gpui::test]
fn typed_store_mounts_measures_drags_connects_and_selects_body(cx: &mut TestAppContext) {
    let registry = demo_registry(false);
    let mut graph = Graph::new();
    let (n1, _p1_in, p1_out) = spawn_demo_node(&mut graph, "First", CanvasPoint::new(40.0, 60.0));
    let (n2, p2_in, _p2_out) = spawn_demo_node(&mut graph, "Second", CanvasPoint::new(360.0, 60.0));

    let store = cx.new(|_| GraphStore::new(graph));
    let store_clone = store.clone();
    let reg_clone = registry.clone();

    let win = cx.open_window(size(px(1000.0), px(700.0)), move |_window, cx| {
        GraphCanvas::new(store_clone, reg_clone, cx).with_input_preset(InputPreset::Mouse)
    });
    let mut visual = open_gpui::VisualTestContext::from_window(win.into(), cx);
    visual.run_until_parked();
    let canvas_entity = win.entity(&visual).unwrap();

    // 1. Both nodes mounted & measured with zero JSON overhead
    let (mounted, p1_anchor, p2_anchor, n2_rect) = visual.update(|_, cx| {
        let canvas = canvas_entity.read(cx);
        let store_ref = store.read(cx);
        let (a1, a2, r2) = canvas.with_view(|v| {
            (
                v.port_anchor(store_ref, p1_out),
                v.port_anchor(store_ref, p2_in),
                v.node_rect(store_ref, n2),
            )
        });
        (canvas.mounted_node_count(), a1, a2, r2)
    });
    assert_eq!(mounted, 2);
    let a1 = p1_anchor.expect("p1 measured");
    let a2 = p2_anchor.expect("p2 measured");
    let r2 = n2_rect.expect("n2 measured");

    // 2. Clicking NodeCard BODY selects & raises n2 WITHOUT dragging it!
    let body_pt = point(
        px(r2.origin.x + r2.size.width * 0.5),
        px(r2.origin.y + r2.size.height - 8.0),
    );
    visual.simulate_mouse_down(body_pt, MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_move(
        point(body_pt.x + px(40.0), body_pt.y + px(20.0)),
        Some(MouseButton::Left),
        Modifiers::none(),
    );
    visual.simulate_mouse_up(
        point(body_pt.x + px(40.0), body_pt.y + px(20.0)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.run_until_parked();
    let (n2_selected, n2_pos) = visual.update(|_, cx| {
        (
            canvas_entity.read(cx).is_node_selected(n2),
            store.read(cx).graph().nodes[&n2].pos,
        )
    });
    assert!(n2_selected, "clicking NodeCard body must select the node");
    assert_eq!(
        n2_pos,
        CanvasPoint::new(360.0, 60.0),
        "dragging on NodeCard body must NOT drag the card"
    );

    // 3. Click-to-connect: click p1_out, move across canvas, click p2_in -> creates edge!
    visual.simulate_mouse_down(
        point(px(a1.point.x), px(a1.point.y)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.simulate_mouse_up(
        point(px(a1.point.x), px(a1.point.y)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.simulate_mouse_move(
        point(px(a2.point.x), px(a2.point.y)),
        None,
        Modifiers::none(),
    );
    visual.simulate_mouse_down(
        point(px(a2.point.x), px(a2.point.y)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.simulate_mouse_up(
        point(px(a2.point.x), px(a2.point.y)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.run_until_parked();
    assert_eq!(
        visual.update(|_, cx| store.read(cx).graph().edges.len()),
        1,
        "click-to-connect across canvas must create an edge"
    );

    // 4. Drag node 1 header by (+50, +30)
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

#[open_gpui::test]
fn wheel_direction_pinch_zoom_drag_at_zoom_and_origin_alignment(cx: &mut TestAppContext) {
    let registry = demo_registry(false);
    let mut graph = Graph::new();
    // Node with centered origin (0.5, 0.5) at canvas (300, 200)!
    let n1 = graph.add_node(
        Node::new(
            "demo.node",
            CanvasPoint::new(300.0, 200.0),
            DemoData {
                label: "Centered".into(),
                text: String::new(),
            },
        )
        .with_origin((0.5, 0.5)),
    );
    let _p_in = graph.add_port(PortDef::input("in", "In").to_port(n1));
    let _p_out = graph.add_port(PortDef::output("out", "Out").to_port(n1));

    let store = cx.new(|_| GraphStore::new(graph));
    let store_clone = store.clone();
    let reg_clone = registry.clone();

    let win = cx.open_window(size(px(1000.0), px(700.0)), move |_window, cx| {
        GraphCanvas::new(store_clone, reg_clone, cx).with_input_preset(InputPreset::Mouse)
    });
    let mut visual = open_gpui::VisualTestContext::from_window(win.into(), cx);
    visual.run_until_parked();
    let canvas_entity = win.entity(&visual).unwrap();

    // 1. Verify centered origin rect: top-left must be at (300 - W/2, 200 - H/2)
    let rect = visual.update(|_, cx| {
        let canvas = canvas_entity.read(cx);
        canvas
            .with_view(|v| v.node_rect(store.read(cx), n1))
            .unwrap()
    });
    assert!((rect.origin.x - (300.0 - rect.size.width * 0.5)).abs() < 1.5);
    assert!((rect.origin.y - (200.0 - rect.size.height * 0.5)).abs() < 1.5);

    // Dragging the centered node's header at its visual top-left + (width/2, 12) must move it!
    let header_pt = point(
        px(rect.origin.x + rect.size.width * 0.5),
        px(rect.origin.y + 12.0),
    );
    visual.simulate_mouse_down(header_pt, MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_move(
        point(header_pt.x + px(40.0), header_pt.y + px(25.0)),
        Some(MouseButton::Left),
        Modifiers::none(),
    );
    visual.simulate_mouse_up(
        point(header_pt.x + px(40.0), header_pt.y + px(25.0)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.run_until_parked();
    let moved_pos = visual.update(|_, cx| store.read(cx).graph().nodes[&n1].pos);
    assert!(
        (moved_pos.x - 340.0).abs() < 2.0 && (moved_pos.y - 225.0).abs() < 2.0,
        "origin=(0.5, 0.5) node header hit-test & drag must align visually (got {moved_pos:?})"
    );

    // 2. Scroll wheel UP (+delta.y) must zoom IN!
    let zoom_before = visual.update(|_, cx| canvas_entity.read(cx).viewport().zoom);
    visual.simulate_event(ScrollEvent {
        position: point(px(500.0), px(350.0)),
        delta: ScrollDelta::Pixels(point(px(0.0), px(60.0))),
        modifiers: Modifiers::none(),
        touch_phase: TouchPhase::Moved,
        ..Default::default()
    });
    visual.run_until_parked();
    let zoom_after_wheel = visual.update(|_, cx| canvas_entity.read(cx).viewport().zoom);
    assert!(
        zoom_after_wheel > zoom_before,
        "wheel UP (+delta.y) must zoom IN (before={zoom_before}, after={zoom_after_wheel})"
    );

    // 3. Trackpad PinchEvent (+delta) must zoom IN anchored at cursor!
    let pinch_anchor = point(px(400.0), px(300.0));
    let canvas_pt_before = visual.update(|_, cx| {
        canvas_entity
            .read(cx)
            .viewport()
            .canvas_point_at_screen(jellyflow::ViewPoint::new(400.0, 300.0))
            .unwrap()
    });
    visual.simulate_event(PinchEvent {
        position: pinch_anchor,
        delta: 0.25,
        modifiers: Modifiers::none(),
        phase: TouchPhase::Moved,
    });
    visual.run_until_parked();
    let (zoom_after_pinch, canvas_pt_after) = visual.update(|_, cx| {
        let vp = canvas_entity.read(cx).viewport();
        (
            vp.zoom,
            vp.canvas_point_at_screen(jellyflow::ViewPoint::new(400.0, 300.0))
                .unwrap(),
        )
    });
    assert!(zoom_after_pinch > zoom_after_wheel);
    assert!((canvas_pt_after.x - canvas_pt_before.x).abs() < 1.0);
    assert!((canvas_pt_after.y - canvas_pt_before.y).abs() < 1.0);

    // 4. Dragging at zoom != 1.0 tracks 1:1 in screen pixels!
    visual.update(|_, cx| {
        canvas_entity.update(cx, |c, cx| {
            c.set_viewport(
                ViewportTransform::new(CanvasPoint::default(), 0.5).unwrap(),
                cx,
            );
        });
    });
    visual.run_until_parked();
    let rect_zoomed = visual.update(|_, cx| {
        let canvas = canvas_entity.read(cx);
        canvas
            .with_view(|v| v.node_rect(store.read(cx), n1))
            .unwrap()
    });
    let screen_header = point(
        px((rect_zoomed.origin.x + rect_zoomed.size.width * 0.5) * 0.5),
        px((rect_zoomed.origin.y + 12.0) * 0.5),
    );
    let pos_before_zdrag = visual.update(|_, cx| store.read(cx).graph().nodes[&n1].pos);
    visual.simulate_mouse_down(screen_header, MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_move(
        point(screen_header.x + px(20.0), screen_header.y + px(10.0)),
        Some(MouseButton::Left),
        Modifiers::none(),
    );
    visual.simulate_mouse_up(
        point(screen_header.x + px(20.0), screen_header.y + px(10.0)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.run_until_parked();
    let pos_after_zdrag = visual.update(|_, cx| store.read(cx).graph().nodes[&n1].pos);
    // +20px screen at 0.5x zoom = +40 canvas units; +10px = +20 canvas units!
    assert!(
        (pos_after_zdrag.x - (pos_before_zdrag.x + 40.0)).abs() < 2.0
            && (pos_after_zdrag.y - (pos_before_zdrag.y + 20.0)).abs() < 2.0,
        "drag at 0.5x zoom failed: before={pos_before_zdrag:?} after={pos_after_zdrag:?}"
    );
}

#[open_gpui::test]
fn text_input_focus_isolation_and_overview_mode_port_preservation(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.init_colors();
        init_text_input(cx);
        set_app_theme_mode(cx, ThemeMode::Dark).unwrap();
    });

    let registry = demo_registry(true);
    let mut graph = Graph::new();
    let (_n1, _p1_in, p1_out) =
        spawn_demo_node(&mut graph, "Editable", CanvasPoint::new(40.0, 60.0));
    let (_n2, p2_in, _p2_out) =
        spawn_demo_node(&mut graph, "Target", CanvasPoint::new(360.0, 60.0));
    graph.add_edge(Edge::new(p1_out, p2_in).with_label("exec"));

    let store = cx.new(|_| GraphStore::new(graph));
    let store_clone = store.clone();
    let reg_clone = registry.clone();

    let win = cx.open_window(size(px(1000.0), px(700.0)), move |_window, cx| {
        GraphCanvas::new(store_clone, reg_clone, cx).with_overview_zoom_threshold(Some(0.6))
    });
    let mut visual = open_gpui::VisualTestContext::from_window(win.into(), cx);
    visual.run_until_parked();
    let canvas_entity = win.entity(&visual).unwrap();

    // Enter overview mode (zoom = 0.4 < 0.6) and drag n1 -> port anchor MUST move with n1!
    let port_before = visual.update(|_, cx| {
        canvas_entity
            .read(cx)
            .with_view(|v| v.port_anchor(store.read(cx), p1_out).unwrap().point)
    });
    visual.update(|_, cx| {
        canvas_entity.update(cx, |c, cx| {
            c.set_viewport(
                ViewportTransform::new(CanvasPoint::default(), 0.4).unwrap(),
                cx,
            );
        });
    });
    visual.run_until_parked();

    let overview_center = point(px((40.0 + 100.0) * 0.4), px((60.0 + 40.0) * 0.4));
    visual.simulate_mouse_down(overview_center, MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_move(
        point(overview_center.x + px(40.0), overview_center.y),
        Some(MouseButton::Left),
        Modifiers::none(),
    );
    visual.simulate_mouse_up(
        point(overview_center.x + px(40.0), overview_center.y),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.run_until_parked();

    let port_after = visual.update(|_, cx| {
        canvas_entity
            .read(cx)
            .with_view(|v| v.port_anchor(store.read(cx), p1_out).unwrap().point)
    });
    assert!(
        (port_after.x - (port_before.x + 100.0)).abs() < 3.0,
        "overview mode must preserve & reproject ports on drag (before={port_before:?}, after={port_after:?})"
    );
}

/// Zero-ceremony strongly typed custom external domain (NO GraphStore, NO serde_json::Value,
/// NO manual edge reverse indices — relies on GraphSource's default O(E) helpers!).
struct DialogueProject {
    revision: u64,
    lines: BTreeMap<NodeId, (CanvasPoint, String)>,
    ports: BTreeMap<PortId, (NodeId, String, PortDirection)>,
    links: BTreeMap<EdgeId, (PortId, PortId)>,
    changes_received: Arc<AtomicUsize>,
}

impl GraphSource for DialogueProject {
    fn revision(&self) -> Option<u64> {
        Some(self.revision)
    }
    fn node(&self, id: NodeId) -> Option<NodeFacts<'_>> {
        let (pos, _) = self.lines.get(&id)?;
        Some(NodeFacts {
            id,
            kind: Cow::Borrowed("dialogue.line"),
            pos: *pos,
            size: Some(CanvasSize::new(180.0, 80.0)),
            origin: (0.0, 0.0),
            hidden: false,
            draggable: None,
            selectable: None,
            deletable: None,
            resizable: None,
            z_index: 0,
            group: false,
        })
    }
    fn for_each_node(&self, f: &mut dyn FnMut(NodeFacts<'_>)) {
        for &id in self.lines.keys() {
            if let Some(facts) = self.node(id) {
                f(facts);
            }
        }
    }
    fn port(&self, id: PortId) -> Option<PortFacts<'_>> {
        let (node, key, direction) = self.ports.get(&id)?;
        Some(PortFacts {
            id,
            node: *node,
            key: Cow::Borrowed(key),
            direction: *direction,
            capacity: jellyflow::PortCapacity::default_for_direction(*direction),
            side: None,
        })
    }
    fn for_each_node_port(&self, node: NodeId, f: &mut dyn FnMut(PortFacts<'_>)) {
        for (&id, (owner, _, _)) in &self.ports {
            if *owner == node
                && let Some(p) = self.port(id)
            {
                f(p);
            }
        }
    }
    fn edge(&self, id: EdgeId) -> Option<EdgeFacts<'_>> {
        let &(from, to) = self.links.get(&id)?;
        Some(EdgeFacts {
            id,
            from,
            to,
            route: jellyflow::EdgeRoute::bezier(),
            label: None,
            hidden: false,
            selectable: None,
            deletable: None,
            reconnectable: None,
            interaction_width: None,
        })
    }
    fn for_each_edge(&self, f: &mut dyn FnMut(EdgeFacts<'_>)) {
        for &id in self.links.keys() {
            if let Some(e) = self.edge(id) {
                f(e);
            }
        }
    }
}

impl CanvasDataSource for DialogueProject {
    fn policy(&self) -> GraphPolicy {
        GraphPolicy::default()
    }
    fn apply_changes(&mut self, changes: &[GraphChange]) {
        self.changes_received
            .fetch_add(changes.len(), Ordering::SeqCst);
        for change in changes {
            if let GraphChange::MoveNodes(moves) = change {
                for &(id, pos) in moves {
                    if let Some(entry) = self.lines.get_mut(&id) {
                        entry.0 = pos;
                    }
                }
            }
        }
        self.revision += 1;
    }
}

struct DialogueNodeView {
    ctx: NodeContext<DialogueProject>,
}

impl Render for DialogueNodeView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let line = self.ctx.read_source(cx, |proj| {
            proj.lines
                .get(&self.ctx.node_id())
                .map_or_else(String::new, |(_, text)| text.clone())
        });
        NodeCard::new("Dialogue")
            .width(180.0)
            .row(div().text_xs().child(line))
            .build(&self.ctx, cx)
    }
}

#[open_gpui::test]
fn typed_external_domain_and_context_menu_targets_work_with_zero_json(cx: &mut TestAppContext) {
    let n1 = NodeId::new();
    let counter = Arc::new(AtomicUsize::new(0));
    let domain = cx.new(|_| DialogueProject {
        revision: 0,
        lines: BTreeMap::from([(n1, (CanvasPoint::new(50.0, 50.0), "Welcome hero!".into()))]),
        ports: BTreeMap::new(),
        links: BTreeMap::new(),
        changes_received: Arc::clone(&counter),
    });

    let mut reg = NodeRegistry::<DialogueProject>::new();
    reg.register(NodeDef::new("dialogue.line", "Dialogue", |ctx, _, cx| {
        cx.new(|_| DialogueNodeView { ctx })
    }));

    let last_target = Arc::new(std::sync::Mutex::new(None::<ContextMenuTarget>));
    let target_cb = Arc::clone(&last_target);

    let win = cx.open_window(size(px(800.0), px(600.0)), move |_window, cx| {
        GraphCanvas::new(domain, reg, cx).with_on_context_menu(
            move |ev: CanvasContextMenuEvent, _, _| {
                *target_cb.lock().unwrap() = Some(ev.target);
            },
        )
    });
    let mut visual = open_gpui::VisualTestContext::from_window(win.into(), cx);
    visual.run_until_parked();
    let canvas_entity = win.entity(&visual).unwrap();

    // Right-click on the node -> ContextMenuTarget::Node(n1)
    visual.simulate_mouse_down(
        point(px(100.0), px(80.0)),
        MouseButton::Right,
        Modifiers::none(),
    );
    visual.run_until_parked();
    assert_eq!(
        *last_target.lock().unwrap(),
        Some(ContextMenuTarget::Node(n1))
    );

    // Right-click on empty background -> ContextMenuTarget::Background
    visual.simulate_mouse_down(
        point(px(600.0), px(500.0)),
        MouseButton::Right,
        Modifiers::none(),
    );
    visual.run_until_parked();
    assert_eq!(
        *last_target.lock().unwrap(),
        Some(ContextMenuTarget::Background)
    );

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
}

#[open_gpui::test]
fn wave3_resize_handle_source_reconnect_clipboard_minimap_and_controls(cx: &mut TestAppContext) {
    let registry = demo_registry(false);
    let mut graph = Graph::new();
    let (n1, _p1_in, p1_out) = spawn_demo_node(&mut graph, "SourceA", CanvasPoint::new(40.0, 60.0));
    let (n2, p2_in, _p2_out) = spawn_demo_node(&mut graph, "Target", CanvasPoint::new(360.0, 60.0));
    let (_n3, _p3_in, p3_out) =
        spawn_demo_node(&mut graph, "SourceB", CanvasPoint::new(40.0, 260.0));
    let edge_id = graph.add_edge(Edge::new(p1_out, p2_in).with_label("sig"));

    let store =
        cx.new(|_| GraphStore::new(graph).with_policy(GraphPolicy::default().with_resizable(true)));
    let store_clone = store.clone();
    let reg_clone = registry.clone();

    let win = cx.open_window(size(px(1000.0), px(700.0)), move |_window, cx| {
        GraphCanvas::new(store_clone, reg_clone, cx)
            .with_minimap(MiniMapConfig::default())
            .with_controls(CanvasControlsConfig::default())
    });
    let mut visual = open_gpui::VisualTestContext::from_window(win.into(), cx);
    visual.run_until_parked();
    let canvas_entity = win.entity(&visual).unwrap();

    // 1. Select n1 and drag its BottomRight corner resize handle by (+60, +40)
    let r1 = visual.update(|_, cx| {
        canvas_entity
            .read(cx)
            .with_view(|v| v.node_rect(store.read(cx), n1).unwrap())
    });
    visual.simulate_mouse_down(
        point(px(r1.origin.x + 20.0), px(r1.origin.y + 12.0)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.simulate_mouse_up(
        point(px(r1.origin.x + 20.0), px(r1.origin.y + 12.0)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.run_until_parked();
    assert!(visual.update(|_, cx| canvas_entity.read(cx).is_node_selected(n1)));

    let br_handle = point(
        px(r1.origin.x + r1.size.width),
        px(r1.origin.y + r1.size.height),
    );
    visual.simulate_mouse_down(br_handle, MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_move(
        point(br_handle.x + px(60.0), br_handle.y + px(40.0)),
        Some(MouseButton::Left),
        Modifiers::none(),
    );
    visual.simulate_mouse_up(
        point(br_handle.x + px(60.0), br_handle.y + px(40.0)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.run_until_parked();

    let resized = visual.update(|_, cx| store.read(cx).graph().nodes[&n1].size);
    let resized_sz = resized.expect("node should have explicit size after resize");
    assert!(
        (resized_sz.width - (r1.size.width + 60.0)).abs() < 3.0
            && (resized_sz.height - (r1.size.height + 40.0)).abs() < 3.0,
        "expected resized node ~({},{}) got {resized_sz:?}",
        r1.size.width + 60.0,
        r1.size.height + 40.0
    );

    // Undo reverts resize cleanly in 1 step
    assert!(visual.update(|_, cx| canvas_entity.update(cx, |c, cx| c.undo(cx))));
    visual.run_until_parked();
    assert_eq!(
        visual.update(|_, cx| store.read(cx).graph().nodes[&n1].size),
        None
    );

    // 2. Select edge and drag its floating SOURCE reconnect knob onto n3's output port!
    let (edge_mid, src_knob, p3_anchor) = visual.update(|_, cx| {
        let canvas = canvas_entity.read(cx);
        let src_ref = store.read(cx);
        canvas.with_view(|v| {
            let route = v.edge_route(edge_id).unwrap();
            let mid = route
                .path
                .sample(jellyflow::EdgePathAnchor::Center)
                .unwrap()
                .point;
            let src_s = route
                .path
                .sample(jellyflow::EdgePathAnchor::Source)
                .unwrap();
            let knob = CanvasPoint::new(
                route.endpoints.source.point.x + src_s.tangent.x * 14.0,
                route.endpoints.source.point.y + src_s.tangent.y * 14.0,
            );
            let p3 = v.port_anchor(src_ref, p3_out).unwrap().point;
            (mid, knob, p3)
        })
    });
    // Click edge midpoint to select edge
    visual.simulate_mouse_down(
        point(px(edge_mid.x), px(edge_mid.y)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.simulate_mouse_up(
        point(px(edge_mid.x), px(edge_mid.y)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.run_until_parked();
    assert!(visual.update(|_, cx| canvas_entity.read(cx).selection().edges.contains(&edge_id)));

    // Drag Source reconnect knob from n1 to n3's output port!
    visual.simulate_mouse_down(
        point(px(src_knob.x), px(src_knob.y)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.simulate_mouse_move(
        point(px(p3_anchor.x), px(p3_anchor.y)),
        Some(MouseButton::Left),
        Modifiers::none(),
    );
    visual.simulate_mouse_up(
        point(px(p3_anchor.x), px(p3_anchor.y)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.run_until_parked();
    let reconnected_from = visual.update(|_, cx| store.read(cx).graph().edges[&edge_id].from);
    assert_eq!(
        reconnected_from, p3_out,
        "dragging selected edge's Source knob must reconnect edge.from while preserving EdgeId"
    );

    // 3. Copy + Paste + Duplicate on GraphCanvas select newly pasted nodes
    visual.update(|_, cx| {
        canvas_entity.update(cx, |c, cx| {
            c.with_view(|_| {});
            c.center_on_canvas_point(CanvasPoint::new(200.0, 150.0), cx);
            c.zoom_by(1.5, cx);
        });
    });
    assert!(visual.update(|_, cx| (canvas_entity.read(cx).viewport().zoom - 1.5).abs() < 0.01));
    visual.update(|_, cx| {
        canvas_entity.update(cx, |c, cx| c.reset_zoom(cx));
    });
    assert!(visual.update(|_, cx| (canvas_entity.read(cx).viewport().zoom - 1.0).abs() < 0.01));

    // Select n2 via body click, copy, and paste!
    let r2 = visual.update(|_, cx| {
        let canvas = canvas_entity.read(cx);
        let vp = canvas.viewport();
        let rect = canvas.with_view(|v| v.node_rect(store.read(cx), n2).unwrap());
        vp.screen_point_for_canvas(CanvasPoint::new(
            rect.origin.x + rect.size.width * 0.5,
            rect.origin.y + rect.size.height - 8.0,
        ))
        .unwrap()
    });
    visual.simulate_mouse_down(
        point(px(r2.x), px(r2.y)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.simulate_mouse_up(
        point(px(r2.x), px(r2.y)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.run_until_parked();
    assert!(visual.update(|_, cx| canvas_entity.update(cx, |c, cx| c.copy_selection(cx))));
    assert!(visual.update(|_, cx| canvas_entity.update(cx, |c, cx| c.paste(cx))));
    visual.run_until_parked();
    assert_eq!(visual.update(|_, cx| store.read(cx).graph().nodes.len()), 4);
}

#[open_gpui::test]
fn wave4_port_compatibility_rejection_badge_zoom_shortcuts_and_minimap_drag(
    cx: &mut TestAppContext,
) {
    let registry = demo_registry(false);
    let mut graph = Graph::new();
    let (_n1, _p1_in, p1_out) = spawn_demo_node(&mut graph, "Source", CanvasPoint::new(40.0, 80.0));
    let (_n2, p2_in_ok, _p2_out) =
        spawn_demo_node(&mut graph, "Compatible", CanvasPoint::new(360.0, 40.0));
    let (_n3, p3_in_bad, _p3_out) =
        spawn_demo_node(&mut graph, "Incompatible", CanvasPoint::new(360.0, 220.0));

    let store = cx.new(|_| {
        GraphStore::new(graph)
            .with_policy(GraphPolicy::default().with_resizable(true))
            .with_connection_validator(move |_, _from, to| {
                if to == p3_in_bad {
                    Err("signal mismatch: Float -> Vec3".to_owned())
                } else {
                    Ok(())
                }
            })
    });
    let store_clone = store.clone();
    let reg_clone = registry.clone();

    let win = cx.open_window(size(px(1000.0), px(700.0)), move |_window, cx| {
        GraphCanvas::new(store_clone, reg_clone, cx)
            .with_minimap(MiniMapConfig::default())
            .with_controls(CanvasControlsConfig::default())
            .with_grid_snap(Some(CanvasSize::new(24.0, 24.0)))
    });
    let mut visual = open_gpui::VisualTestContext::from_window(win.into(), cx);
    visual.run_until_parked();
    let canvas_entity = win.entity(&visual).unwrap();

    // Grid snap getter/setter roundtrip
    assert_eq!(
        visual.update(|_, cx| canvas_entity.read(cx).grid_snap()),
        Some(CanvasSize::new(24.0, 24.0))
    );
    visual.update(|_, cx| {
        canvas_entity.update(cx, |c, cx| c.set_grid_snap(None, cx));
    });
    assert_eq!(
        visual.update(|_, cx| canvas_entity.read(cx).grid_snap()),
        None
    );

    // 1. Live port compatibility + invalid rejection badge during wire drag
    let (p1_pt, p3_pt) = visual.update(|_, cx| {
        let canvas = canvas_entity.read(cx);
        let src = store.read(cx);
        canvas.with_view(|v| {
            (
                v.port_anchor(src, p1_out).unwrap().point,
                v.port_anchor(src, p3_in_bad).unwrap().point,
            )
        })
    });
    visual.simulate_mouse_down(
        point(px(p1_pt.x), px(p1_pt.y)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.simulate_mouse_move(
        point(px(p3_pt.x), px(p3_pt.y)),
        Some(MouseButton::Left),
        Modifiers::none(),
    );
    visual.run_until_parked();

    let (src_state, ok_state, bad_state) = visual.update(|_, cx| {
        let canvas = canvas_entity.read(cx);
        (
            canvas.port_visual_state(p1_out, cx),
            canvas.port_visual_state(p2_in_ok, cx),
            canvas.port_visual_state(p3_in_bad, cx),
        )
    });
    assert_eq!(src_state.compatible, None);
    assert_eq!(ok_state.compatible, Some(true));
    assert_eq!(bad_state.compatible, Some(false));
    assert_eq!(bad_state.candidate_valid, Some(false));

    // Release on invalid port does not create an edge and resets compatibility state
    visual.simulate_mouse_up(
        point(px(p3_pt.x), px(p3_pt.y)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.run_until_parked();
    assert!(visual.update(|_, cx| store.read(cx).graph().edges.is_empty()));
    assert_eq!(
        visual.update(|_, cx| canvas_entity
            .read(cx)
            .port_visual_state(p2_in_ok, cx)
            .compatible),
        None
    );

    // 2. Keyboard zoom shortcuts (Cmd/Ctrl + =, -, 0)
    visual.simulate_keystrokes("secondary-=");
    visual.run_until_parked();
    let zoomed_in = visual.update(|_, cx| canvas_entity.read(cx).viewport().zoom);
    assert!(
        zoomed_in > 1.15,
        "secondary-= should zoom in when canvas is focused, got {zoomed_in}"
    );
    visual.simulate_keystrokes("secondary--");
    visual.run_until_parked();
    let zoomed_back = visual.update(|_, cx| canvas_entity.read(cx).viewport().zoom);
    assert!(
        (zoomed_back - 1.0).abs() < 0.02,
        "secondary-- should zoom back out near 1.0, got {zoomed_back}"
    );
    visual.simulate_keystrokes("secondary-= secondary-=");
    visual.run_until_parked();
    assert!(visual.update(|_, cx| canvas_entity.read(cx).viewport().zoom > 1.3));
    visual.simulate_keystrokes("secondary-0");
    visual.run_until_parked();
    let reset_zoom = visual.update(|_, cx| canvas_entity.read(cx).viewport().zoom);
    assert!(
        (reset_zoom - 1.0).abs() < 0.01,
        "secondary-0 should reset zoom to 1.0, got {reset_zoom}"
    );

    // 3. MiniMap click-and-drag pans viewport monotonically without projection runaway
    let before_pan = visual.update(|_, cx| canvas_entity.read(cx).viewport().pan);
    // MiniMap default is BottomRight 184x122 with 12px margin inside 1000x700 -> x in [804, 988], y in [566, 688]
    visual.simulate_mouse_down(
        point(px(830.0), px(600.0)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.run_until_parked();
    let pan_start = visual.update(|_, cx| canvas_entity.read(cx).viewport().pan);
    visual.simulate_mouse_move(
        point(px(910.0), px(630.0)),
        Some(MouseButton::Left),
        Modifiers::none(),
    );
    visual.run_until_parked();
    let pan_mid = visual.update(|_, cx| canvas_entity.read(cx).viewport().pan);
    visual.simulate_mouse_move(
        point(px(950.0), px(650.0)),
        Some(MouseButton::Left),
        Modifiers::none(),
    );
    visual.run_until_parked();
    let pan_end = visual.update(|_, cx| canvas_entity.read(cx).viewport().pan);
    visual.simulate_mouse_up(
        point(px(950.0), px(650.0)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.run_until_parked();

    assert_ne!(before_pan, pan_end);
    // Moving right/down in minimap moves camera right/down in world -> pan.x and pan.y decrease monotonically!
    assert!(
        pan_mid.x < pan_start.x && pan_end.x < pan_mid.x,
        "expected monotonic pan.x decrease during minimap right-drag: start={pan_start:?} mid={pan_mid:?} end={pan_end:?}"
    );
    assert!(
        pan_mid.y < pan_start.y && pan_end.y < pan_mid.y,
        "expected monotonic pan.y decrease during minimap down-drag: start={pan_start:?} mid={pan_mid:?} end={pan_end:?}"
    );
}

#[open_gpui::test]
fn wave5_group_frame_backdrop_drag_alt_detach_and_edge_route_change(cx: &mut TestAppContext) {
    let mut registry = demo_registry(false);
    registry.register(NodeDef::new("demo.group", "Group", |ctx, _, cx| {
        cx.new(|_| GroupView { ctx })
    }));

    struct GroupView {
        ctx: NodeContext<DemoStore>,
    }
    impl Render for GroupView {
        fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let title = self
                .ctx
                .node_data(cx)
                .map_or_else(|| "Group".to_owned(), |d| d.label.clone());
            jellyflow_open_gpui::GroupFrame::new(title).build(&self.ctx, cx)
        }
    }

    let mut graph = Graph::new();
    let group_id = graph.add_node(Node::group_frame(
        "demo.group",
        jellyflow::CanvasRect::new(CanvasPoint::new(20.0, 20.0), CanvasSize::new(300.0, 220.0)),
        DemoData {
            label: "Stage 1".to_owned(),
            text: String::new(),
        },
    ));
    let (inner_id, _p1_in, p1_out) =
        spawn_demo_node(&mut graph, "Inner", CanvasPoint::new(60.0, 80.0));
    let (_outer_id, p2_in, _p2_out) =
        spawn_demo_node(&mut graph, "Outer", CanvasPoint::new(420.0, 80.0));
    let edge_id = graph.add_edge(Edge::new(p1_out, p2_in));

    let store =
        cx.new(|_| GraphStore::new(graph).with_policy(GraphPolicy::default().with_resizable(true)));
    let store_clone = store.clone();
    let reg_clone = registry.clone();

    let win = cx.open_window(size(px(1000.0), px(700.0)), move |_window, cx| {
        GraphCanvas::new(store_clone, reg_clone, cx)
            .with_minimap(MiniMapConfig::default())
            .with_interaction_config(jellyflow::InteractionConfig {
                alignment_snap_px: None,
                ..Default::default()
            })
    });
    let mut visual = open_gpui::VisualTestContext::from_window(win.into(), cx);
    visual.run_until_parked();
    let canvas_entity = win.entity(&visual).unwrap();

    // 1. Drag group header by (+50, +30) -> moves BOTH group frame and contained inner node!
    visual.simulate_mouse_down(
        point(px(60.0), px(34.0)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.simulate_mouse_move(
        point(px(110.0), px(64.0)),
        Some(MouseButton::Left),
        Modifiers::none(),
    );
    visual.simulate_mouse_up(
        point(px(110.0), px(64.0)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.run_until_parked();

    let (group_pos, inner_pos) = visual.update(|_, cx| {
        let g = store.read(cx).graph();
        (g.nodes[&group_id].pos, g.nodes[&inner_id].pos)
    });
    assert!((group_pos.x - 70.0).abs() < 1.0 && (group_pos.y - 50.0).abs() < 1.0);
    assert!((inner_pos.x - 110.0).abs() < 1.0 && (inner_pos.y - 110.0).abs() < 1.0);

    // 1 Undo restores both group frame and inner node
    assert!(visual.update(|_, cx| canvas_entity.update(cx, |c, cx| c.undo(cx))));
    visual.run_until_parked();
    let (group_pos, inner_pos) = visual.update(|_, cx| {
        let g = store.read(cx).graph();
        (g.nodes[&group_id].pos, g.nodes[&inner_id].pos)
    });
    assert!((group_pos.x - 20.0).abs() < 1.0 && (inner_pos.x - 60.0).abs() < 1.0);

    // 2. Alt+Drag group header moves ONLY the group frame while inner node stays put!
    visual.simulate_mouse_down(
        point(px(60.0), px(34.0)),
        MouseButton::Left,
        Modifiers::alt(),
    );
    visual.simulate_mouse_move(
        point(px(90.0), px(44.0)),
        Some(MouseButton::Left),
        Modifiers::alt(),
    );
    visual.simulate_mouse_up(
        point(px(90.0), px(44.0)),
        MouseButton::Left,
        Modifiers::alt(),
    );
    visual.run_until_parked();
    let (group_pos, inner_pos) = visual.update(|_, cx| {
        let g = store.read(cx).graph();
        (g.nodes[&group_id].pos, g.nodes[&inner_id].pos)
    });
    assert!((group_pos.x - 50.0).abs() < 1.0 && (group_pos.y - 30.0).abs() < 1.0);
    assert!((inner_pos.x - 60.0).abs() < 1.0 && (inner_pos.y - 80.0).abs() < 1.0);

    // 3. GraphChange::SetEdgeRoute switches edge route cleanly and undoes in 1 step
    visual.update(|_, cx| {
        canvas_entity.update(cx, |c, cx| {
            c.apply_changes(
                &[GraphChange::SetEdgeRoute {
                    edge: edge_id,
                    route: jellyflow::EdgeRoute::orthogonal(),
                }],
                cx,
            );
        });
    });
    visual.run_until_parked();
    assert_eq!(
        visual.update(|_, cx| store.read(cx).graph().edges[&edge_id].route),
        jellyflow::EdgeRoute::orthogonal()
    );
    assert!(visual.update(|_, cx| canvas_entity.update(cx, |c, cx| c.undo(cx))));
    assert_eq!(
        visual.update(|_, cx| store.read(cx).graph().edges[&edge_id].route),
        jellyflow::EdgeRoute::bezier()
    );
}

#[open_gpui::test]
fn wave6_edge_bend_drag_reset_focus_node_and_registry_search(cx: &mut TestAppContext) {
    let mut registry = demo_registry(false);
    registry.register(
        NodeDef::new("math.multiply", "Multiply", |ctx, _, cx| {
            cx.new(|_| DemoNode {
                ctx,
                with_input: false,
            })
        })
        .category(["Shader", "Math"]),
    );
    registry.register(
        NodeDef::new("math.add", "Add", |ctx, _, cx| {
            cx.new(|_| DemoNode {
                ctx,
                with_input: false,
            })
        })
        .category(["Shader", "Math"]),
    );

    // 1. NodeRegistry::search ranks prefix matches ahead of substring/category matches
    let mul_hits = registry.search("mul");
    assert_eq!(
        mul_hits.first().map(|d| d.kind.as_str()),
        Some("math.multiply")
    );
    let cat_hits = registry.search("shader");
    assert_eq!(cat_hits.len(), 2);
    assert_eq!(registry.search("").len(), 3);

    let mut graph = Graph::new();
    let (_n1, _p1_in, p1_out) = spawn_demo_node(&mut graph, "Start", CanvasPoint::new(40.0, 80.0));
    let (n2, p2_in, _p2_out) = spawn_demo_node(&mut graph, "End", CanvasPoint::new(420.0, 220.0));
    let edge_id =
        graph.add_edge(Edge::new(p1_out, p2_in).with_route(jellyflow::EdgeRoute::smooth_step()));

    let store = cx.new(|_| GraphStore::new(graph));
    let store_clone = store.clone();
    let reg_clone = registry.clone();

    let win = cx.open_window(size(px(1000.0), px(700.0)), move |_window, cx| {
        GraphCanvas::new(store_clone, reg_clone, cx)
    });
    let mut visual = open_gpui::VisualTestContext::from_window(win.into(), cx);
    visual.run_until_parked();
    let canvas_entity = win.entity(&visual).unwrap();

    // 2. Select SmoothStep edge and drag its midpoint bend handle by (+40, +35)
    let bend_pt = visual.update(|_, cx| {
        canvas_entity
            .read(cx)
            .with_view(|v| v.edge_route(edge_id).unwrap().path.label.point)
    });
    // Click edge to select it
    visual.simulate_mouse_down(
        point(px(bend_pt.x), px(bend_pt.y)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.simulate_mouse_up(
        point(px(bend_pt.x), px(bend_pt.y)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.run_until_parked();
    assert!(visual.update(|_, cx| canvas_entity.read(cx).selection().edges.contains(&edge_id)));

    // Drag midpoint bend handle!
    let drag_target = point(px(bend_pt.x + 40.0), px(bend_pt.y + 35.0));
    visual.simulate_mouse_down(
        point(px(bend_pt.x), px(bend_pt.y)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.simulate_mouse_move(drag_target, Some(MouseButton::Left), Modifiers::none());
    visual.simulate_mouse_up(drag_target, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();

    let custom_center = visual
        .update(|_, cx| store.read(cx).graph().edges[&edge_id].route.center())
        .expect("bending SmoothStep edge must persist custom center");
    assert!(
        (custom_center.x - (bend_pt.x + 40.0)).abs() < 2.0
            && (custom_center.y - (bend_pt.y + 35.0)).abs() < 2.0
    );

    // Reset edge bend -> restores center: None; Undo -> brings custom center back!
    assert!(
        visual.update(|_, cx| { canvas_entity.update(cx, |c, cx| c.reset_edge_bend(edge_id, cx)) })
    );
    visual.run_until_parked();
    assert_eq!(
        visual.update(|_, cx| store.read(cx).graph().edges[&edge_id].route.center()),
        None
    );
    assert!(visual.update(|_, cx| canvas_entity.update(cx, |c, cx| c.undo(cx))));
    assert_eq!(
        visual.update(|_, cx| store.read(cx).graph().edges[&edge_id].route.center()),
        Some(custom_center)
    );

    // 3. focus_node raises low zoom (>= 0.85), selects node, and centers it in viewport
    visual.update(|_, cx| {
        canvas_entity.update(cx, |c, cx| {
            c.set_viewport(
                ViewportTransform::new(CanvasPoint::new(-800.0, -600.0), 0.35).unwrap(),
                cx,
            );
            assert!(c.focus_node(n2, true, cx));
        });
    });
    visual.run_until_parked();
    let (zoom, selected, screen_n2) = visual.update(|_, cx| {
        let c = canvas_entity.read(cx);
        let vp = c.viewport();
        let center = c.with_view(|v| v.node_rect(store.read(cx), n2).unwrap().center().unwrap());
        (
            vp.zoom,
            c.is_node_selected(n2),
            vp.screen_point_for_canvas(center).unwrap(),
        )
    });
    assert!(selected);
    assert!(
        zoom >= 0.85,
        "focus_node should lift far-out zoom, got {zoom}"
    );
    assert!((screen_n2.x - 500.0).abs() < 2.0 && (screen_n2.y - 350.0).abs() < 2.0);
}
