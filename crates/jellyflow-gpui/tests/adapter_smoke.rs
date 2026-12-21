mod recipes;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, Context, EmptyView, Entity, FocusHandle,
    Focusable as _, InteractiveElement as _, IntoElement, Keystroke, Modifiers, MouseButton,
    ParentElement as _, Point, Render, StatefulInteractiveElement as _, Styled as _,
    TestAppContext, VisualTestContext, Window, div, hsla, point, px, size,
};
use jellyflow::{
    ApplyOutcome, CanvasEvent, CanvasInput, CanvasPoint, ChangeBatch, CommitError, Edge,
    EdgeAnchor, EdgeFacts, ExternalDragInput, Graph, GraphChange, GraphCommandTarget,
    GraphRevisions, GraphSource, GraphStore, HandlePosition, InputPreset, Node, NodeFacts, NodeId,
    NodeSizing, Port, PortDirection, PortFacts, PortId, ToolMode, ViewportTransform,
    ViewportTransition,
};
use jellyflow_gpui::{
    CanvasAppearance, CanvasTheme, DropPreviewOverlay, EdgeStyle, ExternalDragPayload, FlowCanvas,
    FlowCanvasEvent, GridStyle, MiniMapPlacement, NodeViewCache, drop_preview_renderer,
    edge_hover_action_renderer, edge_style_resolver, node_hover_chrome_renderer, node_renderer,
    selection_overlay_renderer,
};
use rustc_hash::FxHashSet;

fn mount_canvas<S: GraphCommandTarget + 'static>(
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

struct CanvasWithSidePane {
    canvas: Entity<FlowCanvas<GraphStore>>,
    side_focus: FocusHandle,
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

fn mount_with_side_pane(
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

#[test]
fn appearance_and_external_payload_builders_are_ergonomic() {
    let mut appearance = CanvasAppearance::default();
    assert_eq!(appearance.grid, GridStyle::Dots);
    assert_eq!(appearance.minimap, MiniMapPlacement::BottomRight);

    appearance.theme = CanvasTheme::dark();
    assert!(appearance.theme.background.l < 0.25);

    let light = CanvasTheme::light();
    assert!(light.background.l > 0.9);

    let payload = ExternalDragPayload::new("p1", "Section 2.1")
        .with_body("Measured variable height")
        .with_source_ref("p. 4, para 2");
    assert_eq!(payload.id, "p1");
    assert_eq!(payload.source_ref.as_deref(), Some("p. 4, para 2"));
}

#[gpui::test]
fn node_view_cache_evicts_cold_entries_and_respects_pins_and_retain(cx: &mut TestAppContext) {
    let mut cache = NodeViewCache::<()>::new(16);
    let ids: Vec<NodeId> = (0..24).map(|_| NodeId::new()).collect();
    cx.update(|cx| {
        for &id in &ids {
            let _ = cache.get_or_insert_with(id, || cx.new(|_| ()));
        }
    });
    assert_eq!(cache.len(), 24);

    // Pin the oldest node and protect the second oldest; eviction must keep both while shrinking to 16.
    cache.pin(ids[0]);
    let mut protected = FxHashSet::default();
    protected.insert(ids[1]);
    cache.evict_unprotected(&protected);
    assert_eq!(cache.len(), 16);

    // Verify pinned & protected entries remained cached while ids[2] was evicted.
    let mut rebuilt = Vec::new();
    cx.update(|cx| {
        for &idx in &[0_usize, 1, 2] {
            let mut created = false;
            let _ = cache.get_or_insert_with(ids[idx], || {
                created = true;
                cx.new(|_| ())
            });
            if created {
                rebuilt.push(idx);
            }
        }
    });
    assert_eq!(rebuilt, vec![2]);

    // `retain_nodes` removes deleted nodes and clears their pins.
    cache.retain_nodes(|id| id == ids[0] || id == ids[1]);
    assert_eq!(cache.len(), 2);
}

#[gpui::test]
fn auto_width_card_canonical_size_is_invariant_under_viewport_pan(cx: &mut TestAppContext) {
    let mut graph = Graph::<String, (), ()>::new();
    let node_id = graph.add_node(
        Node::new(
            "card",
            CanvasPoint::new(120.0, 100.0),
            "Auto-width study card content".to_owned(),
        )
        .with_sizing(NodeSizing::auto()),
    );
    let store = cx.new(|_| GraphStore::new(graph));

    let renderer = node_renderer(|_src: &Entity<GraphStore<String, (), ()>>, _ctx, _, _| {
        div().w(px(220.0)).h(px(74.0))
    });
    let (_, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new("pan-invariance", store, renderer, cx)
    });

    let size_center = vcx
        .read(|cx| canvas.read(cx).engine().view().node_size(node_id))
        .expect("canonical size measured at center");
    assert!((size_center.width - 220.0).abs() < 1.5);
    assert!((size_center.height - 74.0).abs() < 1.5);

    // Pan card near the right edge of the 900px viewport (`x = 120 + 700 = 820px`).
    vcx.update(|window, cx| {
        canvas.update(cx, |c, cx| {
            c.engine_mut()
                .set_viewport(ViewportTransform::new(CanvasPoint::new(700.0, 0.0), 1.0).unwrap());
            let _ = window;
            cx.notify();
        });
    });
    vcx.refresh().expect("refresh after pan");

    let size_near_edge = vcx
        .read(|cx| canvas.read(cx).engine().view().node_size(node_id))
        .expect("canonical size preserved near right edge");
    assert!((size_near_edge.width - size_center.width).abs() < 0.5);
    assert!((size_near_edge.height - size_center.height).abs() < 0.5);
}

#[gpui::test]
fn non_zero_origin_card_aligns_with_measured_size_on_same_frame(cx: &mut TestAppContext) {
    let mut graph = Graph::<String, (), ()>::new();
    let mut node = Node::new(
        "card",
        CanvasPoint::new(300.0, 200.0),
        "centered".to_owned(),
    )
    .with_sizing(NodeSizing::fixed_width(180.0));
    node.origin = (0.5, 0.5);
    let node_id = graph.add_node(node);
    let store = cx.new(|_| GraphStore::new(graph));

    let renderer = node_renderer(|_src: &Entity<GraphStore<String, (), ()>>, _ctx, _, _| {
        div().w_full().h(px(120.0))
    });
    let (_, vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new("origin-align", store, renderer, cx)
    });

    // After the very first frame flush, canonical node rect must center around (300, 200) ->
    // origin = (210, 140) and size = (180, 120).
    let rect = vcx
        .read(|cx| {
            let c = canvas.read(cx);
            let src = c.source().read(cx);
            c.engine().view().node_rect(src, node_id)
        })
        .expect("node rect resolved");
    assert!((rect.size.width - 180.0).abs() < 1.0);
    assert!((rect.size.height - 120.0).abs() < 1.0);
    assert!((rect.origin.x - 210.0).abs() < 1.0);
    assert!((rect.origin.y - 140.0).abs() < 1.0);
}

#[gpui::test]
fn host_renderer_can_read_parent_canvas_without_reentrancy_panic(cx: &mut TestAppContext) {
    let mut graph = Graph::<String, (), ()>::new();
    graph.add_node(
        Node::new("card", CanvasPoint::new(100.0, 100.0), "note".to_owned())
            .with_sizing(NodeSizing::fixed(160.0, 80.0)),
    );
    let store = cx.new(|_| GraphStore::new(graph));
    let observed_zoom = Rc::new(Cell::new(0.0_f32));
    let observed_clone = observed_zoom.clone();

    let (_, vcx, _canvas) = mount_canvas(cx, move |cx| {
        let weak_canvas = cx.entity().downgrade();
        let renderer = node_renderer(
            move |_src: &Entity<GraphStore<String, (), ()>>, _ctx, _window, cx| {
                // Reading parent FlowCanvas inside NodeRenderer must NOT hit GPUI's
                // "entity already being updated" re-entrancy panic.
                if let Some(canvas_entity) = weak_canvas.upgrade() {
                    observed_clone.set(canvas_entity.read(cx).viewport().zoom);
                }
                div().size_full()
            },
        );
        FlowCanvas::new("reentrancy-safe", store, renderer, cx)
    });
    let _ = vcx;
    assert!((observed_zoom.get() - 1.0).abs() < 1e-3);
}

#[gpui::test]
fn tracked_ports_flush_distinct_vertical_anchors_before_phase_b(cx: &mut TestAppContext) {
    let mut graph = Graph::<String, (), ()>::new();
    let node_id = graph.add_node(
        Node::new("card", CanvasPoint::new(100.0, 100.0), "ports".to_owned())
            .with_sizing(NodeSizing::fixed(200.0, 120.0)),
    );
    let mut p_top = Port::new(node_id, "out_top", PortDirection::Out);
    p_top.side = Some(HandlePosition::Right);
    let top_id = graph.add_port(p_top);

    let mut p_bot = Port::new(node_id, "out_bot", PortDirection::Out);
    p_bot.side = Some(HandlePosition::Right);
    let bot_id = graph.add_port(p_bot);

    let store = cx.new(|_| GraphStore::new(graph));
    let show_ports = Rc::new(Cell::new(true));
    let render_ports = show_ports.clone();
    let renderer = node_renderer(
        move |_src: &Entity<GraphStore<String, (), ()>>, ctx, _window, _cx| {
            let body = div()
                .size_full()
                .flex()
                .flex_col()
                .justify_between()
                .items_end()
                .py(px(12.0));
            if render_ports.get() {
                body.child(ctx.track_port(top_id, HandlePosition::Right, div().size(px(10.0))))
                    .child(ctx.track_port(bot_id, HandlePosition::Right, div().size(px(10.0))))
            } else {
                body
            }
        },
    );
    let (_, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new("tracked-ports", store, renderer, cx).with_mindmap_preset()
    });

    let (top_geom, bot_geom) = vcx.read(|cx| {
        let eng = canvas.read(cx).engine();
        (
            eng.view().port_geometry(top_id),
            eng.view().port_geometry(bot_id),
        )
    });
    let top = top_geom.expect("top port measured");
    let bot = bot_geom.expect("bottom port measured");
    vcx.read(|cx| {
        for port in [top, bot] {
            let anchor = port.anchor.point;
            let pos = point(px(anchor.x), px(anchor.y));
            assert_eq!(
                canvas.read(cx).pick_detail(pos).unwrap().part,
                jellyflow::CanvasPart::Port {
                    node: node_id,
                    port: port.id
                }
            );
        }
    });
    assert!(
        bot.anchor.point.y - top.anchor.point.y > 50.0,
        "stacked right-side ports must have distinct vertical anchors: top={:?}, bot={:?}",
        top.anchor.point,
        bot.anchor.point
    );

    show_ports.set(false);
    vcx.update(|window, cx| canvas.update(cx, |c, cx| c.set_zoom(0.4, None, window, cx)));
    vcx.refresh().unwrap();
    assert_eq!(
        vcx.read(|cx| canvas.read(cx).engine().view().port_geometry(top_id)),
        Some(top)
    );

    vcx.update(|window, cx| canvas.update(cx, |c, cx| c.reset_zoom(None, window, cx)));
    vcx.refresh().unwrap();
    vcx.read(|cx| {
        let engine = canvas.read(cx).engine();
        assert!(engine.view().port_geometry(top_id).is_none());
        assert!(engine.view().port_geometry(bot_id).is_none());
    });
}

struct RejectingStore {
    port_scans: Cell<usize>,
    inner: GraphStore<String, (), ()>,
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

#[gpui::test]
fn controlled_source_rejection_emits_mutation_rejected_not_graph_mutated(cx: &mut TestAppContext) {
    let mut graph = Graph::<String, (), ()>::new();
    let id = graph.add_node(
        Node::new("card", CanvasPoint::new(10.0, 20.0), "locked".to_owned())
            .with_sizing(NodeSizing::fixed(160.0, 80.0)),
    );
    let store = cx.new(|_| RejectingStore {
        port_scans: Cell::new(0),
        inner: GraphStore::new(graph),
    });
    let renderer = node_renderer(|_src: &Entity<RejectingStore>, _ctx, _, _| div().size_full());
    let (_, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new("rejecting-canvas", store, renderer, cx)
    });

    let mutated = Rc::new(Cell::new(false));
    let rejected_msg = Rc::new(RefCell::new(None::<String>));
    let mutated_c = mutated.clone();
    let rejected_c = rejected_msg.clone();

    vcx.update(|_window, cx| {
        cx.subscribe(&canvas, move |_c, ev, _cx| match ev {
            FlowCanvasEvent::GraphMutated => mutated_c.set(true),
            FlowCanvasEvent::MutationRejected(error) => {
                *rejected_c.borrow_mut() = Some(error.to_string());
            }
            _ => {}
        })
        .detach();
    });

    let applied = vcx.update(|window, cx| {
        canvas.update(cx, |c, cx| {
            c.apply_layout_animated(window, cx, |_, _| {
                Ok::<_, ()>(vec![GraphChange::MoveNodes(vec![(
                    id,
                    CanvasPoint::new(400.0, 300.0),
                )])])
            })
            .unwrap()
        })
    });
    assert!(!applied, "rejected mutation must return Ok(false)");
    assert!(!mutated.get(), "GraphMutated must NOT fire on rejection");
    assert_eq!(rejected_msg.borrow().as_deref(), Some("read-only document"));
}

#[gpui::test]
fn inverted_zoom_bounds_do_not_panic_on_programmatic_zoom_by(cx: &mut TestAppContext) {
    let mut graph = Graph::<String, (), ()>::new();
    graph.add_node(
        Node::new("card", CanvasPoint::new(100.0, 100.0), "z".to_owned())
            .with_sizing(NodeSizing::fixed(140.0, 80.0)),
    );
    let store = cx.new(|_| GraphStore::new(graph));
    let renderer =
        node_renderer(|_src: &Entity<GraphStore<String, (), ()>>, _ctx, _, _| div().size_full());
    let (_, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new("zoom-bounds", store, renderer, cx)
    });

    vcx.update(|window, cx| {
        canvas.update(cx, |c, cx| {
            let mut profile = c.profile();
            profile.camera.zoom_range = jellyflow::ZoomRange::new(2.0, 0.5);
            c.set_profile(profile, cx);
            c.zoom_by(1.5, None, window, cx);
        });
    });
    let zoom = vcx.read(|cx| canvas.read(cx).viewport().zoom);
    assert!((0.5..=2.0).contains(&zoom));
}

#[gpui::test]
fn clicking_embedded_editor_yields_backspace_and_delete_to_the_editor(cx: &mut TestAppContext) {
    let mut graph = Graph::<String, (), ()>::new();
    let node_id = graph.add_node(
        Node::new(
            "card",
            CanvasPoint::new(100.0, 100.0),
            "editable".to_owned(),
        )
        .with_sizing(NodeSizing::fixed(200.0, 90.0)),
    );
    let store = cx.new(|_| GraphStore::new(graph));
    let child_focus = cx.update(|cx| cx.focus_handle());
    let child_focus_render = child_focus.clone();
    let editor_keys = Rc::new(RefCell::new(Vec::<String>::new()));
    let render_keys = editor_keys.clone();

    let renderer = node_renderer(
        move |_src: &Entity<GraphStore<String, (), ()>>, _ctx, _window, _cx| {
            let focus = child_focus_render.clone();
            let keys = render_keys.clone();
            div()
                .size_full()
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    window.focus(&focus, cx)
                })
                .child(
                    div()
                        .w(px(80.0))
                        .h(px(30.0))
                        .track_focus(&child_focus_render)
                        .on_key_down(move |event, _, _| {
                            keys.borrow_mut().push(event.keystroke.key.clone());
                        })
                        .child("editor"),
                )
        },
    );
    let (window, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new("embedded-editor", store.clone(), renderer, cx)
    });

    vcx.update(|window, cx| {
        canvas.update(cx, |c, cx| {
            assert!(c.select_node(Some(node_id), cx));
        });
        window.focus(&canvas.read(cx).focus_handle(cx), cx);
    });
    vcx.refresh().unwrap();

    // Click the editor's larger press region outside its native focus hitbox.
    let editor = point(px(190.0), px(150.0));
    vcx.simulate_mouse_down(editor, MouseButton::Left, Modifiers::default());
    vcx.update(|window, cx| {
        assert!(child_focus.is_focused(window));
        assert_eq!(canvas.read(cx).engine().captured_button(), None);
    });
    vcx.simulate_mouse_up(editor, MouseButton::Left, Modifiers::default());
    vcx.refresh().unwrap();
    for key in ["backspace", "delete"] {
        vcx.dispatch_keystroke(window, Keystroke::parse(key).unwrap());
    }
    assert_eq!(editor_keys.borrow().as_slice(), ["backspace", "delete"]);
    vcx.read(|cx| {
        let canvas = canvas.read(cx);
        assert!(canvas.selection().nodes.contains(&node_id));
        assert!(
            canvas
                .source()
                .read(cx)
                .graph()
                .nodes
                .contains_key(&node_id)
        );
        assert!(!canvas.source().read(cx).can_undo());
    });

    vcx.update(|window, cx| {
        window.focus(&canvas.read(cx).focus_handle(cx), cx);
        canvas.update(cx, |c, cx| c.set_tool_mode(ToolMode::Hand, cx));
    });
    vcx.refresh().unwrap();
    vcx.simulate_mouse_down(editor, MouseButton::Left, Modifiers::default());
    vcx.update(|window, cx| {
        let canvas = canvas.read(cx);
        assert!(canvas.focus_handle(cx).is_focused(window));
        assert_eq!(
            canvas.engine().captured_button(),
            Some(jellyflow::PointerButton::Left)
        );
    });
    vcx.simulate_mouse_up(editor, MouseButton::Left, Modifiers::default());
}

#[gpui::test]
fn first_middle_and_right_pan_capture_focus_from_the_side_pane(cx: &mut TestAppContext) {
    let store = cx.new(|_| GraphStore::new(Graph::new()));
    let renderer = node_renderer(|_: &Entity<GraphStore>, _, _, _| div().size_full());
    let canvas = cx.new(|cx| {
        FlowCanvas::new("pan-canvas", store, renderer, cx)
            .with_input_preset(InputPreset::Blueprint)
            .with_context_menu(true)
    });
    let (_, mut vcx, side_focus) = mount_with_side_pane(cx, canvas.clone());
    let start = point(px(400.0), px(300.0));
    let end = point(px(480.0), px(340.0));
    for button in [MouseButton::Middle, MouseButton::Right] {
        vcx.update(|window, cx| window.focus(&side_focus, cx));
        vcx.refresh().unwrap();
        let before = vcx.read(|cx| canvas.read(cx).viewport().pan);
        vcx.simulate_mouse_down(start, button, Modifiers::default());
        vcx.update(|window, cx| assert!(canvas.read(cx).focus_handle(cx).is_focused(window)));
        vcx.simulate_mouse_move(end, Some(button), Modifiers::default());
        vcx.simulate_mouse_up(end, button, Modifiers::default());
        vcx.read(|cx| {
            let canvas = canvas.read(cx);
            assert_eq!(
                canvas.viewport().pan,
                CanvasPoint::new(before.x + 80.0, before.y + 40.0)
            );
            assert_eq!(canvas.engine().captured_button(), None);
        });
    }
}

#[gpui::test]
fn source_policy_default_draggable_false_blocks_node_drag(cx: &mut TestAppContext) {
    let mut graph = Graph::<String, (), ()>::new();
    let node_id = graph.add_node(
        Node::new("card", CanvasPoint::new(100.0, 100.0), "locked".to_owned())
            .with_sizing(NodeSizing::fixed(160.0, 80.0)),
    );
    let mut policy = jellyflow::GraphPolicy::default();
    policy.default_draggable = false;
    let store = cx.new(|_| GraphStore::new(graph).with_policy(policy));
    let renderer =
        node_renderer(|_src: &Entity<GraphStore<String, (), ()>>, _ctx, _, _| div().size_full());
    let (_window, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        // Notice: NO `.with_policy(...)` override — FlowCanvas must honor `store.policy()`!
        FlowCanvas::new("policy-locked", store, renderer, cx)
    });

    vcx.simulate_mouse_down(
        gpui::point(px(160.0), px(140.0)),
        gpui::MouseButton::Left,
        gpui::Modifiers::default(),
    );
    vcx.simulate_mouse_move(
        gpui::point(px(320.0), px(260.0)),
        Some(gpui::MouseButton::Left),
        gpui::Modifiers::default(),
    );
    vcx.simulate_mouse_up(
        gpui::point(px(320.0), px(260.0)),
        gpui::MouseButton::Left,
        gpui::Modifiers::default(),
    );
    vcx.refresh().expect("refresh after drag attempt");

    let pos = vcx.read(|cx| canvas.read(cx).source().read(cx).graph().nodes[&node_id].pos);
    assert_eq!(
        pos,
        CanvasPoint::new(100.0, 100.0),
        "FlowCanvas must honor GraphStore::policy().default_draggable == false"
    );
}

#[gpui::test]
fn only_a_native_release_commits_a_captured_drag(cx: &mut TestAppContext) {
    let mut graph: Graph = Graph::new();
    let original = CanvasPoint::new(100.0, 100.0);
    let node =
        graph.add_node(Node::new("card", original, ()).with_sizing(NodeSizing::fixed(160.0, 80.0)));
    let store = cx.new(|_| GraphStore::new(graph));
    let renderer = node_renderer(|_: &Entity<GraphStore>, _, _, _| div().size_full());
    let (_, mut vcx, canvas) = mount_canvas(cx, {
        let store = store.clone();
        move |cx| FlowCanvas::new("captured-drag", store, renderer, cx).with_spatial_preset()
    });
    let start = gpui::point(px(150.0), px(135.0));
    let end = gpui::point(px(250.0), px(195.0));
    for release in ["no button", "focus lost", "mouse up"] {
        vcx.simulate_mouse_down(start, gpui::MouseButton::Left, Modifiers::default());
        vcx.simulate_mouse_move(end, Some(gpui::MouseButton::Left), Modifiers::default());
        vcx.read(|cx| {
            let canvas = canvas.read(cx);
            assert!(canvas.selection().nodes.contains(&node));
            assert_eq!(
                canvas.engine().captured_button(),
                Some(jellyflow::PointerButton::Left)
            );
            assert_eq!(store.read(cx).graph().nodes[&node].pos, original);
        });
        match release {
            "no button" => vcx.simulate_mouse_move(end, None, Modifiers::default()),
            "focus lost" => vcx.update(|window, cx| window.blur(cx)),
            _ => {}
        }
        vcx.simulate_mouse_up(end, gpui::MouseButton::Left, Modifiers::default());
        vcx.refresh().unwrap();
        vcx.read(|cx| {
            assert!(canvas.read(cx).engine().captured_button().is_none());
            let expected = if release == "mouse up" {
                CanvasPoint::new(200.0, 160.0)
            } else {
                original
            };
            assert_eq!(
                store.read(cx).graph().nodes[&node].pos,
                expected,
                "{release}"
            );
        });
    }
}

#[gpui::test]
fn hover_and_selection_chrome_clear_the_top_connect_hit_area(cx: &mut TestAppContext) {
    let mut graph: Graph = Graph::new();
    let node = graph.add_node(
        Node::new("card", CanvasPoint::new(200., 160.), ())
            .with_sizing(NodeSizing::fixed(160., 80.)),
    );
    let store = cx.new(|_| GraphStore::new(graph));
    let hover = hsla(0.6, 0.8, 0.45, 1.);
    let selection = hsla(0.4, 0.7, 0.35, 1.);
    let (_, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new(
            "top-connect",
            store,
            node_renderer(|_, _, _, _| div().size_full().bg(gpui::rgb(0x293653))),
            cx,
        )
        .with_spatial_preset()
        .with_node_hover_chrome_renderer(node_hover_chrome_renderer(move |_, _, _, _| {
            div().w(px(120.)).h(px(28.)).bg(hover)
        }))
        .with_selection_overlay_renderer(selection_overlay_renderer(move |_, _, _, _| {
            div().w(px(120.)).h(px(28.)).bg(selection)
        }))
    });
    let connection = vcx.read(|cx| canvas.read(cx).profile().connection);
    let hit = connection
        .node_connect_handle_hit_radius_px
        .max(connection.node_connect_handle_radius_px);
    let y = 160. - connection.node_connect_handle_offset_px.max(hit + 1.);
    for (color, gap) in [(hover, 4.), (selection, 8.)] {
        if color == selection {
            vcx.simulate_mouse_move(point(px(500.), px(300.)), None, Modifiers::default());
            vcx.update(|_, cx| canvas.update(cx, |c, cx| c.select_node(Some(node), cx)));
        } else {
            vcx.simulate_mouse_move(point(px(280.), px(200.)), None, Modifiers::default());
        }
        vcx.refresh().unwrap();
        vcx.update(|w, _| {
            let quads = w.painted_quads();
            let rect = quads
                .iter()
                .find(|q| q.background == gpui::solid_background(color))
                .expect("chrome painted")
                .bounds;
            let scale = w.scale_factor();
            assert!(rect.left().as_f32() < 280. * scale && rect.right().as_f32() > 280. * scale);
            assert!(rect.bottom().as_f32() <= (y - hit - gap) * scale + 0.01);
        });
    }
    vcx.simulate_mouse_down(
        point(px(280.), px(y)),
        MouseButton::Left,
        Modifiers::default(),
    );
    vcx.simulate_mouse_move(
        point(px(280.), px(60.)),
        Some(MouseButton::Left),
        Modifiers::default(),
    );
    assert!(vcx.read(|cx| {
        canvas
            .read(cx)
            .current_presentation(cx)
            .connection_preview
            .is_some()
    }));
}

#[gpui::test]
fn four_outside_handles_start_wires_from_their_own_sides(cx: &mut TestAppContext) {
    use jellyflow::{EmptyWireDropPolicy, NodeConnectAnchorMode, WireDrop};

    let mut graph: Graph = Graph::new();
    let node = graph.add_node(
        Node::new("card", CanvasPoint::new(200.0, 160.0), ())
            .with_sizing(NodeSizing::fixed(160.0, 80.0)),
    );
    let store = cx.new(|_| GraphStore::new(graph));
    let renderer = node_renderer(|_: &Entity<GraphStore>, _, _, _| div().size_full());
    let (_, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        let mut canvas = FlowCanvas::new("four-handles", store, renderer, cx).with_spatial_preset();
        let mut profile = canvas.profile();
        profile.connection.empty_wire_drop = EmptyWireDropPolicy::EmitWireDrop;
        profile.connection.node_connect_anchor_mode = NodeConnectAnchorMode::PinHandleSide;
        canvas = canvas.with_profile(profile);
        canvas.select_node(Some(node), cx);
        canvas
    });
    let wires = Rc::new(RefCell::new(Vec::<WireDrop>::new()));
    let offset = vcx.update(|_, cx| {
        cx.subscribe(&canvas, {
            let wires = wires.clone();
            move |_, event, _| {
                if let FlowCanvasEvent::WireDropped(wire) = event {
                    wires.borrow_mut().push(*wire);
                }
            }
        })
        .detach();
        let connection = canvas.read(cx).profile().connection;
        connection
            .node_connect_handle_offset_px
            .max(connection.node_connect_handle_hit_radius_px + 1.0)
    });
    let end = gpui::point(px(550.0), px(340.0));
    for (side, x, y) in [
        (HandlePosition::Top, 280.0, 160.0 - offset),
        (HandlePosition::Right, 360.0 + offset, 200.0),
        (HandlePosition::Bottom, 280.0, 240.0 + offset),
        (HandlePosition::Left, 200.0 - offset, 200.0),
    ] {
        let start = gpui::point(px(x), px(y));
        vcx.simulate_mouse_down(start, gpui::MouseButton::Left, Modifiers::default());
        vcx.simulate_mouse_move(end, Some(gpui::MouseButton::Left), Modifiers::default());
        vcx.simulate_mouse_up(end, gpui::MouseButton::Left, Modifiers::default());
        vcx.refresh().unwrap();
        let wire = wires
            .borrow_mut()
            .pop()
            .expect("outside handle must emit a wire drop");
        assert_eq!(wire.from.node, node);
        assert_eq!(wire.from.anchor, EdgeAnchor::side(side));
    }
}

#[gpui::test]
fn offscreen_canvas_can_return_to_its_content(cx: &mut TestAppContext) {
    let mut graph: Graph = Graph::new();
    graph.add_node(
        Node::new("card", CanvasPoint::new(1500.0, 1000.0), ())
            .with_sizing(NodeSizing::fixed(160.0, 80.0)),
    );
    let store = cx.new(|_| GraphStore::new(graph));
    let renderer = node_renderer(|_: &Entity<GraphStore>, _, _, _| div().size_full());
    let (_, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new("offscreen", store, renderer, cx).with_spatial_preset()
    });
    vcx.read(|cx| {
        assert!(!canvas.read(cx).has_visible_nodes());
        assert!(canvas.read(cx).is_content_offscreen());
    });
    vcx.update(|window, cx| {
        canvas.update(cx, |c, cx| assert!(c.back_to_content(None, window, cx)));
    });
    vcx.refresh().unwrap();
    vcx.read(|cx| {
        assert!(canvas.read(cx).has_visible_nodes());
        assert!(!canvas.read(cx).is_content_offscreen());
        assert_eq!(canvas.read(cx).visible_node_ids().len(), 1);
    });
}

#[gpui::test]
fn external_drag_cancel_clears_preview_and_stops_auto_pan_ticks(cx: &mut TestAppContext) {
    let mut graph = Graph::<String, (), ()>::new();
    graph.add_node(
        Node::new("card", CanvasPoint::new(200.0, 180.0), "target".to_owned())
            .with_sizing(NodeSizing::fixed(200.0, 90.0)),
    );
    let store = cx.new(|_| GraphStore::new(graph));
    let renderer =
        node_renderer(|_src: &Entity<GraphStore<String, (), ()>>, _ctx, _, _| div().size_full());
    let (_window, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new("ext-drag-cancel", store, renderer, cx)
    });

    // Simulate entering external drag near the left edge (auto-pan band), then canceling on leave.
    let (active_before, active_after, preview_after) = vcx.update(|_window, cx| {
        canvas.update(cx, |c, cx| {
            let vp = c.viewport_size();
            let source = c.source().clone();
            let mut engine = c.engine_mut();
            let sample = jellyflow::PointerSample::new(
                jellyflow::ViewPoint::new(8.0, 200.0),
                jellyflow::PointerButton::Left,
                jellyflow::ModifiersState::default(),
                vp,
                0.0,
                1,
            );
            source.update(cx, |source, _| {
                engine.dispatch(
                    source,
                    CanvasInput::ExternalDrag(ExternalDragInput::Enter {
                        payload_id: "p1".into(),
                        sample,
                    }),
                    Default::default(),
                );
                let before = engine.needs_tick();
                engine.dispatch(
                    source,
                    CanvasInput::ExternalDrag(ExternalDragInput::Cancel),
                    Default::default(),
                );
                (
                    before,
                    engine.needs_tick(),
                    engine.presentation(source).drop_preview,
                )
            })
        })
    });
    assert!(
        active_before,
        "near-edge external drag activates auto-pan tick"
    );
    assert!(
        !active_after,
        "external drag cancel must stop ticks immediately"
    );
    assert!(
        preview_after.is_none(),
        "external drag cancel must clear preview"
    );
}

fn begin_native_excerpt_drag(vcx: &mut VisualTestContext) {
    let start = point(px(30.0), px(100.0));
    vcx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
    vcx.simulate_mouse_move(
        point(px(70.0), px(100.0)),
        Some(MouseButton::Left),
        Modifiers::default(),
    );
    assert!(vcx.read(|cx| cx.has_active_drag()));
}

#[gpui::test]
fn native_external_drop_cannot_reenter_after_document_swap(cx: &mut TestAppContext) {
    let store = cx.new(|_| GraphStore::new(Graph::new()));
    let renderer = node_renderer(|_: &Entity<GraphStore>, _, _, _| div().size_full());
    let canvas = cx.new(|cx| FlowCanvas::new("native-drop", store.clone(), renderer, cx));
    let (window, mut vcx, side_focus) = mount_with_side_pane(cx, canvas.clone());
    let events = Rc::new(RefCell::new(Vec::new()));
    vcx.update(|_, cx| {
        let events = events.clone();
        let store = store.clone();
        cx.subscribe(&canvas, move |_, event, cx| {
            events.borrow_mut().push(event.clone());
            if let FlowCanvasEvent::ExternalDrop { canvas_pos, .. } = event {
                store.update(cx, |store, cx| {
                    store
                        .add_node(Node::new("dropped excerpt", *canvas_pos, ()))
                        .unwrap();
                    cx.notify();
                });
            }
        })
        .detach();
    });
    let position = point(px(500.0), px(300.0));
    let outside_canvas = point(px(70.0), px(300.0));
    let has_drop_preview = |cx: &gpui::App| {
        canvas
            .read(cx)
            .engine()
            .presentation(store.read(cx))
            .drop_preview
            .is_some()
    };
    for (reload, leave_before_swap, move_after_swap) in [
        (false, false, false),
        (false, false, true),
        (false, true, true),
        (true, false, false),
        (true, true, true),
    ] {
        vcx.refresh().unwrap();
        begin_native_excerpt_drag(&mut vcx);
        vcx.simulate_mouse_move(position, Some(MouseButton::Left), Modifiers::default());
        assert!(vcx.read(has_drop_preview));
        if leave_before_swap {
            vcx.simulate_mouse_move(
                outside_canvas,
                Some(MouseButton::Left),
                Modifiers::default(),
            );
            assert!(!vcx.read(has_drop_preview));
        }

        let mut document = Graph::new();
        document.add_node(
            Node::new("other document", CanvasPoint::new(100.0, 100.0), ())
                .with_sizing(NodeSizing::fixed(140.0, 90.0)),
        );
        if reload {
            document.id = vcx.read(|cx| store.read(cx).graph().id);
        }
        let expected = document.clone();
        vcx.update(|_, cx| {
            store.update(cx, |store, cx| {
                if reload {
                    store.reload_graph(document).unwrap();
                } else {
                    *store = GraphStore::new(document);
                }
                cx.notify();
            });
        });
        vcx.refresh().unwrap();
        assert!(!vcx.read(has_drop_preview));
        let revisions = vcx.read(|cx| store.read(cx).revisions());
        events.borrow_mut().clear();
        if move_after_swap {
            vcx.simulate_mouse_move(position, Some(MouseButton::Left), Modifiers::default());
            assert!(!vcx.read(has_drop_preview));
        }

        assert!(vcx.read(|cx| cx.has_active_drag()));
        vcx.simulate_mouse_up(position, MouseButton::Left, Modifiers::default());
        assert!(events.borrow().is_empty());
        vcx.read(|cx| {
            let store = store.read(cx);
            assert_eq!(store.graph(), &expected);
            assert_eq!(store.revisions(), revisions);
            assert!(!store.can_undo());
            assert!(!store.can_redo());
            assert!(!cx.has_active_drag());
        });
    }

    vcx.refresh().unwrap();
    begin_native_excerpt_drag(&mut vcx);
    vcx.simulate_mouse_move(position, Some(MouseButton::Left), Modifiers::default());
    assert!(vcx.read(has_drop_preview));
    vcx.simulate_mouse_move(
        outside_canvas,
        Some(MouseButton::Left),
        Modifiers::default(),
    );
    assert!(!vcx.read(has_drop_preview));
    vcx.simulate_mouse_move(position, Some(MouseButton::Left), Modifiers::default());
    assert!(vcx.read(has_drop_preview));
    vcx.update(|window, _| assert!(side_focus.is_focused(window)));
    events.borrow_mut().clear();
    vcx.dispatch_keystroke(window, Keystroke::parse("escape").unwrap());
    assert!(!vcx.read(has_drop_preview));
    vcx.simulate_mouse_up(position, MouseButton::Left, Modifiers::default());
    assert!(events.borrow().is_empty());

    // A new drag of the same excerpt can drop here even before a native Move enters the canvas.
    vcx.refresh().unwrap();
    begin_native_excerpt_drag(&mut vcx);
    assert!(!vcx.read(has_drop_preview));
    vcx.simulate_mouse_up(position, MouseButton::Left, Modifiers::default());
    assert_eq!(
        events
            .borrow()
            .iter()
            .filter(|event| matches!(event, FlowCanvasEvent::ExternalDrop { .. }))
            .count(),
        1,
    );
    assert!(vcx.read(|cx| store.read(cx).can_undo()));
    assert_eq!(vcx.read(|cx| store.read(cx).graph().nodes.len()), 2);
}

fn secondary_keystroke(key: &str, shift: bool) -> Keystroke {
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

#[gpui::test]
fn edge_style_resolver_supports_gradients_and_animated_flow_with_zero_idle_ticks(
    cx: &mut TestAppContext,
) {
    let mut graph = Graph::<String, (), ()>::new();
    let a = graph.add_node(
        Node::new("card", CanvasPoint::new(80.0, 180.0), "A".to_owned())
            .with_sizing(NodeSizing::fixed(140.0, 70.0)),
    );
    let b = graph.add_node(
        Node::new("card", CanvasPoint::new(400.0, 180.0), "B".to_owned())
            .with_sizing(NodeSizing::fixed(140.0, 70.0)),
    );
    let edge_id = graph.add_edge(Edge::between_nodes(a, b));
    let store = cx.new(|_| GraphStore::new(graph));

    let observed_edges = Rc::new(Cell::new(0_usize));
    let observed_clone = observed_edges.clone();
    let resolver = edge_style_resolver(
        move |_src: &Entity<GraphStore<String, (), ()>>, target, _cx| {
            if target.authored_edge() == Some(edge_id) {
                observed_clone.set(observed_clone.get() + 1);
            }
            EdgeStyle::default()
                .with_gradient(hsla(0.43, 0.72, 0.56, 1.0), hsla(0.72, 0.88, 0.72, 1.0))
                .with_width(2.5)
        },
    );
    let renderer =
        node_renderer(|_src: &Entity<GraphStore<String, (), ()>>, _ctx, _, _| div().size_full());
    let (_, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new("edge-style-canvas", store, renderer, cx).with_edge_style_resolver(resolver)
    });

    assert!(
        observed_edges.get() >= 1,
        "EdgeStyleResolver must be consulted during Phase B edge painting"
    );
    let session_idle = vcx.read(|cx| !canvas.read(cx).engine().needs_tick());
    assert!(
        session_idle,
        "static gradient edge must incur zero idle ticks"
    );

    // Switch to animated marching-dash gradient and ensure paint succeeds cleanly.
    let anim_calls = Rc::new(Cell::new(0_usize));
    let anim_calls_c = anim_calls.clone();
    vcx.update(|_window, cx| {
        canvas.update(cx, |c, cx| {
            c.set_edge_style_resolver(
                Some(edge_style_resolver(
                    move |_src: &Entity<GraphStore<String, (), ()>>, _target, _cx| {
                        anim_calls_c.set(anim_calls_c.get() + 1);
                        EdgeStyle::default()
                            .with_gradient(hsla(0.43, 0.72, 0.56, 1.0), hsla(0.72, 0.88, 0.72, 1.0))
                            .with_animated(true)
                            .with_speed(48.0)
                    },
                )),
                cx,
            );
        });
    });
    vcx.refresh().expect("refresh animated gradient edge");
    assert!(anim_calls.get() >= 1);

    // Clearing the resolver stops animated edge painting cleanly.
    vcx.update(|_window, cx| {
        canvas.update(cx, |c, cx| {
            c.set_edge_style_resolver(None, cx);
        });
    });
    vcx.refresh().expect("refresh after clearing resolver");
    let still_idle = vcx.read(|cx| !canvas.read(cx).engine().needs_tick());
    assert!(still_idle);
}

#[gpui::test]
fn port_compatibility_context_highlights_valid_and_dims_invalid_ports_during_connect(
    cx: &mut TestAppContext,
) {
    let mut graph = Graph::<String, (), &'static str>::new();
    let src_node = graph.add_node(
        Node::new("node", CanvasPoint::new(80.0, 140.0), "Source".to_owned())
            .with_sizing(NodeSizing::fixed(150.0, 80.0)),
    );
    let ok_node = graph.add_node(
        Node::new("node", CanvasPoint::new(360.0, 80.0), "FloatDst".to_owned())
            .with_sizing(NodeSizing::fixed(150.0, 80.0)),
    );
    let bad_node = graph.add_node(
        Node::new("node", CanvasPoint::new(360.0, 220.0), "TexDst".to_owned())
            .with_sizing(NodeSizing::fixed(150.0, 80.0)),
    );
    let mut p_out = Port::with_data(src_node, "out", PortDirection::Out, "float");
    p_out.side = Some(HandlePosition::Right);
    let out_port = graph.add_port(p_out);

    let mut p_ok = Port::with_data(ok_node, "in", PortDirection::In, "float");
    p_ok.side = Some(HandlePosition::Left);
    let ok_port = graph.add_port(p_ok);

    let mut p_bad = Port::with_data(bad_node, "tex", PortDirection::In, "tex2d");
    p_bad.side = Some(HandlePosition::Left);
    let bad_port = graph.add_port(p_bad);

    let store_val = GraphStore::new(graph).with_connection_validator(|g, from, to, _kind| {
        let (EdgeAnchor::Port(sp), EdgeAnchor::Port(tp)) = (from.anchor, to.anchor) else {
            return Ok(());
        };
        let s_ty = g.ports.get(&sp).map(|p| p.data);
        let t_ty = g.ports.get(&tp).map(|p| p.data);
        if s_ty == t_ty {
            Ok(())
        } else {
            Err("port type mismatch".into())
        }
    });
    let store = cx.new(|_| store_val);

    let seen_connecting = Rc::new(Cell::new(false));
    let seen_ok = Rc::new(Cell::new(None::<bool>));
    let seen_bad = Rc::new(Cell::new(None::<bool>));
    let sc = seen_connecting.clone();
    let sok = seen_ok.clone();
    let sbad = seen_bad.clone();

    let renderer = node_renderer(
        move |_src: &Entity<GraphStore<String, (), &'static str>>, ctx, _window, _cx| {
            sc.set(ctx.is_connecting());
            if ctx.id() == ok_node {
                sok.set(ctx.port_compatibility(ok_port));
            } else if ctx.id() == bad_node {
                sbad.set(ctx.port_compatibility(bad_port));
            }
            let body = div().size_full().flex().items_center().justify_end();
            if ctx.id() == src_node {
                body.child(ctx.track_port(out_port, HandlePosition::Right, div().size(px(10.0))))
            } else {
                body
            }
        },
    );

    let (_, mut vcx, _) = mount_canvas(cx, move |cx| {
        FlowCanvas::new("port-compat-canvas", store, renderer, cx).with_shader_graph_preset()
    });

    // At rest, no connection is active and compatibility queries return None.
    assert!(!seen_connecting.get());
    assert_eq!(seen_ok.get(), None);
    assert_eq!(seen_bad.get(), None);

    vcx.simulate_mouse_down(
        gpui::point(px(228.0), px(180.0)),
        gpui::MouseButton::Left,
        Modifiers::default(),
    );
    vcx.simulate_mouse_move(
        gpui::point(px(290.0), px(180.0)),
        Some(gpui::MouseButton::Left),
        Modifiers::default(),
    );
    vcx.refresh().expect("refresh during active wire drag");

    assert!(
        seen_connecting.get(),
        "is_connecting() must be true during wire drag"
    );
    assert_eq!(
        seen_ok.get(),
        Some(true),
        "compatible float input port must report Some(true)"
    );
    assert_eq!(
        seen_bad.get(),
        Some(false),
        "incompatible tex2d input port must report Some(false)"
    );
}

#[gpui::test]
fn knife_cut_tool_slices_edge_and_restores_on_secondary_z_undo(cx: &mut TestAppContext) {
    let mut graph = Graph::<String, (), ()>::new();
    let a = graph.add_node(
        Node::new("node", CanvasPoint::new(60.0, 200.0), "A".to_owned())
            .with_sizing(NodeSizing::fixed(140.0, 80.0)),
    );
    let b = graph.add_node(
        Node::new("node", CanvasPoint::new(420.0, 200.0), "B".to_owned())
            .with_sizing(NodeSizing::fixed(140.0, 80.0)),
    );
    let edge_id = graph.add_edge(Edge::between_nodes(a, b));
    let store = cx.new(|_| GraphStore::new(graph));
    let renderer =
        node_renderer(|_src: &Entity<GraphStore<String, (), ()>>, _ctx, _, _| div().size_full());

    let (window, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new("knife-cut-canvas", store, renderer, cx)
    });

    let cut_events = Rc::new(RefCell::new(Vec::<jellyflow::EdgeId>::new()));
    let cut_events_c = cut_events.clone();
    vcx.update(|_window, cx| {
        cx.subscribe(&canvas, move |_c, ev, _cx| {
            if let FlowCanvasEvent::Engine(CanvasEvent::EdgesCut { edges }) = ev {
                cut_events_c.borrow_mut().extend(edges.iter().copied());
            }
        })
        .detach();
        canvas.update(cx, |c, cx| {
            c.set_tool_mode(ToolMode::Cut, cx);
        });
    });
    vcx.refresh().expect("refresh in cut mode");

    // Drag knife vertically across the horizontal edge spanning x = 200..420, y = 240.
    vcx.simulate_mouse_down(
        gpui::point(px(310.0), px(140.0)),
        gpui::MouseButton::Left,
        Modifiers::default(),
    );
    vcx.simulate_mouse_move(
        gpui::point(px(310.0), px(340.0)),
        Some(gpui::MouseButton::Left),
        Modifiers::default(),
    );
    vcx.simulate_mouse_up(
        gpui::point(px(310.0), px(340.0)),
        gpui::MouseButton::Left,
        Modifiers::default(),
    );
    vcx.refresh().expect("refresh after knife cut");

    assert_eq!(*cut_events.borrow(), vec![edge_id]);
    assert!(
        vcx.read(|cx| canvas.read(cx).source().read(cx).graph().edges.is_empty()),
        "edge must be removed after knife cut"
    );

    // Undo via Cmd/Ctrl+Z restores the cut edge.
    vcx.dispatch_keystroke(window, secondary_keystroke("z", false));
    vcx.refresh().expect("refresh after undo");
    assert!(
        vcx.read(|cx| canvas
            .read(cx)
            .source()
            .read(cx)
            .graph()
            .edges
            .contains_key(&edge_id)),
        "Cmd/Ctrl+Z must restore the cut edge"
    );

    // Redo via Cmd/Ctrl+Shift+Z re-cuts the edge.
    vcx.dispatch_keystroke(window, secondary_keystroke("z", true));
    vcx.refresh().expect("refresh after redo");
    assert!(
        vcx.read(|cx| canvas.read(cx).source().read(cx).graph().edges.is_empty()),
        "Cmd/Ctrl+Shift+Z must re-apply the cut"
    );
}

#[gpui::test]
fn clipboard_copy_paste_and_duplicate_shortcuts_preserve_internal_edges(cx: &mut TestAppContext) {
    let mut graph = Graph::<String, (), ()>::new();
    let a = graph.add_node(
        Node::new("node", CanvasPoint::new(80.0, 120.0), "A".to_owned())
            .with_sizing(NodeSizing::fixed(140.0, 70.0)),
    );
    let b = graph.add_node(
        Node::new("node", CanvasPoint::new(320.0, 120.0), "B".to_owned())
            .with_sizing(NodeSizing::fixed(140.0, 70.0)),
    );
    graph.add_edge(Edge::between_nodes(a, b));
    let store = cx.new(|_| GraphStore::new(graph));
    let renderer =
        node_renderer(|_src: &Entity<GraphStore<String, (), ()>>, _ctx, _, _| div().size_full());

    let (window, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new("clipboard-canvas", store, renderer, cx)
    });

    let copies = Rc::new(Cell::new(0));
    let paste_counts = Rc::new(RefCell::new(Vec::new()));
    let selection_events = Rc::new(RefCell::new(Vec::new()));
    vcx.update(|window, cx| {
        let copies = copies.clone();
        let paste_counts = paste_counts.clone();
        let selection_events = selection_events.clone();
        cx.subscribe(&canvas, move |_, event, _| match event {
            FlowCanvasEvent::ClipboardCopied => copies.set(copies.get() + 1),
            FlowCanvasEvent::Engine(CanvasEvent::ClipboardPasted { nodes, edges }) => {
                paste_counts.borrow_mut().push((nodes.len(), edges.len()));
            }
            FlowCanvasEvent::Engine(CanvasEvent::SelectionChanged {
                selection,
                origin: jellyflow::ChangeOrigin::User,
            }) => selection_events.borrow_mut().push(selection.clone()),
            _ => {}
        })
        .detach();
        window.focus(&canvas.read(cx).focus_handle(cx), cx);
        canvas.update(cx, |c, cx| assert!(c.select_nodes([a, b], cx)));
    });
    vcx.refresh().expect("refresh with selection");

    // Copy and paste the selected nodes and their internal edge through canvas shortcuts.
    vcx.dispatch_keystroke(window, secondary_keystroke("c", false));
    assert_eq!(copies.get(), 1);
    vcx.dispatch_keystroke(window, secondary_keystroke("v", false));
    vcx.refresh().expect("refresh after paste");
    let selected_after_paste = vcx.read(|cx| canvas.read(cx).selection());
    let (nodes_after_paste, edges_after_paste) = vcx.read(|cx| {
        let g = canvas.read(cx).source().read(cx).graph();
        (g.nodes.len(), g.edges.len())
    });
    assert_eq!((nodes_after_paste, edges_after_paste), (4, 2));

    // Duplicate creates another 2 nodes + 1 internal edge.
    vcx.dispatch_keystroke(window, secondary_keystroke("d", false));
    vcx.refresh().expect("refresh after duplicate");
    let selected_after_duplicate = vcx.read(|cx| canvas.read(cx).selection());
    let (nodes_after_dup, edges_after_dup) = vcx.read(|cx| {
        let g = canvas.read(cx).source().read(cx).graph();
        (g.nodes.len(), g.edges.len())
    });
    assert_eq!((nodes_after_dup, edges_after_dup), (6, 3));
    assert_eq!(paste_counts.borrow().as_slice(), [(2, 1), (2, 1)]);

    // Undo removes the duplicated subgraph cleanly in one step.
    vcx.dispatch_keystroke(window, secondary_keystroke("z", false));
    vcx.refresh().expect("refresh after undo duplicate");
    let (nodes_after_undo, edges_after_undo) = vcx.read(|cx| {
        let g = canvas.read(cx).source().read(cx).graph();
        (g.nodes.len(), g.edges.len())
    });
    assert_eq!((nodes_after_undo, edges_after_undo), (4, 2));
    let selected_after_undo = vcx.read(|cx| canvas.read(cx).selection());
    assert_eq!(
        selection_events.borrow().as_slice(),
        [
            selected_after_paste,
            selected_after_duplicate,
            selected_after_undo
        ],
    );
}

#[gpui::test]
fn edge_style_resolver_can_read_parent_canvas_without_reentrancy_panic(cx: &mut TestAppContext) {
    let mut graph = Graph::<String, (), ()>::new();
    let a = graph.add_node(
        Node::new("card", CanvasPoint::new(80.0, 140.0), "A".to_owned())
            .with_sizing(NodeSizing::fixed(120.0, 60.0)),
    );
    let b = graph.add_node(
        Node::new("card", CanvasPoint::new(320.0, 140.0), "B".to_owned())
            .with_sizing(NodeSizing::fixed(120.0, 60.0)),
    );
    graph.add_edge(Edge::between_nodes(a, b));
    let store = cx.new(|_| GraphStore::new(graph));

    let observed_zoom = Rc::new(Cell::new(0.0_f32));
    let observed_clone = observed_zoom.clone();
    let (_, vcx, _canvas) = mount_canvas(cx, move |cx| {
        let weak_canvas = cx.entity().downgrade();
        let resolver = edge_style_resolver(
            move |_src: &Entity<GraphStore<String, (), ()>>, _target, cx| {
                // Reading parent FlowCanvas::engine() inside EdgeStyleResolver must NOT panic!
                if let Some(canvas_entity) = weak_canvas.upgrade() {
                    observed_clone.set(canvas_entity.read(cx).engine().viewport().zoom);
                }
                EdgeStyle::default()
                    .with_gradient(hsla(0.55, 0.75, 0.55, 1.0), hsla(0.82, 0.75, 0.65, 1.0))
            },
        );
        let renderer = node_renderer(|_src: &Entity<GraphStore<String, (), ()>>, _ctx, _, _| {
            div().size_full()
        });
        FlowCanvas::new("edge-resolver-reentrancy", store, renderer, cx)
            .with_edge_style_resolver(resolver)
    });
    let _ = vcx;
    assert!((observed_zoom.get() - 1.0).abs() < 1e-3);
}

#[gpui::test]
fn nodrag_child_fires_click_without_dragging_parent_card(cx: &mut TestAppContext) {
    let mut graph = Graph::<String, (), ()>::new();
    let node_id = graph.add_node(
        Node::new("card", CanvasPoint::new(100.0, 100.0), "card".to_owned())
            .with_sizing(NodeSizing::fixed(200.0, 100.0)),
    );
    let store = cx.new(|_| GraphStore::new(graph));

    let clicks = Rc::new(Cell::new(0_usize));
    let clicks_c = clicks.clone();
    let renderer = node_renderer(
        move |_src: &Entity<GraphStore<String, (), ()>>, ctx, _window, _cx| {
            let clicks_btn = clicks_c.clone();
            div().size_full().flex().flex_col().child(
                ctx.nodrag(
                    div()
                        .id("inner-tag-btn")
                        .w(px(120.0))
                        .h(px(40.0))
                        .on_click(move |_, _, _| {
                            clicks_btn.set(clicks_btn.get() + 1);
                        })
                        .child("Tag"),
                ),
            )
        },
    );
    let (_window, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new("nodrag-canvas", store, renderer, cx)
    });

    // Click and drag slightly inside the `ctx.nodrag(...)` button at (140, 120).
    vcx.simulate_mouse_down(
        gpui::point(px(140.0), px(120.0)),
        gpui::MouseButton::Left,
        Modifiers::default(),
    );
    vcx.simulate_mouse_move(
        gpui::point(px(170.0), px(125.0)),
        Some(gpui::MouseButton::Left),
        Modifiers::default(),
    );
    vcx.simulate_mouse_up(
        gpui::point(px(170.0), px(125.0)),
        gpui::MouseButton::Left,
        Modifiers::default(),
    );
    vcx.refresh().expect("refresh after nodrag click");

    assert_eq!(clicks.get(), 1, "inner button click handler must fire");
    let pos = vcx.read(|cx| canvas.read(cx).source().read(cx).graph().nodes[&node_id].pos);
    assert_eq!(
        pos,
        CanvasPoint::new(100.0, 100.0),
        "dragging over ctx.nodrag child must NOT move parent card"
    );
}

#[gpui::test]
fn drop_handler_commits_drag_and_splice_in_single_atomic_undo(cx: &mut TestAppContext) {
    let mut graph = Graph::<String, (), ()>::new();
    let a = graph.add_node(
        Node::new("node", CanvasPoint::new(60.0, 200.0), "A".to_owned())
            .with_sizing(NodeSizing::fixed(120.0, 60.0)),
    );
    let b = graph.add_node(
        Node::new("node", CanvasPoint::new(500.0, 200.0), "B".to_owned())
            .with_sizing(NodeSizing::fixed(120.0, 60.0)),
    );
    let c_start = CanvasPoint::new(280.0, 60.0);
    let c = graph.add_node(
        Node::new("node", c_start, "C".to_owned()).with_sizing(NodeSizing::fixed(120.0, 60.0)),
    );
    let orig_edge = graph.add_edge(Edge::between_nodes(a, b));
    let store = cx.new(|_| GraphStore::new(graph));
    let renderer =
        node_renderer(|_src: &Entity<GraphStore<String, (), ()>>, _ctx, _, _| div().size_full());

    let (window, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new("atomic-splice-canvas", store, renderer, cx)
            .with_shader_graph_preset()
            .with_drop_handler(|target, request| {
                let (jellyflow::DropIntent::SpliceEdge { edge, .. }, [node]) =
                    (request.preview.intent, request.drag_roots.as_slice())
                else {
                    return jellyflow::DropCommitOutcome::Unhandled;
                };
                let mut batch = request.default_batch;
                batch.changes.push(GraphChange::SpliceNodeOntoEdge {
                    edge,
                    node: *node,
                    in_anchor: EdgeAnchor::default(),
                    out_anchor: EdgeAnchor::default(),
                    allow_replace_existing: false,
                });
                jellyflow::DropCommitOutcome::from_apply(target.apply_change_batch(&batch), true)
            })
    });

    // Drag node C down onto the straight midpoint of edge A -> B (around x = 340, y = 230).
    vcx.simulate_mouse_down(
        gpui::point(px(340.0), px(90.0)),
        gpui::MouseButton::Left,
        Modifiers::default(),
    );
    vcx.simulate_mouse_move(
        gpui::point(px(340.0), px(230.0)),
        Some(gpui::MouseButton::Left),
        Modifiers::default(),
    );
    vcx.simulate_mouse_up(
        gpui::point(px(340.0), px(230.0)),
        gpui::MouseButton::Left,
        Modifiers::default(),
    );
    vcx.refresh().expect("refresh after drag splice");

    let (edge_count, has_orig, pos_after_splice) = vcx.read(|cx| {
        let g = canvas.read(cx).source().read(cx).graph();
        (
            g.edges.len(),
            g.edges.contains_key(&orig_edge),
            g.nodes[&c].pos,
        )
    });
    assert_eq!(edge_count, 2, "splice must replace 1 edge with 2 edges");
    assert!(!has_orig, "original edge must be replaced by splice");
    assert!(
        (pos_after_splice.y - c_start.y).abs() > 80.0,
        "node C must have moved onto the wire"
    );

    // A SINGLE Cmd/Ctrl+Z must atomically undo BOTH the splice AND node C's move!
    vcx.dispatch_keystroke(window, secondary_keystroke("z", false));
    vcx.refresh().expect("refresh after single atomic undo");
    let (edge_count_u, has_orig_u, pos_after_undo) = vcx.read(|cx| {
        let g = canvas.read(cx).source().read(cx).graph();
        (
            g.edges.len(),
            g.edges.contains_key(&orig_edge),
            g.nodes[&c].pos,
        )
    });
    assert_eq!(edge_count_u, 1);
    assert!(has_orig_u, "single undo must restore original edge");
    assert_eq!(
        pos_after_undo, c_start,
        "single undo must also restore node C's original position"
    );
}

#[gpui::test]
fn extra_modifier_shortcut_does_not_trigger_copy_and_paste_filters_focus_root(
    cx: &mut TestAppContext,
) {
    let mut graph = Graph::<String, (), ()>::new();
    let root = graph.add_node(
        Node::new("node", CanvasPoint::new(80.0, 120.0), "Root".to_owned())
            .with_sizing(NodeSizing::fixed(140.0, 70.0)),
    );
    let store = cx.new(|_| GraphStore::new(graph));
    let renderer =
        node_renderer(|_src: &Entity<GraphStore<String, (), ()>>, _ctx, _, _| div().size_full());

    let (window, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new("shortcut-focus-canvas", store, renderer, cx)
    });

    vcx.update(|window, cx| {
        window.focus(&canvas.read(cx).focus_handle(cx), cx);
        canvas.update(cx, |c, cx| assert!(c.select_node(Some(root), cx)));
    });
    vcx.refresh().expect("refresh selection");

    // Ctrl/Cmd + Alt + C must NOT trigger canvas copy (exact modifier check).
    let mut extra_mod = secondary_keystroke("c", false);
    extra_mod.modifiers.alt = true;
    vcx.dispatch_keystroke(window, extra_mod);
    vcx.dispatch_keystroke(window, secondary_keystroke("v", false));
    assert_eq!(
        vcx.read(|cx| canvas.read(cx).source().read(cx).graph().nodes.len()),
        1
    );

    vcx.update(|window, cx| {
        canvas.update(cx, |c, cx| c.set_focus_root(Some(root), false, window, cx));
    });
    vcx.refresh().expect("refresh focus root");
    vcx.dispatch_keystroke(window, secondary_keystroke("d", false));
    vcx.refresh()
        .expect("refresh after duplicate under focus root");

    let selected_after_dup =
        vcx.read(|cx| canvas.read(cx).engine().view().selection().nodes.clone());
    assert!(
        selected_after_dup.iter().all(|&id| id == root),
        "pasted invisible nodes outside focus_root must not be selected: {selected_after_dup:?}"
    );
}

#[gpui::test]
fn stress_gpui_2000_node_virtualization_minimap_resolver_and_interaction_churn(
    cx: &mut TestAppContext,
) {
    use jellyflow::{EmphasisMode, GraphPolicy, NodeEmphasis, PortCapacity};
    use jellyflow_gpui::{MiniMapNodeStyle, minimap_style_resolver};

    let mut graph = Graph::<String, (), ()>::new();
    let mut nodes = Vec::with_capacity(2_000);
    let mut ins = Vec::with_capacity(2_000);
    let mut outs = Vec::with_capacity(2_000);

    for r in 0..40_usize {
        for c in 0..50_usize {
            let nid = graph.add_node(
                Node::new(
                    "op",
                    CanvasPoint::new(c as f32 * 260.0, r as f32 * 140.0),
                    format!("N{r}_{c}"),
                )
                .with_sizing(NodeSizing::fixed(180.0, 84.0)),
            );
            let p_in = graph.add_port(
                Port::new(nid, "in", PortDirection::In).with_capacity(PortCapacity::Multi),
            );
            let p_out = graph.add_port(Port::new(nid, "out", PortDirection::Out));
            nodes.push(nid);
            ins.push(p_in);
            outs.push(p_out);
        }
    }
    for r in 0..40_usize {
        for c in 0..50_usize {
            let i = r * 50 + c;
            if c + 1 < 50 {
                graph.add_edge(Edge::between_ports(
                    nodes[i],
                    outs[i],
                    nodes[i + 1],
                    ins[i + 1],
                ));
            }
            if r + 1 < 40 {
                graph.add_edge(Edge::between_ports(
                    nodes[i],
                    outs[i],
                    nodes[i + 50],
                    ins[i + 50],
                ));
            }
        }
    }

    let store = cx.new(|_| GraphStore::new(graph).with_policy(GraphPolicy::dag()));
    let rendered_this_frame = Rc::new(Cell::new(0_usize));
    let rendered_counter = rendered_this_frame.clone();
    let saw_dimmed = Rc::new(Cell::new(false));
    let saw_dimmed_c = saw_dimmed.clone();
    let renderer = node_renderer(
        move |_src: &Entity<GraphStore<String, (), ()>>, ctx, _, _| {
            rendered_counter.set(rendered_counter.get() + 1);
            if ctx.emphasis() == NodeEmphasis::Dimmed {
                saw_dimmed_c.set(true);
            }
            div().size_full()
        },
    );

    let minimap_calls = Rc::new(Cell::new(0_usize));
    let minimap_calls_c = minimap_calls.clone();
    let (window, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        let weak_canvas = cx.entity().downgrade();
        let mm_resolver = minimap_style_resolver(
            move |_src: &Entity<GraphStore<String, (), ()>>, target, cx| {
                // Verify MiniMapStyleResolver can safely read canvas engine without re-entrancy!
                if let Some(c) = weak_canvas.upgrade() {
                    let _ = c.read(cx).engine().viewport().zoom;
                }
                minimap_calls_c.set(minimap_calls_c.get() + 1);
                if target.selected {
                    MiniMapNodeStyle::default().with_fill(hsla(0.55, 0.9, 0.65, 1.0))
                } else {
                    MiniMapNodeStyle::default().with_fill(hsla(0.72, 0.7, 0.55, 0.85))
                }
            },
        );
        FlowCanvas::new("stress-2000-canvas", store, renderer, cx)
            .with_shader_graph_preset()
            .with_emphasis_mode(EmphasisMode::selection_lineage(true, true))
            .with_minimap_style_resolver(mm_resolver)
    });

    // 1. Virtualization: fewer than 65 out of 2,000 cards mounted in the viewport!
    rendered_this_frame.set(0);
    vcx.update(|window, cx| {
        let focus = canvas.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        canvas.update(cx, |c, cx| {
            c.select_node(Some(nodes[51]), cx);
        });
    });
    vcx.refresh().expect("refresh 2000-node canvas");
    assert!(
        rendered_this_frame.get() > 0 && rendered_this_frame.get() < 65,
        "expected < 65 virtualized cards out of 2,000, rendered {}",
        rendered_this_frame.get()
    );
    assert!(
        saw_dimmed.get(),
        "SelectionLineage emphasis must mark unrelated visible cards as Dimmed"
    );
    assert!(
        minimap_calls.get() >= 2_000,
        "MiniMapStyleResolver must style visible minimap nodes safely"
    );

    // 2. Rapid zoom LOD churn + Tab/Arrow DAG navigation + Blueprint Enter must NOT hoist!
    for zoom in [0.18_f32, 0.40, 1.0, 2.2, 1.0] {
        vcx.update(|window, cx| {
            canvas.update(cx, |c, cx| c.set_zoom(zoom, None, window, cx));
        });
        vcx.refresh().expect("refresh after zoom churn");
    }
    vcx.dispatch_keystroke(window, gpui::Keystroke::parse("tab").unwrap());
    vcx.dispatch_keystroke(window, gpui::Keystroke::parse("right").unwrap());
    vcx.dispatch_keystroke(window, gpui::Keystroke::parse("enter").unwrap());
    vcx.refresh().expect("refresh after keyboard churn");

    assert_eq!(
        vcx.read(|cx| canvas.read(cx).engine().view().focus_root()),
        None,
        "Enter in Blueprint shader preset must NOT hoist focus_root"
    );

    // 3. Delete selected node + Undo restores exact 2,000 nodes + zero idle ticks at rest.
    let before_del = vcx.read(|cx| canvas.read(cx).source().read(cx).graph().nodes.len());
    vcx.dispatch_keystroke(window, gpui::Keystroke::parse("backspace").unwrap());
    vcx.refresh().expect("refresh after delete");
    let after_del = vcx.read(|cx| canvas.read(cx).source().read(cx).graph().nodes.len());
    assert_eq!(after_del, before_del - 1);

    vcx.dispatch_keystroke(window, secondary_keystroke("z", false));
    vcx.refresh().expect("refresh after undo");
    let after_undo = vcx.read(|cx| canvas.read(cx).source().read(cx).graph().nodes.len());
    assert_eq!(after_undo, 2_000);
    assert!(
        !vcx.read(|cx| canvas.read(cx).engine().needs_tick()),
        "2,000-node GPUI canvas must maintain zero idle frame ticks at rest"
    );
}

#[gpui::test]
fn screen_space_chrome_clamps_and_handles_clicks_without_measuring_nodes(cx: &mut TestAppContext) {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(Node::new("card", CanvasPoint::new(24.0, 12.0), ()));
    let b = graph.add_node(Node::new("card", CanvasPoint::new(324.0, 12.0), ()));
    let edge = graph.add_edge(Edge::between_nodes(a, b).with_route(jellyflow::EdgeRoute::Straight));
    let store = cx.new(|_| GraphStore::new(graph));
    let renderer =
        node_renderer(|_src: &Entity<GraphStore>, _, _, _| div().w(px(120.0)).h(px(64.0)));
    let toolbar_bounds = Rc::new(Cell::new(None::<Bounds<gpui::Pixels>>));
    let toolbar_clicks = Rc::new(Cell::new(0));
    let edge_clicks = Rc::new(Cell::new(0));
    let node_chrome = Rc::new(Cell::new(None));
    let (_, mut vcx, canvas) = mount_canvas(cx, {
        let toolbar_bounds = toolbar_bounds.clone();
        let toolbar_clicks = toolbar_clicks.clone();
        let edge_clicks = edge_clicks.clone();
        let node_chrome = node_chrome.clone();
        move |cx| {
            let canvas = cx.entity().downgrade();
            FlowCanvas::new("screen-chrome", store, renderer, cx)
                .with_selection_overlay_renderer(selection_overlay_renderer(
                    move |_, ctx, _, app| {
                        let canvas = canvas.upgrade().unwrap();
                        assert!(
                            canvas
                                .read(app)
                                .engine()
                                .view()
                                .selection()
                                .nodes
                                .contains(&a)
                        );
                        assert_eq!(ctx.selected_nodes, [a]);
                        assert_eq!(ctx.zoom, 1.0);
                        assert_eq!(ctx.bounds.size, jellyflow::ViewSize::new(120.0, 64.0));
                        let bounds = toolbar_bounds.clone();
                        let clicks = toolbar_clicks.clone();
                        div()
                            .relative()
                            .child(
                                gpui::canvas(
                                    move |rect, _, _| bounds.set(Some(rect)),
                                    |_, (), _, _| {},
                                )
                                .absolute()
                                .size_full(),
                            )
                            .child(div().id("toolbar").w(px(240.0)).h(px(24.0)).on_click(
                                move |_, _, _| {
                                    clicks.set(clicks.get() + 1);
                                },
                            ))
                    },
                ))
                .with_edge_hover_action_renderer(edge_hover_action_renderer(move |_, ctx, _, _| {
                    assert_eq!(ctx.edge, edge);
                    assert_eq!(ctx.screen_pos, jellyflow::ViewPoint::new(234.0, 44.0));
                    let clicks = edge_clicks.clone();
                    div().id("splice").size(px(32.0)).on_click(move |_, _, _| {
                        clicks.set(clicks.get() + 1);
                    })
                }))
                .with_node_hover_chrome_renderer(node_hover_chrome_renderer(move |_, ctx, _, _| {
                    node_chrome.set(Some(ctx.item.screen_rect()));
                    div().size(px(24.0))
                }))
        }
    });
    let measured = vcx.read(|cx| canvas.read(cx).engine().view().measured_node_sizes());
    assert_eq!(measured[&a], jellyflow::CanvasSize::new(120.0, 64.0));
    vcx.update(|_, cx| canvas.update(cx, |c, cx| assert!(c.select_node(Some(a), cx))));
    vcx.refresh().unwrap();
    assert_eq!(toolbar_bounds.get().unwrap().origin, point(px(6.), px(6.)));

    let empty_corner = Point::new(px(8.0), px(8.0));
    vcx.simulate_mouse_move(empty_corner, None, Modifiers::default());
    vcx.simulate_mouse_down(empty_corner, gpui::MouseButton::Left, Modifiers::default());
    assert!(vcx.read(|cx| canvas.read(cx).engine().captured_button().is_none()));
    vcx.simulate_mouse_up(empty_corner, gpui::MouseButton::Left, Modifiers::default());
    assert_eq!(toolbar_clicks.get(), 1);

    let node_point = Point::new(px(60.0), px(45.0));
    vcx.simulate_mouse_move(node_point, None, Modifiers::default());
    vcx.refresh().unwrap();
    let rect = node_chrome.get().expect("node hover chrome rendered");
    assert_eq!(rect.origin, jellyflow::ViewPoint::new(24.0, 12.0));
    assert_eq!(rect.size, jellyflow::ViewSize::new(120.0, 64.0));

    // Node hover chrome is painted and registered above the overlapping toolbar.
    vcx.read(|cx| {
        let c = canvas.read(cx);
        let part = |x| c.pick_detail(point(px(x), px(16.))).unwrap().part;
        assert_eq!(
            part(130.),
            jellyflow::CanvasPart::Overlay(jellyflow::OverlayId::new(0))
        );
        assert_eq!(
            part(90.),
            jellyflow::CanvasPart::Overlay(jellyflow::OverlayId::new(2))
        );
    });
    let midpoint = Point::new(px(234.0), px(44.0));
    vcx.simulate_mouse_move(midpoint, None, Modifiers::default());
    vcx.refresh().unwrap();
    let button_corner = Point::new(px(222.0), px(56.0));
    vcx.simulate_mouse_move(button_corner, None, Modifiers::default());
    vcx.refresh().unwrap();
    vcx.simulate_click(button_corner, Modifiers::default());
    assert_eq!(edge_clicks.get(), 1);
    vcx.read(|cx| {
        let engine = canvas.read(cx).engine();
        assert!(engine.view().selection().nodes.contains(&a));
        assert!(engine.view().selection().edges.is_empty());
        assert_eq!(engine.view().measured_node_sizes(), measured);
        assert!(!engine.needs_tick());
    });
}

#[gpui::test]
fn inline_edit_requests_suspend_shortcuts_and_restore_canvas_focus(cx: &mut TestAppContext) {
    let mut graph: Graph = Graph::new();
    let node =
        graph.add_node(Node::new("card", CanvasPoint::new(120.0, 100.0), ()).with_muted(true));
    let store = cx.new(|_| GraphStore::new(graph));
    let editor_focus = cx.update(|cx| cx.focus_handle());
    let rendered_editing = Rc::new(Cell::new(false));
    let renderer = node_renderer({
        let editor_focus = editor_focus.clone();
        let rendered_editing = rendered_editing.clone();
        move |_: &Entity<GraphStore>, ctx, _, _| {
            assert!(ctx.is_muted());
            rendered_editing.set(ctx.is_editing());
            div().size(px(100.0)).track_focus(&editor_focus)
        }
    });
    let (window, mut vcx, canvas) = mount_canvas(cx, {
        let store = store.clone();
        move |cx| FlowCanvas::new("edit", store, renderer, cx)
    });
    let requested = Rc::new(Cell::new(None));
    vcx.update(|window, cx| {
        let request = requested.clone();
        cx.subscribe(&canvas, move |_, event, _| {
            if let FlowCanvasEvent::Engine(CanvasEvent::EditRequested(node)) = event {
                request.set(Some(*node));
            }
        })
        .detach();
        window.focus(&canvas.read(cx).focus_handle(cx), cx);
        canvas.update(cx, |c, cx| assert!(c.select_node(Some(node), cx)));
    });
    vcx.refresh().unwrap();
    vcx.dispatch_keystroke(window, Keystroke::parse("f2").unwrap());
    assert_eq!(requested.get(), Some(node));

    vcx.update(|_, cx| canvas.update(cx, |c, cx| c.begin_edit(node, cx)));
    vcx.refresh().unwrap();
    assert!(rendered_editing.get());
    vcx.simulate_event(gpui::KeyDownEvent {
        keystroke: Keystroke::parse("escape").unwrap(),
        is_held: false,
        prefer_character_input: true,
    });
    assert_eq!(vcx.read(|cx| canvas.read(cx).editing_node()), Some(node));
    vcx.dispatch_keystroke(window, Keystroke::parse("space").unwrap());
    vcx.dispatch_keystroke(window, Keystroke::parse("backspace").unwrap());
    assert!(vcx.read(|cx| store.read(cx).node(node).is_some()));

    vcx.update(|window, cx| {
        window.focus(&editor_focus, cx);
        assert!(editor_focus.is_focused(window));
        canvas.update(cx, |c, cx| c.end_edit(window, cx));
        assert!(canvas.read(cx).focus_handle(cx).is_focused(window));
        assert_eq!(canvas.read(cx).editing_node(), None);
    });
    vcx.refresh().unwrap();
    assert!(!rendered_editing.get());
    vcx.dispatch_keystroke(window, Keystroke::parse("space").unwrap());

    vcx.update(|_, cx| {
        canvas.update(cx, |c, cx| c.begin_edit(node, cx));
        store.update(cx, |store, cx| {
            store
                .mutate(|graph| graph.nodes.get_mut(&node).unwrap().hidden = true)
                .unwrap();
            cx.notify();
        });
    });
    assert_eq!(vcx.read(|cx| canvas.read(cx).editing_node()), None);
    vcx.update(|_, cx| {
        store.update(cx, |store, cx| {
            assert!(store.undo());
            cx.notify();
        });
    });
    vcx.update(|_, cx| {
        canvas.update(cx, |c, cx| c.begin_edit(node, cx));
        assert_eq!(canvas.read(cx).editing_node(), Some(node));
        store.update(cx, |store, cx| {
            store.delete([node], []);
            cx.notify();
        });
    });
    assert_eq!(vcx.read(|cx| canvas.read(cx).editing_node()), None);
}

#[gpui::test]
fn camera_navigation_records_discrete_moves_and_restores_bookmark_focus(cx: &mut TestAppContext) {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(Node::new("card", CanvasPoint::new(80.0, 120.0), ()));
    let b = graph.add_node(Node::new("card", CanvasPoint::new(1000.0, 400.0), ()));
    let store = cx.new(|_| GraphStore::new(graph));
    let renderer = node_renderer(|_: &Entity<GraphStore>, _, _, _| div().size(px(100.0)));
    let (window, mut vcx, canvas) =
        mount_canvas(cx, move |cx| FlowCanvas::new("camera", store, renderer, cx));
    let branch_viewport = vcx.update(|window, cx| {
        cx.set_reduce_motion(true);
        window.focus(&canvas.read(cx).focus_handle(cx), cx);
        canvas.update(cx, |c, cx| {
            c.save_bookmark("overview", cx);
            assert!(!c.can_navigate_back());
            c.fit_view(40.0, None, window, cx);
            let fitted_all = c.viewport();
            c.fit_nodes(&[a], 40.0, None, window, cx);
            let fitted_a = c.viewport();
            assert_ne!(fitted_all, fitted_a);
            c.fit_nodes(&[a], 40.0, None, window, cx);
            c.focus_node(b, false, None, window, cx);
            let focused_b = c.viewport();
            assert_ne!(focused_b, fitted_a);
            c.navigate_back(None, window, cx);
            assert_eq!(c.viewport(), fitted_a);
            c.navigate_back(None, window, cx);
            assert_eq!(c.viewport(), fitted_all);
            assert!(c.can_navigate_forward());
            c.navigate_forward(None, window, cx);
            assert_eq!(c.viewport(), fitted_a);
            c.navigate_forward(None, window, cx);
            assert_eq!(c.viewport(), focused_b);
            assert!(!c.can_navigate_forward());

            c.set_focus_root(Some(a), false, window, cx);
            c.fit_view(50.0, None, window, cx);
            c.save_bookmark("branch", cx);
            let branch = c.viewport();
            assert!(c.goto_bookmark("overview", None, window, cx));
            assert_eq!(c.viewport(), ViewportTransform::default());
            assert_eq!(c.engine().view().focus_root(), None);
            assert!(c.goto_bookmark("branch", Some(ViewportTransition::FAST), window, cx));
            assert_eq!(c.viewport(), branch);
            assert_eq!(c.engine().view().focus_root(), Some(a));
            assert!(c.remove_bookmark("branch", cx));
            assert!(!c.goto_bookmark("branch", None, window, cx));
            branch
        })
    });
    vcx.refresh().unwrap();
    vcx.dispatch_keystroke(window, Keystroke::parse("alt-left").unwrap());
    assert_eq!(
        vcx.read(|cx| canvas.read(cx).viewport()),
        ViewportTransform::default()
    );
    vcx.dispatch_keystroke(window, Keystroke::parse("alt-right").unwrap());
    assert_eq!(vcx.read(|cx| canvas.read(cx).viewport()), branch_viewport);
    assert!(!vcx.read(|cx| canvas.read(cx).engine().needs_tick()));
}

#[gpui::test]
fn unfolding_spawns_only_revealed_descendants_and_settles(cx: &mut TestAppContext) {
    let mut graph: Graph = Graph::new();
    let anchor = CanvasPoint::new(120.0, 100.0);
    let target = CanvasPoint::new(340.0, 160.0);
    let root = graph.add_node(Node::new("root", anchor, ()).with_collapsed(true));
    let child = graph.add_node(
        Node::new("child", target, ())
            .with_branch_parent(root, 0)
            .with_collapsed(true),
    );
    let folded = graph.add_node(
        Node::new("grandchild", CanvasPoint::new(560.0, 180.0), ()).with_branch_parent(child, 0),
    );
    let store = cx.new(|_| GraphStore::new(graph));
    let renderer = node_renderer(|_: &Entity<GraphStore>, _, _, _| div().size(px(100.0)));
    let (_, mut vcx, canvas) =
        mount_canvas(cx, move |cx| FlowCanvas::new("spawn", store, renderer, cx));
    let measured_events = Rc::new(Cell::new(0usize));
    let measured_counter = measured_events.clone();
    vcx.update(|window, cx| {
        cx.subscribe(&canvas, move |_, event, _| {
            if matches!(event, FlowCanvasEvent::GeometryMeasured) {
                measured_counter.set(measured_counter.get() + 1);
            }
        })
        .detach();
        cx.set_reduce_motion(false);
        canvas.update(cx, |c, cx| {
            c.toggle_view_collapsed(root, window, cx);
            let engine = c.engine();
            assert!(engine.view().is_node_effectively_visible(child));
            assert!(!engine.view().is_node_effectively_visible(folded));
            let presentation = engine.presentation(c.source().read(cx));
            assert_eq!(presentation.node_visual_overrides.len(), 1);
            assert_eq!(
                presentation.node_visual_overrides.get(&child),
                Some(&anchor)
            );
            assert!(engine.needs_tick());
        });
    });
    let mut previous_x = anchor.x;
    let mut intermediate_frames = 0;
    for _ in 0..32 {
        if !vcx.read(|cx| canvas.read(cx).engine().needs_tick()) {
            break;
        }
        vcx.executor().advance_clock(Duration::from_millis(16));
        assert!(vcx.update(|window, cx| window.simulate_next_frame(cx)) > 0);
        vcx.read(|cx| {
            let canvas = canvas.read(cx);
            let source = canvas.source().read(cx);
            let presentation = canvas.engine().presentation(source);
            if let Some(pos) = presentation.node_visual_overrides.get(&child) {
                assert!(
                    pos.x > previous_x && pos.x < target.x,
                    "frame position: {pos:?}"
                );
                previous_x = pos.x;
                intermediate_frames += 1;
            }
            assert_eq!(source.graph().nodes[&child].pos, target);
        });
    }
    assert!(intermediate_frames > 1);
    vcx.read(|cx| {
        let canvas = canvas.read(cx);
        let engine = canvas.engine();
        assert!(!engine.needs_tick());
        assert!(
            engine
                .presentation(canvas.source().read(cx))
                .node_visual_overrides
                .is_empty()
        );
    });
    // Settling allows the newly revealed child's first canonical measurement, emitting one
    // deferred GeometryMeasured notification before the canvas goes completely idle.
    let measured_before_drain = measured_events.get();
    vcx.update(|window, cx| {
        assert_eq!(window.simulate_next_frame(cx), 1);
        assert_eq!(window.simulate_next_frame(cx), 0);
    });
    assert_eq!(measured_events.get(), measured_before_drain + 1);
    vcx.update(|window, cx| {
        cx.set_reduce_motion(true);
        canvas.update(cx, |c, cx| {
            c.toggle_view_collapsed(root, window, cx);
            c.toggle_view_collapsed(root, window, cx);
            assert!(c.engine().view().is_node_effectively_visible(child));
            assert!(!c.engine().needs_tick());
        });
    });
}

#[gpui::test]
fn stationary_modifiers_and_drop_preview_renderer_update_live(cx: &mut TestAppContext) {
    let mut graph = Graph::new();
    let root = graph.add_node(
        Node::new("root", CanvasPoint::new(80.0, 100.0), ())
            .with_sizing(NodeSizing::fixed(120.0, 60.0)),
    );
    let child = graph.add_node(
        Node::new("child", CanvasPoint::new(80.0, 220.0), ())
            .with_sizing(NodeSizing::fixed(120.0, 60.0))
            .with_branch_parent(root, 0),
    );
    let target = graph.add_node(
        Node::new("target", CanvasPoint::new(360.0, 100.0), ())
            .with_sizing(NodeSizing::fixed(160.0, 80.0)),
    );
    let store = cx.new(|_| GraphStore::new(graph));

    let seen_roles: Rc<RefCell<Vec<(NodeId, bool, bool)>>> = Rc::new(RefCell::new(Vec::new()));
    let seen_roles_ref = seen_roles.clone();
    let renderer = node_renderer(move |_: &Entity<GraphStore>, ctx, _, _| {
        seen_roles_ref
            .borrow_mut()
            .push((ctx.id(), ctx.is_dragged, ctx.is_drag_root));
        div().size_full()
    });

    type SeenPreview = (jellyflow::DropIntent, Vec<NodeId>, Vec<NodeId>);
    let seen_preview: Rc<RefCell<Option<SeenPreview>>> = Rc::new(RefCell::new(None));
    let seen_preview_ref = seen_preview.clone();
    let preview_renderer = drop_preview_renderer(move |_: &Entity<GraphStore>, ctx, _, _| {
        *seen_preview_ref.borrow_mut() = Some((
            ctx.preview.intent,
            ctx.drag_roots.clone(),
            ctx.dragging_nodes.clone(),
        ));
        Some(DropPreviewOverlay::augment(div().size_full()))
    });

    let mut profile = jellyflow::CanvasProfile::mindmap();
    profile.drop.merge_mode = jellyflow::DropMergeMode::AltOnly;
    let (_window, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new("live-mod-canvas", store, renderer, cx)
            .with_profile(profile)
            .with_drop_preview_renderer(preview_renderer)
    });

    // Drag root onto target's left outer edge (380, 140) without Alt -> AsChild.
    vcx.simulate_mouse_down(
        point(px(140.0), px(130.0)),
        MouseButton::Left,
        Modifiers::default(),
    );
    seen_roles.borrow_mut().clear();
    vcx.simulate_mouse_move(
        point(px(380.0), px(140.0)),
        Some(MouseButton::Left),
        Modifiers::default(),
    );
    vcx.refresh().unwrap();

    // Verify NodeRenderContext splits is_drag_root vs is_dragged and DropPreviewRenderer sees roots.
    assert!(seen_roles.borrow().contains(&(root, true, true)));
    assert!(seen_roles.borrow().contains(&(child, true, false)));
    let mut expected_dragging = vec![root, child];
    expected_dragging.sort();
    assert_eq!(
        seen_preview
            .borrow()
            .as_ref()
            .map(|(i, r, d)| (*i, r.clone(), d.clone())),
        Some((
            jellyflow::DropIntent::AsChild {
                parent: target,
                side: jellyflow::BranchSide::Left,
            },
            vec![root],
            expected_dragging,
        ))
    );

    // Press Alt WITHOUT moving the mouse -> immediately flips preview to MergeInto.
    vcx.simulate_event(gpui::ModifiersChangedEvent {
        modifiers: Modifiers::alt(),
        capslock: gpui::Capslock::default(),
    });
    vcx.refresh().unwrap();
    assert_eq!(
        vcx.read(|cx| canvas.read(cx).drop_preview(cx).map(|p| p.intent)),
        Some(jellyflow::DropIntent::MergeInto { target })
    );
    assert_eq!(
        seen_preview.borrow().as_ref().map(|(i, _, _)| *i),
        Some(jellyflow::DropIntent::MergeInto { target })
    );

    // Release Alt WITHOUT moving the mouse -> reverts immediately to AsChild.
    vcx.simulate_event(gpui::ModifiersChangedEvent {
        modifiers: Modifiers::default(),
        capslock: gpui::Capslock::default(),
    });
    vcx.refresh().unwrap();
    assert_eq!(
        vcx.read(|cx| canvas.read(cx).drop_preview(cx).map(|p| p.intent)),
        Some(jellyflow::DropIntent::AsChild {
            parent: target,
            side: jellyflow::BranchSide::Left,
        })
    );
}

#[gpui::test]
fn imperative_external_drag_survives_frames_syncs_modifiers_and_emits_full_preview(
    cx: &mut TestAppContext,
) {
    let mut graph = Graph::new();
    let target = graph.add_node(
        Node::new("target", CanvasPoint::new(300.0, 120.0), ())
            .with_sizing(NodeSizing::fixed(180.0, 100.0)),
    );
    let store = cx.new(|_| GraphStore::new(graph));
    let renderer = node_renderer(|_: &Entity<GraphStore>, _, _, _| div().size_full());

    let seen_badges = Rc::new(Cell::new(0usize));
    let seen_badges_ref = seen_badges.clone();
    let seen_ext_id: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    let seen_ext_id_ref = seen_ext_id.clone();
    let preview_renderer = drop_preview_renderer(move |_: &Entity<GraphStore>, ctx, _, _| {
        seen_badges_ref.set(ctx.side_badge_screen_rects().len());
        *seen_ext_id_ref.borrow_mut() = ctx.external_payload_id.clone();
        Some(DropPreviewOverlay::replace(div().size_full()))
    });

    let mut profile = jellyflow::CanvasProfile::spatial_hypertext();
    profile.drop.merge_mode = jellyflow::DropMergeMode::AltOnly;
    let (_window, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new("imperative-ext-canvas", store, renderer, cx)
            .with_profile(profile)
            .with_drop_preview_renderer(preview_renderer)
    });

    let emitted = Rc::new(RefCell::new(Vec::new()));
    vcx.update(|_, cx| {
        let emitted = emitted.clone();
        cx.subscribe(&canvas, move |_, event, _| {
            emitted.borrow_mut().push(event.clone());
        })
        .detach();
    });

    // Hover target card body via imperative external drag -> arms both side badges.
    let body_pos = point(px(390.0), px(170.0));
    let preview = vcx.update(|window, cx| {
        canvas.update(cx, |c, cx| {
            c.update_external_drag("pdf-excerpt", body_pos, Modifiers::default(), window, cx)
        })
    });
    assert!(preview.is_some());
    assert_eq!(preview.unwrap().side_badges_iter().count(), 2);

    // Refreshing frames must NOT cancel an imperative external drag even when !cx.has_active_drag().
    vcx.refresh().unwrap();
    assert_eq!(seen_badges.get(), 2);
    assert_eq!(seen_ext_id.borrow().as_deref(), Some("pdf-excerpt"));
    assert_eq!(
        vcx.read(|cx| canvas.read(cx).active_external_drag_id().map(str::to_owned)),
        Some("pdf-excerpt".to_owned())
    );

    // Syncing Alt modifier while stationary flips to MergeInto without any mouse move.
    vcx.update(|window, cx| {
        canvas.update(cx, |c, cx| c.sync_modifiers(Modifiers::alt(), window, cx));
    });
    assert_eq!(
        vcx.read(|cx| canvas.read(cx).drop_preview(cx).map(|p| p.intent)),
        Some(jellyflow::DropIntent::MergeInto { target })
    );

    // Commit imperative drag -> emits FlowCanvasEvent::ExternalDrop carrying full DropPreview.
    let committed = vcx.update(|window, cx| {
        canvas.update(cx, |c, cx| {
            c.commit_external_drag(
                ExternalDragPayload::new("pdf-excerpt", "Excerpt").with_body("Quote"),
                body_pos,
                Modifiers::alt(),
                window,
                cx,
            )
        })
    });
    assert!(committed.is_some());
    assert!(emitted.borrow().iter().any(|event| matches!(
        event,
        FlowCanvasEvent::ExternalDrop {
            payload,
            preview,
            intent,
            ..
        } if payload.id == "pdf-excerpt"
            && *intent == (jellyflow::DropIntent::MergeInto { target })
            && preview.target_node == Some(target)
            && preview.target_rect.is_some()
    )));
}

#[gpui::test]
fn native_external_drag_pauses_on_window_exit_and_resumes_on_reentry(cx: &mut TestAppContext) {
    let mut graph = Graph::new();
    graph.add_node(
        Node::new("target", CanvasPoint::new(200.0, 120.0), ())
            .with_sizing(NodeSizing::fixed(160.0, 90.0)),
    );
    let store = cx.new(|_| GraphStore::new(graph));
    let renderer = node_renderer(|_: &Entity<GraphStore>, _, _, _| div().size_full());
    let canvas = cx.new(|cx| FlowCanvas::new("exit-resume-canvas", store, renderer, cx));
    let (_window, mut vcx, _) = mount_with_side_pane(cx, canvas.clone());
    vcx.refresh().unwrap();

    let pos = point(px(400.0), px(200.0));
    begin_native_excerpt_drag(&mut vcx);
    vcx.simulate_mouse_move(pos, Some(MouseButton::Left), Modifiers::default());
    assert!(vcx.read(|cx| canvas.read(cx).drop_preview(cx).is_some()));

    // Brief cursor exit from the window pauses the preview without permanently suppressing it.
    vcx.simulate_event(gpui::MouseExitEvent {
        position: point(px(-10.0), px(200.0)),
        pressed_button: Some(MouseButton::Left),
        modifiers: Modifiers::default(),
    });
    assert!(vcx.read(|cx| canvas.read(cx).drop_preview(cx).is_none()));

    // Moving back into the canvas resumes the live drop preview immediately.
    vcx.simulate_mouse_move(pos, Some(MouseButton::Left), Modifiers::default());
    assert!(vcx.read(|cx| canvas.read(cx).drop_preview(cx).is_some()));
}

#[gpui::test]
fn viewport_settled_and_moving_signals_cover_pan_animation_wheel_debounce_and_doc_swap(
    cx: &mut TestAppContext,
) {
    let mut graph = Graph::new();
    graph.add_node(
        Node::new("card", CanvasPoint::new(160.0, 120.0), ())
            .with_sizing(NodeSizing::fixed(180.0, 90.0)),
    );
    let store = cx.new(|_| GraphStore::new(graph));

    let observed_moving = Rc::new(Cell::new(false));
    let observed_moving_ref = observed_moving.clone();
    let renderer = node_renderer(move |_: &Entity<GraphStore>, ctx, _, _| {
        observed_moving_ref.set(ctx.is_viewport_moving);
        div().size_full()
    });

    let mut profile = jellyflow::CanvasProfile::default();
    profile.scene.compact_zoom = Some(0.55);
    profile.scene.overview_zoom = Some(0.28);
    let (_window, mut vcx, canvas) = mount_canvas(cx, {
        let store = store.clone();
        move |cx| {
            FlowCanvas::new("viewport-settled-canvas", store, renderer, cx)
                .with_profile(profile)
                .with_viewport_settle_delay(Duration::from_millis(150))
        }
    });

    let settled_events: Rc<
        RefCell<Vec<(ViewportTransform, jellyflow::ViewSize, jellyflow::NodeLod)>>,
    > = Rc::new(RefCell::new(Vec::new()));
    vcx.update(|_, cx| {
        cx.set_reduce_motion(false);
        let settled_events = settled_events.clone();
        cx.subscribe(&canvas, move |_, event, _| {
            if let FlowCanvasEvent::ViewportSettled {
                viewport,
                viewport_size,
                lod,
            } = *event
            {
                settled_events
                    .borrow_mut()
                    .push((viewport, viewport_size, lod));
            }
        })
        .detach();
    });

    // 1. Initial mount is calm: no spurious ViewportSettled, not moving, Full LOD.
    assert!(settled_events.borrow().is_empty());
    assert!(!vcx.read(|cx| canvas.read(cx).is_viewport_moving()));
    assert_eq!(
        vcx.read(|cx| canvas.read(cx).lod()),
        jellyflow::NodeLod::Full
    );
    assert!(!observed_moving.get());

    // 2. Zero-pixel middle-mouse press+release does not emit ViewportSettled.
    let pan_start = point(px(500.0), px(340.0));
    vcx.simulate_mouse_down(pan_start, MouseButton::Middle, Modifiers::default());
    vcx.simulate_mouse_up(pan_start, MouseButton::Middle, Modifiers::default());
    assert!(settled_events.borrow().is_empty());

    // 3. Real pan drag marks moving during drag and settles at 0ms on mouse-up.
    vcx.simulate_mouse_down(pan_start, MouseButton::Middle, Modifiers::default());
    vcx.simulate_mouse_move(
        point(px(620.0), px(390.0)),
        Some(MouseButton::Middle),
        Modifiers::default(),
    );
    vcx.refresh().unwrap();
    assert!(vcx.read(|cx| canvas.read(cx).is_viewport_moving()));
    assert!(observed_moving.get());
    assert!(settled_events.borrow().is_empty());

    vcx.simulate_mouse_up(
        point(px(620.0), px(390.0)),
        MouseButton::Middle,
        Modifiers::default(),
    );
    assert_eq!(settled_events.borrow().len(), 1);
    assert!(!vcx.read(|cx| canvas.read(cx).is_viewport_moving()));
    vcx.refresh().unwrap();
    assert!(!observed_moving.get());
    let (pan_vp, pan_size, pan_lod) = settled_events.borrow()[0];
    assert_eq!(pan_vp, vcx.read(|cx| canvas.read(cx).viewport()));
    assert!(pan_size.is_positive_finite());
    assert_eq!(pan_lod, jellyflow::NodeLod::Full);

    // 4. Smooth camera animation settles on the exact completion tick with updated LOD.
    vcx.update(|window, cx| {
        canvas.update(cx, |c, cx| {
            c.set_zoom(0.45, Some(ViewportTransition::FAST), window, cx);
        });
    });
    assert!(vcx.read(|cx| canvas.read(cx).is_viewport_moving()));
    assert_eq!(settled_events.borrow().len(), 1);
    for _ in 0..32 {
        if !vcx.read(|cx| canvas.read(cx).engine().needs_tick()) {
            break;
        }
        vcx.executor().advance_clock(Duration::from_millis(16));
        assert!(vcx.update(|window, cx| window.simulate_next_frame(cx)) > 0);
    }
    assert!(!vcx.read(|cx| canvas.read(cx).is_viewport_moving()));
    assert_eq!(settled_events.borrow().len(), 2);
    assert_eq!(settled_events.borrow()[1].2, jellyflow::NodeLod::Compact);

    // 5. Wheel zoom burst debounces cleanly; unrelated hover does NOT fire settle early.
    let wheel = gpui::ScrollEvent {
        position: point(px(450.0), px(320.0)),
        delta: gpui::ScrollDelta::Lines(point(0.0, -3.0)),
        modifiers: Modifiers::default(),
        touch_phase: gpui::TouchPhase::Moved,
        source: gpui::ScrollSource::default(),
    };
    vcx.simulate_event(wheel.clone());
    vcx.refresh().unwrap();
    assert!(vcx.read(|cx| canvas.read(cx).is_viewport_moving()));
    assert!(observed_moving.get());
    assert_eq!(settled_events.borrow().len(), 2);

    vcx.executor().advance_clock(Duration::from_millis(60));
    vcx.simulate_mouse_move(point(px(460.0), px(325.0)), None, Modifiers::default());
    assert_eq!(
        settled_events.borrow().len(),
        2,
        "unrelated pointer move during wheel debounce must not settle early"
    );
    assert!(vcx.read(|cx| canvas.read(cx).is_viewport_moving()));

    // A second wheel tick resets the 150ms quiescence timer.
    vcx.simulate_event(wheel.clone());
    vcx.executor().advance_clock(Duration::from_millis(100));
    assert_eq!(settled_events.borrow().len(), 2);
    assert!(vcx.read(|cx| canvas.read(cx).is_viewport_moving()));

    // Advancing past the remaining 50ms fires ViewportSettled exactly once and clears moving state.
    vcx.executor().advance_clock(Duration::from_millis(60));
    vcx.run_until_parked();
    vcx.refresh().unwrap();
    assert_eq!(settled_events.borrow().len(), 3);
    assert!(!vcx.read(|cx| canvas.read(cx).is_viewport_moving()));
    assert!(!observed_moving.get());
    assert_eq!(
        settled_events.borrow()[2].0,
        vcx.read(|cx| canvas.read(cx).viewport())
    );

    // Both a new ID and a fresh instance of the same document cancel pending settlement.
    for reload in [true, false] {
        vcx.simulate_event(wheel.clone());
        assert!(vcx.read(|cx| canvas.read(cx).is_viewport_moving()));
        vcx.update(|_, cx| {
            store.update(cx, |s, cx| {
                if reload {
                    s.reload_graph(s.graph().clone()).unwrap();
                } else {
                    *s = GraphStore::new(Graph::new());
                }
                cx.notify();
            });
        });
        vcx.executor().advance_clock(Duration::from_millis(300));
        vcx.run_until_parked();
        assert_eq!(settled_events.borrow().len(), 3);
        assert!(!vcx.read(|cx| canvas.read(cx).is_viewport_moving()));
    }
}

#[gpui::test]
fn custom_layers_project_world_geometry_inside_the_canvas_clip(cx: &mut TestAppContext) {
    use jellyflow::{CanvasRect, CanvasSize, ViewSize};
    use jellyflow_gpui::{
        CanvasLayerPainter, CanvasPaintContext, CanvasPaintLayer, canvas_layer_painter,
    };

    let store = cx.new(|_| GraphStore::new(Graph::new()));
    let frames = Rc::new(RefCell::new(Vec::<CanvasPaintContext>::new()));
    let observed = frames.clone();
    let painter: CanvasLayerPainter<GraphStore> = canvas_layer_painter(move |_, ctx, window, _| {
        assert_eq!(window.content_mask().bounds, ctx.bounds);
        if ctx.layer == CanvasPaintLayer::AboveForeground {
            let rect = CanvasRect::new(CanvasPoint::new(13., 8.), CanvasSize::new(7., 9.));
            ctx.register_host_part(
                jellyflow::HostPartId(42),
                ctx.canvas_rect_to_window(rect).unwrap(),
            );
        }
        observed.borrow_mut().push(ctx.clone());
    });
    let canvas = cx.new(|cx| {
        let canvas = FlowCanvas::new("layers", store, node_renderer(|_, _, _, _| div()), cx)
            .with_layer_painter(painter);
        canvas
            .engine_mut()
            .set_viewport(ViewportTransform::new(CanvasPoint::new(-10., 5.), 2.).unwrap());
        canvas
    });
    let (_, mut vcx, _) = mount_with_side_pane(cx, canvas.clone());
    vcx.read(|cx| {
        let c = canvas.read(cx);
        assert!(c.pick_detail(point(px(10.), px(30.))).is_none());
        let detail = c.pick_detail(point(px(130.), px(30.))).unwrap();
        assert_eq!(
            detail.part,
            jellyflow::CanvasPart::Host(jellyflow::HostPartId(42))
        );
        assert_eq!(
            detail.bounds.unwrap().origin,
            jellyflow::ViewPoint::new(6., 26.)
        );
    });
    let painted = frames.take();
    assert!(!painted.is_empty());
    for pass in painted.chunks(3) {
        assert_eq!(
            pass.iter()
                .map(CanvasPaintContext::layer)
                .collect::<Vec<_>>(),
            [
                CanvasPaintLayer::BehindBackdrop,
                CanvasPaintLayer::AboveBackdrop,
                CanvasPaintLayer::AboveForeground,
            ]
        );
        for ctx in pass {
            assert_eq!(ctx.zoom(), 2.);
            assert_eq!(ctx.viewport_size, ViewSize::new(780., 640.));
            let visible = ctx.visible_canvas.unwrap();
            assert_eq!(visible.origin, CanvasPoint::new(10., -5.));
            assert_eq!(ctx.canvas_rect_to_window(visible), Some(ctx.bounds));
            let rect = CanvasRect::new(CanvasPoint::new(13., 8.), CanvasSize::new(7., 9.));
            let origin = point(px(126.), px(26.));
            assert_eq!(ctx.canvas_to_window(rect.origin), Some(origin));
            assert_eq!(
                ctx.canvas_rect_to_window(rect),
                Some(Bounds::new(origin, size(px(14.), px(18.))))
            );
            assert!(
                ctx.canvas_to_window(CanvasPoint::new(f32::NAN, 0.))
                    .is_none()
            );
            assert!(
                ctx.canvas_rect_to_window(CanvasRect::new(rect.origin, CanvasSize::default()))
                    .is_none()
            );
        }
    }
    vcx.update(|_, cx| canvas.update(cx, |c, cx| c.set_layer_painter(None, cx)));
    vcx.refresh().unwrap();
    assert!(frames.borrow().is_empty());
    assert!(!vcx.read(|cx| canvas.read(cx).engine().needs_tick()));
}

#[gpui::test]
fn measured_label_edges_pick_the_wire_away_from_its_path(cx: &mut TestAppContext) {
    use jellyflow::{EdgeLabelPlacement, HitTarget, ViewPoint, ViewSize};
    use jellyflow_gpui::edge_label_renderer;

    for custom in [false, true] {
        let mut graph = Graph::new();
        let a = graph.add_node(Node::new("a", CanvasPoint::new(60., 80.), ()));
        let b = graph.add_node(Node::new("b", CanvasPoint::new(530., 80.), ()));
        let edge = graph.add_edge(
            Edge::between_nodes(a, b)
                .with_label("A wide label with a detached anchor")
                .with_label_placement(EdgeLabelPlacement::CanvasPoint(CanvasPoint::new(
                    360., 360.,
                ))),
        );
        let store = cx.new(|_| GraphStore::new(graph));
        let canvas = cx.new(|cx| {
            let canvas = FlowCanvas::new(
                "label",
                store,
                node_renderer(|_, _, _, _| div().size_full()),
                cx,
            );
            if custom {
                canvas.with_edge_label_renderer(edge_label_renderer(|_, _, _, _| {
                    div().w(px(280.)).h(px(36.))
                }))
            } else {
                canvas
            }
        });
        let (_, mut vcx, _) = mount_with_side_pane(cx, canvas.clone());
        let click = vcx.read(|cx| {
            let c = canvas.read(cx);
            let engine = c.engine();
            let hits = engine.hit_plan().unwrap();
            let rect = hits.edge_label_bounds(edge).unwrap();
            assert_eq!(rect.center(), Some(ViewPoint::new(360., 360.)));
            if custom {
                assert_eq!(rect.size, ViewSize::new(280., 36.));
            }
            for x in [rect.origin.x + 1., rect.origin.x + rect.size.width - 1.] {
                for y in [rect.origin.y + 1., rect.origin.y + rect.size.height - 1.] {
                    assert_eq!(
                        hits.pick(engine.view(), c.source().read(cx), ViewPoint::new(x, y)),
                        HitTarget::Edge(edge)
                    );
                }
            }
            point(px(120. + rect.origin.x + 1.), px(360.))
        });
        vcx.simulate_click(click, Modifiers::default());
        assert!(vcx.read(|cx| canvas.read(cx).selection().edges.contains(&edge)));
    }
}

#[gpui::test]
fn edge_labels_flip_below_the_hit_radius_and_stack(cx: &mut TestAppContext) {
    use jellyflow::{
        CanvasPart, CanvasProfile, EdgeLabel, EdgeRoute, ViewPoint, ViewRect, ViewSize,
    };
    use jellyflow_gpui::edge_label_renderer;

    let mut graph: Graph = Graph::new();
    let [left, right] = [40., 500.].map(|x| {
        graph.add_node(
            Node::new("card", CanvasPoint::new(x, 4.), ()).with_sizing(NodeSizing::fixed(80., 20.)),
        )
    });
    let edge = graph.add_edge(
        Edge::between_nodes(left, right)
            .with_route(EdgeRoute::orthogonal())
            .with_label("first")
            .with_extra_label(EdgeLabel::new("second")),
    );
    let store = cx.new(|_| GraphStore::new(graph));
    let hit_radius = 36.;
    let measured = Rc::new(RefCell::new([None; 2]));
    let painted = measured.clone();
    let (_, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        let mut profile = CanvasProfile::default();
        profile.scene.handle_hit_radius_px = hit_radius;
        FlowCanvas::new(
            "label-clearance",
            store,
            node_renderer(|_, _, _, _| div().size_full()),
            cx,
        )
        .with_profile(profile)
        .with_edge_label_renderer(edge_label_renderer(move |_, label, _, _| {
            let painted = painted.clone();
            let item = label.item;
            gpui::canvas(
                |_, _, _| (),
                move |bounds, (), window, _| {
                    window.paint_quad(gpui::fill(bounds, hsla(0.4, 0.7, 0.5, 1.)));
                    painted.borrow_mut()[item.label_index] = Some((bounds, item));
                },
            )
            .w(px(60.))
            .h(px(20.))
        }))
    });
    vcx.update(|_, cx| canvas.update(cx, |c, cx| assert!(c.select_edge(Some(edge), cx))));
    vcx.refresh().unwrap();

    vcx.read(|cx| {
        let canvas = canvas.read(cx);
        let engine = canvas.engine();
        let mut previous_bottom = None;
        for (slot, label) in measured.borrow().iter().enumerate() {
            let (painted, item) = label.unwrap();
            assert!(item.has_bend_handle);
            assert_eq!(item.screen_pos.y, 14.);
            let bend = point(px(item.screen_pos.x), px(item.screen_pos.y));
            assert_eq!(
                canvas.pick_detail(bend).unwrap().part,
                CanvasPart::EdgeBendHandle { edge, waypoint: 0 }
            );
            let rect = engine.edge_label_bounds_at(edge, slot).unwrap();
            assert_eq!(
                rect,
                ViewRect::new(
                    ViewPoint::new(painted.origin.x.as_f32(), painted.origin.y.as_f32()),
                    ViewSize::new(painted.size.width.as_f32(), painted.size.height.as_f32()),
                )
            );
            assert!(rect.origin.y >= item.screen_pos.y + hit_radius + 1.);
            if let Some(bottom) = previous_bottom {
                assert!(rect.origin.y >= bottom + 4.);
            }
            previous_bottom = Some(rect.origin.y + rect.size.height);
            let top_of_label = point(px(rect.center().unwrap().x), px(rect.origin.y + 0.5));
            assert_eq!(
                canvas.pick_detail(top_of_label).unwrap().part,
                CanvasPart::EdgeLabel { edge, slot }
            );
        }
    });
}

#[gpui::test]
fn reveals_preserve_keyboard_focus_and_world_shift_settles_only_on_change(cx: &mut TestAppContext) {
    use jellyflow::{CanvasRect, CanvasSize, NodeLod};
    use jellyflow_gpui::{
        RevealOptions, RevealPlan, RevealRestore, RevealTarget, RevealZoomPolicy,
    };
    let mut graph = Graph::new();
    let parent =
        graph.add_node(Node::new("parent", CanvasPoint::new(80., 100.), ()).with_collapsed(true));
    let child = graph.add_node(
        Node::new("child", CanvasPoint::new(1700., 80.), ()).with_branch_parent(parent, 0),
    );
    let store = cx.new(|_| GraphStore::new(graph));
    let canvas = cx.new(|cx| {
        FlowCanvas::new(
            "reveal",
            store,
            node_renderer(|_, _, _, _| div().size_full()),
            cx,
        )
    });
    let (_, mut vcx, focus) = mount_with_side_pane(cx, canvas.clone());
    vcx.update(|window, cx| {
        window.focus(&focus, cx);
        canvas.update(cx, |c, cx| {
            let before = c.viewport();
            let opts = RevealOptions::default().with_zoom_policy(RevealZoomPolicy::Preserve);
            assert!(
                c.reveal_node(child, opts.with_allow_unfold(false), None, cx)
                    .is_none()
            );
            let plan: RevealPlan = c.reveal_node(child, opts, None, cx).unwrap();
            assert!(plan.moved);
            assert_eq!(plan.unfolded_ancestors, [parent]);
            assert_eq!(c.viewport(), plan.target_viewport);
            assert!(!c.engine().view().is_collapsed(parent));
            let restore: RevealRestore = plan.restore;
            c.restore_reveal(&restore, None, cx);
            assert!(c.engine().view().is_collapsed(parent));
            assert_eq!(c.viewport(), before);
            let target = RevealTarget::CanvasRect(CanvasRect::new(
                CanvasPoint::new(100., 100.),
                CanvasSize::new(50., 50.),
            ));
            assert!(!c.reveal_target(target, opts, None, cx).unwrap().moved);
            assert!(c.set_node_lod_override(parent, Some(NodeLod::Compact), cx));
            assert!(!c.set_node_lod_override(parent, Some(NodeLod::Compact), cx));
            assert_eq!(
                c.engine().view().node_lod_override(parent),
                Some(NodeLod::Compact)
            );
            c.clear_node_lod_overrides(cx);
            assert_eq!(c.engine().view().node_lod_override(parent), None);
        });
    });
    vcx.refresh().unwrap();
    let settled = Rc::new(Cell::new(0));
    vcx.update(|window, cx| {
        assert!(focus.is_focused(window));
        let events = settled.clone();
        cx.subscribe(&canvas, move |_, event, _| {
            if matches!(event, FlowCanvasEvent::ViewportSettled { .. }) {
                events.set(events.get() + 1);
            }
        })
        .detach();
        canvas.update(cx, |c, cx| {
            let before = c.viewport();
            let shift = CanvasPoint::new(15., -30.);
            c.compensate_world_shift(shift, cx);
            c.compensate_world_shift(CanvasPoint::default(), cx);
            assert_eq!(c.viewport().pan, before.pan - shift);
            assert!(!c.engine().needs_tick());
        });
    });
    assert_eq!(settled.get(), 1);
}

#[gpui::test]
fn marker_colors_override_shared_and_gradient_colors_per_end(cx: &mut TestAppContext) {
    use jellyflow::EdgeMarkerKind;
    use jellyflow_gpui::{EdgeStyle, edge_style_resolver};
    let mut graph = Graph::new();
    let a = graph.add_node(Node::new("a", CanvasPoint::new(40., 100.), ()));
    let b = graph.add_node(Node::new("b", CanvasPoint::new(600., 100.), ()));
    graph.add_edge(Edge::between_nodes(a, b));
    let store = cx.new(|_| GraphStore::new(graph));
    let source = gpui::hsla(0.05, 0.9, 0.5, 1.);
    let target = gpui::hsla(0.75, 0.9, 0.5, 1.);
    let common = gpui::hsla(0.35, 0.9, 0.5, 1.);
    let base = EdgeStyle::default()
        .with_gradient(source, target)
        .with_source_marker(EdgeMarkerKind::CircleOpen)
        .with_target_marker(EdgeMarkerKind::CircleOpen)
        .with_endpoint_backoff(14., 14.);
    assert_eq!(
        (base.source_marker_color, base.target_marker_color),
        (None, None)
    );
    let shared = base.with_marker_color(common);
    let custom = shared
        .with_source_marker_color(target)
        .with_target_marker_color(source);
    let (_, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new(
            "markers",
            store,
            node_renderer(|_: &Entity<GraphStore>, _, _, _| div().size_full()),
            cx,
        )
    });
    for (style, expected) in [
        (base, vec![source, target]),
        (shared, vec![common, common]),
        (custom, vec![target, source]),
        (
            custom
                .with_source_marker(EdgeMarkerKind::DiamondOpen)
                .with_target_marker(EdgeMarkerKind::Bar),
            vec![],
        ),
    ] {
        vcx.update(|_, cx| {
            canvas.update(cx, |c, cx| {
                c.set_edge_style_resolver(Some(edge_style_resolver(move |_, _, _| style)), cx);
            })
        });
        vcx.refresh().unwrap();
        vcx.update(|window, cx| {
            let bg = canvas.read(cx).appearance().theme.background;
            let mut rings: Vec<_> = window
                .painted_quads()
                .into_iter()
                .filter(|q| {
                    q.border_widths.top.as_f32() > 0.
                        && [source, target, common].contains(&q.border_color)
                })
                .collect();
            rings.sort_by(|a, b| {
                a.bounds
                    .origin
                    .x
                    .as_f32()
                    .total_cmp(&b.bounds.origin.x.as_f32())
            });
            // GPUI can split a rounded quad into several masked strips with identical bounds.
            rings.dedup_by_key(|ring| ring.bounds);
            assert_eq!(rings.len(), expected.len());
            for (ring, color) in rings.iter().zip(expected) {
                assert_eq!(ring.border_color, color);
                assert_eq!(ring.background, gpui::solid_background(bg));
                assert!(
                    (ring.corner_radii.top_left.as_f32() / window.scale_factor() - 3.8).abs()
                        < 0.01
                );
            }
        });
    }
    assert!(!vcx.read(|cx| canvas.read(cx).engine().needs_tick()));
}

mod wave2 {
    use super::*;
    use jellyflow::{
        CanvasProfile, CanvasRect, CanvasSize, EdgeMarkerKind, MiniMapProjection, PanInertia,
        ViewInsets, ViewPoint, ViewRect, ViewSize,
    };
    use jellyflow_gpui::{
        BackgroundVignette, CanvasBackground, CanvasChromeStyle, MiniMapNodeStyle, MiniMapStyle,
        StrokeCap, edge_label_renderer, minimap_style_resolver,
    };

    fn graph() -> (Graph, NodeId, NodeId) {
        let mut graph = Graph::new();
        let a = graph.add_node(
            Node::new("a", CanvasPoint::new(120.0, 140.0), ())
                .with_sizing(NodeSizing::fixed(160.0, 80.0)),
        );
        let b = graph.add_node(
            Node::new("b", CanvasPoint::new(600.0, 260.0), ())
                .with_sizing(NodeSizing::fixed(160.0, 80.0)),
        );
        graph.add_edge(Edge::between_nodes(a, b).with_label("link"));
        (graph, a, b)
    }
    fn close(a: ViewPoint, b: ViewPoint) {
        assert!(
            (a.x - b.x).abs() < 0.01 && (a.y - b.y).abs() < 0.01,
            "{a:?} vs {b:?}"
        );
    }

    #[gpui::test]
    fn minimap_custom_panel_paints_picks_and_freezes_in_window_coordinates(
        cx: &mut TestAppContext,
    ) {
        let store = cx.new(|_| GraphStore::new(graph().0));
        let size = ViewSize::new(200.0, 128.0);
        let rim = hsla(0.1, 0.8, 0.7, 1.0);
        let accent = hsla(0.3, 0.8, 0.7, 1.0);
        let style = MiniMapStyle::floating_light()
            .with_insets(ViewInsets::new(23.0, 31.0, 47.0, 59.0))
            .with_size(size)
            .with_min_viewport(ViewSize::new(300.0, 200.0))
            .with_top_rim(rim)
            .with_show_edges(false)
            .with_inner_padding_px(21.0);
        let canvas = cx.new(move |cx| {
            let mut profile = CanvasProfile::default();
            profile.scene.minimap_min_viewport = ViewSize::new(1000.0, 900.0);
            FlowCanvas::new(
                "panel",
                store,
                node_renderer(|_, _, _, _| div().size_full()),
                cx,
            )
            .with_profile(profile)
            .with_appearance(CanvasAppearance::default().with_minimap_style(style))
            .with_minimap_style_resolver(minimap_style_resolver(move |_, _, _| {
                MiniMapNodeStyle::default().with_accent_bar(accent)
            }))
        });
        let (_, mut vcx, _) = mount_with_side_pane(cx, canvas.clone());
        for (corner, x, y) in [
            (MiniMapPlacement::BottomRight, 549.0, 465.0),
            (MiniMapPlacement::TopRight, 549.0, 23.0),
            (MiniMapPlacement::BottomLeft, 59.0, 465.0),
            (MiniMapPlacement::TopLeft, 59.0, 23.0),
        ] {
            vcx.update(|_, cx| canvas.update(cx, |c, cx| c.set_minimap_placement(corner, cx)));
            vcx.refresh().unwrap();
            vcx.read(|cx| {
                let c = canvas.read(cx);
                assert_eq!(
                    c.minimap_bounds(),
                    Some(ViewRect::new(ViewPoint::new(x, y), size))
                );
                let engine = c.engine();
                let hits = engine.hit_plan().unwrap();
                assert_eq!(engine.minimap_panel_rect(), c.minimap_bounds());
                assert_eq!(hits.minimap_panel_rect(), c.minimap_bounds());
                assert_eq!(
                    hits.pick(
                        engine.view(),
                        c.source().read(cx),
                        ViewPoint::new(x + 1.0, y + 1.0)
                    ),
                    jellyflow::HitTarget::MiniMap
                );
                assert_eq!(
                    c.minimap_window_bounds().unwrap().origin,
                    point(px(x + 120.0), px(y))
                );
            });
        }
        vcx.update(|w, _| {
            let quads = w.painted_quads();
            for color in [rim, accent] {
                assert!(
                    quads
                        .iter()
                        .any(|q| q.background == gpui::solid_background(color)
                            && q.bounds.size.height.as_f32() <= 2.0 * w.scale_factor())
                );
            }
        });
        let projection = vcx.read(|cx| {
            let c = canvas.read(cx);
            let world = MiniMapProjection::world_bounds(
                c.source().read(cx),
                c.engine().view(),
                &c.current_presentation(cx),
                c.viewport_size(),
            )
            .unwrap();
            let expected =
                MiniMapProjection::build(world, c.minimap_bounds().unwrap(), 21.0).unwrap();
            let source = c.source().read(cx);
            let mut engine = c.engine_mut();
            let mount = engine.begin_frame(source, c.viewport_size());
            let frame = engine.finish_frame(source, mount, []);
            assert_eq!(frame.minimap_projection, Some(expected));
            expected
        });
        let first = point(px(184.0), px(64.0));
        vcx.simulate_mouse_down(first, MouseButton::Left, Modifiers::default());
        let check = |vcx: &VisualTestContext, p: Point<gpui::Pixels>| {
            vcx.read(|cx| {
                let c = canvas.read(cx);
                let expected = projection
                    .minimap_to_canvas(ViewPoint::new(p.x.as_f32() - 120.0, p.y.as_f32()));
                close(
                    c.viewport().screen_point_for_canvas(expected).unwrap(),
                    ViewPoint::new(390.0, 320.0),
                );
            })
        };
        check(&vcx, first);
        vcx.update(|_, cx| {
            canvas.update(cx, |c, cx| {
                c.set_minimap_placement(MiniMapPlacement::BottomRight, cx)
            })
        });
        vcx.refresh().unwrap();
        assert_eq!(
            vcx.read(|cx| canvas.read(cx).minimap_bounds()),
            Some(projection.panel_rect)
        );
        let last = point(px(325.0), px(98.0));
        vcx.simulate_mouse_move(last, Some(MouseButton::Left), Modifiers::default());
        check(&vcx, last);
        vcx.simulate_mouse_up(last, MouseButton::Left, Modifiers::default());
        check(&vcx, last);
        vcx.update(|_, cx| {
            canvas.update(cx, |c, cx| {
                c.update_appearance(|a| a.minimap_style.min_viewport = None, cx)
            })
        });
        vcx.refresh().unwrap();
        assert!(vcx.read(|cx| canvas.read(cx).minimap_window_bounds().is_none()));
    }

    #[gpui::test]
    fn minimap_masks_interior_and_hidden_removes_native_and_public_hits(cx: &mut TestAppContext) {
        let store = cx.new(|_| GraphStore::new(graph().0));
        let accent = hsla(0.27, 0.84, 0.51, 1.0);
        let (_, mut vcx, canvas) = mount_canvas(cx, move |cx| {
            let mut profile = CanvasProfile::default();
            profile.scene.minimap_margin_px = 17.0;
            profile.scene.minimap_insets = None;
            let style = MiniMapStyle::default()
                .with_inner_padding_px(0.0)
                .with_top_rim(hsla(0.12, 0.52, 0.4, 1.0));
            FlowCanvas::new(
                "mask",
                store,
                node_renderer(|_, _, _, _| div().size_full()),
                cx,
            )
            .with_profile(profile)
            .with_appearance(CanvasAppearance::default().with_minimap_style(style))
            .with_minimap_style_resolver(minimap_style_resolver(move |_, _, _| {
                MiniMapNodeStyle::default().with_accent_bar(accent)
            }))
        });
        let panel = vcx.read(|cx| canvas.read(cx).minimap_bounds().unwrap());
        assert_eq!(panel.origin.x + panel.size.width, 883.0);
        assert_eq!(panel.origin.y + panel.size.height, 623.0);
        vcx.update(|w, cx| {
            let c = canvas.read(cx);
            let theme = c.appearance().theme;
            let quads = w.painted_quads();
            let mask = c.minimap_window_bounds().unwrap().scale(w.scale_factor());
            for color in [accent, theme.minimap_node, theme.minimap_viewport_fill] {
                let mut matching = quads
                    .iter()
                    .filter(|q| q.background == gpui::solid_background(color))
                    .peekable();
                assert!(matching.peek().is_some());
                // GPUI can tighten the content mask further for rounded border strips.
                for q in matching {
                    assert_eq!(
                        q.content_mask.bounds.intersect(&mask),
                        q.content_mask.bounds
                    );
                    if color == accent {
                        assert_eq!(q.content_mask.bounds, mask);
                    }
                }
            }
            let rim = c.appearance().minimap_style.top_rim.unwrap();
            assert!(
                quads
                    .iter()
                    .any(|q| q.background == gpui::solid_background(rim)
                        && q.content_mask.bounds != mask)
            );
        });
        let old = panel.center().unwrap();
        for placement in [MiniMapPlacement::TopLeft, MiniMapPlacement::Hidden] {
            vcx.update(|_, cx| {
                canvas.update(cx, |c, cx| {
                    let mut profile = c.profile();
                    profile.scene.minimap_insets = Some(ViewInsets::new(19.0, 35.0, 24.0, 71.0));
                    c.set_profile(profile, cx);
                    c.set_minimap_placement(placement, cx);
                    assert_eq!(
                        c.minimap_bounds().map(|r| r.origin),
                        (placement == MiniMapPlacement::TopLeft)
                            .then_some(ViewPoint::new(71.0, 19.0))
                    );
                })
            });
            vcx.refresh().unwrap();
            vcx.read(|cx| {
                let c = canvas.read(cx);
                let engine = c.engine();
                let hits = engine.hit_plan().unwrap();
                assert_eq!(hits.minimap_panel_rect(), c.minimap_bounds());
                assert_eq!(engine.minimap_panel_rect(), c.minimap_bounds());
                for pos in [old, ViewPoint::new(80.0, 30.0)] {
                    assert_eq!(
                        hits.pick(engine.view(), c.source().read(cx), pos)
                            == jellyflow::HitTarget::MiniMap,
                        c.minimap_bounds().is_some_and(|r| r.contains_point(pos))
                    );
                }
            });
        }
        let before = vcx.read(|cx| canvas.read(cx).viewport());
        let p = point(px(old.x), px(old.y));
        vcx.simulate_mouse_down(p, MouseButton::Left, Modifiers::default());
        vcx.simulate_mouse_up(p, MouseButton::Left, Modifiers::default());
        assert_eq!(before, vcx.read(|cx| canvas.read(cx).viewport()));
    }

    #[gpui::test]
    fn reduce_motion_before_first_tick_reports_snap_then_settle_once(cx: &mut TestAppContext) {
        let store = cx.new(|_| GraphStore::new(graph().0));
        let (_, mut vcx, canvas) = mount_canvas(cx, move |cx| {
            let mut profile = CanvasProfile::default();
            profile.bindings.wheel_mode = jellyflow::WheelMode::Zoom;
            profile.camera.wheel_zoom_smoothing_secs = 0.3;
            FlowCanvas::new(
                "motion",
                store,
                node_renderer(|_, _, _, _| div().size_full()),
                cx,
            )
            .with_profile(profile)
        });
        let events = Rc::new(RefCell::new(Vec::new()));
        vcx.update(|_, cx| {
            let events = events.clone();
            cx.subscribe(&canvas, move |_, ev, _| match *ev {
                FlowCanvasEvent::Engine(CanvasEvent::ViewportChanged { viewport, origin }) => {
                    events.borrow_mut().push((viewport, Some(origin)))
                }
                FlowCanvasEvent::ViewportSettled { viewport, .. } => {
                    events.borrow_mut().push((viewport, None))
                }
                _ => {}
            })
            .detach();
        });
        for entry in ["render", "input", "navigate", "zoom"] {
            events.borrow_mut().clear();
            vcx.update(|_, cx| cx.set_reduce_motion(false));
            let origin = if entry == "input" {
                vcx.simulate_event(gpui::ScrollEvent {
                    position: point(px(450.0), px(320.0)),
                    delta: gpui::ScrollDelta::Lines(point(0.0, -3.0)),
                    modifiers: Modifiers::default(),
                    touch_phase: gpui::TouchPhase::Moved,
                    source: gpui::ScrollSource::default(),
                });
                jellyflow::ChangeOrigin::User
            } else {
                vcx.update(|w, cx| {
                    canvas.update(cx, |c, cx| {
                        c.zoom_by(1.2, Some(ViewportTransition::SPRING), w, cx)
                    })
                });
                jellyflow::ChangeOrigin::Programmatic
            };
            let dest = vcx.read(|cx| {
                let c = canvas.read(cx);
                assert!(c.engine().needs_tick(), "{entry}");
                assert_ne!(c.viewport(), c.engine().viewport_destination());
                c.engine().viewport_destination()
            });
            assert!(events.borrow().is_empty());
            vcx.update(|w, cx| {
                cx.set_reduce_motion(true);
                match entry {
                    "input" => {
                        w.simulate_next_frame(cx);
                    }
                    "navigate" => canvas.update(cx, |c, cx| c.navigate_forward(None, w, cx)),
                    "zoom" => canvas.update(cx, |c, cx| c.set_zoom(dest.zoom, None, w, cx)),
                    _ => {}
                }
            });
            vcx.refresh().unwrap();
            vcx.update(|w, cx| w.simulate_next_frame(cx));
            vcx.run_until_parked();
            assert_eq!(
                *events.borrow(),
                [(dest, Some(origin)), (dest, None)],
                "{entry}"
            );
            assert!(!vcx.read(|cx| canvas.read(cx).is_viewport_moving()));
        }
    }

    #[gpui::test]
    fn safe_camera_keeps_anchor_and_settles_once_after_spring_and_coast(cx: &mut TestAppContext) {
        let (graph, a, b) = graph();
        let store = cx.new(|_| GraphStore::new(graph));
        let (_, mut vcx, canvas) = mount_canvas(cx, move |cx| {
            let mut profile = CanvasProfile::default();
            profile.camera.pan_inertia = Some(PanInertia::crisp());
            FlowCanvas::new(
                "camera",
                store,
                node_renderer(|_, _, _, _| div().size_full()),
                cx,
            )
            .with_profile(profile)
        });
        let events = Rc::new(Cell::new(0));
        let safe = ViewInsets::new(80.0, 200.0, 40.0, 20.0);
        let center = ViewPoint::new(360.0, 340.0);
        let world = CanvasPoint::new(400.0, 250.0);
        let rect = CanvasRect::new(
            CanvasPoint::new(100.0, 100.0),
            CanvasSize::new(600.0, 300.0),
        );
        vcx.update(|w, cx| {
            cx.set_reduce_motion(false);
            let count = events.clone();
            cx.subscribe(&canvas, move |_, ev, _| {
                if matches!(ev, FlowCanvasEvent::ViewportSettled { .. }) {
                    count.set(count.get() + 1)
                }
            })
            .detach();
            canvas.update(cx, |c, cx| {
                c.set_safe_insets(safe, cx);
                assert_eq!(c.safe_insets(), safe);
                assert!(c.fit_bounds_with_insets(
                    rect,
                    safe,
                    Some(ViewportTransition::SPRING),
                    w,
                    cx
                ));
            });
        });
        let settle =
            |vcx: &mut VisualTestContext, count| {
                assert_eq!(events.get(), count - 1);
                assert!(vcx.read(|cx| canvas.read(cx).is_viewport_moving()));
                for _ in 0..150 {
                    if !vcx.read(|cx| canvas.read(cx).engine().needs_tick()) {
                        break;
                    }
                    assert_eq!(events.get(), count - 1);
                    vcx.executor().advance_clock(Duration::from_millis(16));
                    assert!(vcx.update(|w, cx| w.simulate_next_frame(cx)) > 0);
                }
                assert!(!vcx.read(|cx| canvas.read(cx).is_viewport_moving()
                    || canvas.read(cx).engine().needs_tick()));
                assert_eq!(events.get(), count);
                assert_eq!(vcx.update(|w, cx| w.simulate_next_frame(cx)), 0);
            };
        settle(&mut vcx, 1);
        vcx.update(|w, cx| {
            canvas.update(cx, |c, cx| {
                c.set_zoom(1.8, Some(ViewportTransition::SPRING), w, cx)
            })
        });
        vcx.executor().advance_clock(Duration::from_millis(48));
        vcx.update(|w, cx| w.simulate_next_frame(cx));
        close(
            vcx.read(|cx| {
                canvas
                    .read(cx)
                    .viewport()
                    .screen_point_for_canvas(world)
                    .unwrap()
            }),
            center,
        );
        settle(&mut vcx, 2);
        vcx.update(|w, cx| {
            canvas.update(cx, |c, cx| {
                close(c.viewport().screen_point_for_canvas(world).unwrap(), center);
                c.zoom_by(1.2, None, w, cx);
                close(c.viewport().screen_point_for_canvas(world).unwrap(), center);
                assert!(c.fit_bounds(rect, 10.0, None, w, cx));
                assert!(c.fit_view_with_insets(safe, None, w, cx));
                assert!(c.fit_nodes_with_insets(&[a, b], safe, None, w, cx));
                c.select_node(Some(a), cx);
                assert!(c.fit_selection_with_insets(safe, None, w, cx));
                close(
                    c.viewport()
                        .screen_point_for_canvas(CanvasPoint::new(200.0, 180.0))
                        .unwrap(),
                    center,
                );
                assert!(c.back_to_content_with_insets(safe, None, w, cx));
                assert!(c.center_on_with_insets(world, 1.0, safe, None, w, cx));
                close(c.viewport().screen_point_for_canvas(world).unwrap(), center);
            })
        });
        events.set(0);
        let pan = |x| point(px(x), px(450.0));
        vcx.simulate_mouse_down(pan(320.0), MouseButton::Middle, Modifiers::default());
        for x in [340.0, 360.0, 380.0, 400.0] {
            vcx.executor().advance_clock(Duration::from_millis(16));
            vcx.simulate_mouse_move(pan(x), Some(MouseButton::Middle), Modifiers::default());
        }
        vcx.simulate_mouse_up(pan(400.0), MouseButton::Middle, Modifiers::default());
        let released = vcx.read(|cx| canvas.read(cx).viewport());
        settle(&mut vcx, 1);
        assert!(vcx.read(|cx| canvas.read(cx).viewport().pan.x) > released.pan.x);
    }
    #[gpui::test]
    fn hud_occlusion_pauses_external_drag_and_safe_area_clamps_chrome(cx: &mut TestAppContext) {
        let (graph, a, _) = graph();
        let store = cx.new(|_| GraphStore::new(graph));
        let toolbar = Rc::new(Cell::new(None));
        let hover = Rc::new(Cell::new(None));
        let action = Rc::new(Cell::new(None));
        let probe = |cell: Rc<Cell<Option<Bounds<gpui::Pixels>>>>| {
            gpui::canvas(move |b, _, _| cell.set(Some(b)), |_, _, _, _| {})
                .w(px(100.0))
                .h(px(28.0))
        };
        let (_, mut vcx, canvas) = mount_canvas(cx, {
            let (toolbar, hover, action) = (toolbar.clone(), hover.clone(), action.clone());
            move |cx| {
                FlowCanvas::new(
                    "hud",
                    store,
                    node_renderer(|_, _, _, _| div().size_full()),
                    cx,
                )
                .with_spatial_preset()
                .with_selection_overlay_renderer(selection_overlay_renderer(move |_, _, _, _| {
                    probe(toolbar.clone())
                }))
                .with_node_hover_chrome_renderer(node_hover_chrome_renderer(move |_, _, _, _| {
                    probe(hover.clone())
                }))
                .with_edge_hover_action_renderer(edge_hover_action_renderer(move |_, _, _, _| {
                    probe(action.clone())
                }))
            }
        });
        let hud = ViewRect::new(ViewPoint::new(100.0, 110.0), ViewSize::new(200.0, 120.0));
        vcx.update(|_, cx| {
            canvas.update(cx, |c, cx| {
                c.set_occluders(vec![hud], cx);
                assert_eq!(c.occluders(), [hud]);
            })
        });
        let card = point(px(200.0), px(195.0));
        let before = vcx.read(|cx| canvas.read(cx).viewport());
        vcx.simulate_event(gpui::ScrollEvent {
            position: card,
            delta: gpui::ScrollDelta::Pixels(point(px(0.0), px(-100.0))),
            modifiers: Modifiers::default(),
            touch_phase: gpui::TouchPhase::Moved,
            source: gpui::ScrollSource::default(),
        });
        vcx.simulate_event(gpui::PinchEvent {
            position: card,
            delta: 0.5,
            modifiers: Modifiers::default(),
            phase: gpui::TouchPhase::Moved,
        });
        assert_eq!(vcx.read(|cx| canvas.read(cx).viewport()), before);
        vcx.simulate_click(card, Modifiers::default());
        assert!(vcx.read(|cx| canvas.read(cx).selection().nodes.is_empty()));
        vcx.update(|w, cx| {
            canvas.update(cx, |c, cx| {
                let other = point(px(680.0), px(300.0));
                assert!(
                    c.update_external_drag("text", other, Modifiers::default(), w, cx)
                        .is_some()
                );
                assert!(
                    c.update_external_drag("text", card, Modifiers::default(), w, cx)
                        .is_none()
                );
                assert!(c.drop_preview(cx).is_none());
                assert!(!c.engine().needs_tick());
                assert!(
                    c.update_external_drag("text", other, Modifiers::default(), w, cx)
                        .is_some()
                );
                assert!(
                    c.commit_external_drag(
                        ExternalDragPayload::new("text", "title").with_body("body"),
                        card,
                        Modifiers::default(),
                        w,
                        cx
                    )
                    .is_none()
                );
                c.set_occluders(vec![], cx);
                c.update_appearance(|appearance| appearance.overlay_margin_px = 0., cx);
                c.set_safe_insets(ViewInsets::new(150.0, 0.0, 100.0, 170.0), cx);
                c.select_node(Some(a), cx);
            })
        });
        vcx.refresh().unwrap();
        assert_eq!(toolbar.get().unwrap().origin, point(px(170.0), px(150.0)));
        vcx.simulate_mouse_move(card, None, Modifiers::default());
        vcx.refresh().unwrap();
        assert_eq!(hover.get().unwrap().origin, point(px(180.0), px(150.0)));
        vcx.update(|_, cx| {
            canvas.update(cx, |c, cx| {
                c.set_safe_insets(ViewInsets::new(260.0, 0.0, 0.0, 0.0), cx)
            })
        });
        vcx.refresh().unwrap();
        vcx.simulate_mouse_move(point(px(440.0), px(240.0)), None, Modifiers::default());
        vcx.refresh().unwrap();
        assert_eq!(action.get().unwrap().origin.y, px(260.0));
    }

    #[gpui::test]
    fn tapered_wires_paint_custom_caps_halo_markers_and_label_geometry(cx: &mut TestAppContext) {
        let store = cx.new(|_| GraphStore::new(graph().0));
        let marker = hsla(0.03, 0.9, 0.6, 1.0);
        let label_seen = Rc::new(Cell::new(false));
        let label = label_seen.clone();
        let style = EdgeStyle::default()
            .with_taper(8.0, 1.5)
            .with_gradient(hsla(0.6, 0.7, 0.5, 1.0), hsla(0.4, 0.7, 0.5, 1.0))
            .with_halo(jellyflow_gpui::EdgeHalo::new(hsla(0.5, 0.8, 0.6, 0.25)).with_width(4.0))
            .with_cap(StrokeCap::Round)
            .with_source_marker(EdgeMarkerKind::Circle)
            .with_target_marker(EdgeMarkerKind::Arrow)
            .with_marker_scale(1.5)
            .with_marker_color(marker)
            .with_endpoint_backoff(12.0, 16.0);
        let (_, mut vcx, canvas) = mount_canvas(cx, move |cx| {
            FlowCanvas::new(
                "wire",
                store,
                node_renderer(|_, _, _, _| div().size_full()),
                cx,
            )
            .with_edge_label_renderer(edge_label_renderer(move |_, ctx, _, _| {
                assert_eq!(ctx.tangent, ctx.item.tangent);
                assert_eq!(ctx.kind, ctx.item.kind);
                assert!(ctx.tangent.is_finite());
                label.set(true);
                div()
            }))
            .with_edge_style_resolver(edge_style_resolver(move |_, _, _| style))
        });
        assert!(label_seen.get());
        vcx.update(|w, _| {
            let quads = w.painted_quads();
            let circle = quads
                .iter()
                .find(|q| {
                    q.background == gpui::solid_background(marker)
                        && q.corner_radii.top_left.as_f32() > 0.0
                })
                .unwrap();
            // GPUI snaps bounds to device pixels but keeps the exact scaled corner radii.
            let width = 2.0 * circle.corner_radii.top_left.as_f32() / w.scale_factor();
            assert!((width - 11.4).abs() < 0.01);
            assert!(circle.bounds.origin.x.as_f32() / w.scale_factor() > 280.0);
        });
        for cap in [StrokeCap::Butt, StrokeCap::Square, StrokeCap::Round] {
            vcx.update(|_, cx| {
                canvas.update(cx, |c, cx| {
                    c.set_edge_style_resolver(
                        Some(edge_style_resolver(move |_, _, _| {
                            let mut next = style
                                .with_cap(cap)
                                .with_dashed(10.0, 8.0)
                                .without_halo()
                                .with_source_marker(EdgeMarkerKind::None);
                            next.gradient_end_color = None;
                            next
                        })),
                        cx,
                    )
                })
            });
            vcx.refresh().unwrap();
            assert!(vcx.update(|w, _| {
                w.painted_quads()
                    .iter()
                    .all(|q| q.background != gpui::solid_background(marker))
            }));
        }
        assert!(!vcx.read(|cx| canvas.read(cx).engine().needs_tick()));
    }

    #[gpui::test]
    fn background_and_connect_handles_follow_world_and_hover_state(cx: &mut TestAppContext) {
        let (graph, a, b) = graph();
        let store = cx.new(|_| GraphStore::new(graph));
        let major = hsla(0.9, 0.6, 0.6, 1.0);
        let theme = CanvasTheme::dark().with_grid_major(major);
        let vignette = BackgroundVignette::subtle_dark();
        let appearance = CanvasAppearance::default()
            .with_theme(theme)
            .with_background(
                CanvasBackground::dots(32.0, 1.0)
                    .with_major_every(4)
                    .with_vignette(vignette),
            )
            .with_chrome(
                CanvasChromeStyle::default()
                    .with_connect_handle_show_plus(true)
                    .with_handle_hover_scale(1.5),
            );
        let side = Rc::new(Cell::new(None));
        let target = Rc::new(Cell::new(false));
        let (_, mut vcx, canvas) = mount_canvas(cx, {
            let side = side.clone();
            let target = target.clone();
            move |cx| {
                let mut c = FlowCanvas::new(
                    "handles",
                    store,
                    node_renderer(move |_, ctx, _, _| {
                        if ctx.id() == a {
                            side.set(ctx.hovered_connect_side());
                        }
                        if ctx.id() == b {
                            target.set(ctx.is_connection_target());
                        }
                        div().size_full()
                    }),
                    cx,
                )
                .with_spatial_preset()
                .with_appearance(appearance);
                c.select_node(Some(a), cx);
                c
            }
        });
        vcx.update(|w, _| {
            let quads = w.painted_quads();
            let at = |x: f32, color| {
                quads.iter().any(|q| {
                    q.background == gpui::solid_background(color)
                        && (q.bounds.origin.x.as_f32() + q.bounds.size.width.as_f32() * 0.5
                            - x * w.scale_factor())
                        .abs()
                            < 0.01
                })
            };
            assert!(at(128.0, major) && at(32.0, theme.grid));
            let from = gpui::linear_color_stop(
                gpui::Hsla {
                    a: vignette.strength,
                    ..vignette.color
                },
                0.0,
            );
            let to = gpui::linear_color_stop(
                gpui::Hsla {
                    a: 0.0,
                    ..vignette.color
                },
                1.0,
            );
            for angle in [0.0, 90.0, 180.0, 270.0] {
                assert!(
                    !quads
                        .iter()
                        .any(|q| q.background == gpui::linear_gradient(angle, from, to)),
                    "vignette quads double-blend the corners"
                );
            }
        });
        let handle = point(px(296.0), px(180.0));
        vcx.simulate_mouse_move(handle, None, Modifiers::default());
        vcx.refresh().unwrap();
        assert_eq!(side.get(), Some(HandlePosition::Right));
        vcx.update(|w, _| {
            let quads = w.painted_quads();
            let centered: Vec<_> = quads
                .iter()
                .filter(|q| q.bounds.center() == handle.scale(w.scale_factor()))
                .collect();
            // A rounded quad can be split into multiple masked strips. Check both plus arms independently.
            for horizontal in [true, false] {
                assert!(centered.iter().any(|q| q.background
                    == gpui::solid_background(theme.handle_fill)
                    && if horizontal {
                        q.bounds.size.width > q.bounds.size.height
                    } else {
                        q.bounds.size.width < q.bounds.size.height
                    }));
            }
            assert!(
                centered
                    .iter()
                    .any(|q| q.bounds.size.width.as_f32() == 12.0 * w.scale_factor())
            );
        });
        vcx.simulate_mouse_down(handle, MouseButton::Left, Modifiers::default());
        let end = point(px(602.0), px(300.0));
        vcx.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::default());
        vcx.refresh().unwrap();
        assert!(target.get());
        vcx.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
        for bg in [
            CanvasBackground::lines(32.0, 1.0),
            CanvasBackground::cross(32.0, 3.0, 1.0),
            CanvasBackground::none(),
        ] {
            vcx.update(|w, cx| {
                canvas.update(cx, |c, cx| {
                    c.set_appearance(appearance.with_background(bg.with_major_every(3)), cx);
                    c.set_zoom(0.35, None, w, cx);
                })
            });
            vcx.refresh().unwrap();
        }
        assert!(!vcx.read(|cx| canvas.read(cx).engine().needs_tick()));
    }

    #[gpui::test]
    fn major_grid_lines_stay_world_aligned_across_octaves(cx: &mut TestAppContext) {
        let store = cx.new(|_| GraphStore::new(Graph::new()));
        let major = hsla(0.82, 0.55, 0.5, 1.0);
        let appearance = CanvasAppearance::default()
            .with_theme(CanvasTheme::light().with_grid_major(major))
            .with_minimap(MiniMapPlacement::Hidden)
            .with_background(CanvasBackground::lines(28.0, 1.0).with_major_every(4));
        let (_, mut vcx, canvas) = mount_canvas(cx, move |cx| {
            FlowCanvas::new(
                "grid",
                store,
                node_renderer(|_: &Entity<GraphStore>, _, _, _| div()),
                cx,
            )
            .with_appearance(appearance)
        });
        // A translated origin skips the first major mark. At 14 px the coarse octave
        // must be identical to the fine octave just below the threshold.
        for (zoom, alpha, spacing) in [
            (0.49999, 1.0, 28.0),
            (0.5, 1.0, 28.0),
            (0.50001, 1.0, 28.0),
            (0.75, 0.5, 21.0),
            (0.75, 0.5, 42.0),
        ] {
            vcx.update(|_, cx| {
                canvas.update(cx, |c, cx| {
                    c.engine_mut().set_viewport(
                        ViewportTransform::new(CanvasPoint::new(-18.0, 8.0), zoom).unwrap(),
                    );
                    cx.notify();
                })
            });
            vcx.refresh().unwrap();
            vcx.update(|w, _| {
                let expected = (spacing * 4.0 - 18.0 * zoom) * w.scale_factor();
                let color = gpui::solid_background(gpui::Hsla { a: alpha, ..major });
                assert!(
                    w.painted_quads().iter().any(|q| q.background == color
                        && (q.bounds.center().x.as_f32() - expected).abs() <= 0.6),
                    "missing major line at {expected} for zoom {zoom}"
                );
            });
        }
    }
}

#[gpui::test]
fn external_drop_has_one_commit_or_one_host_fallback(cx: &mut TestAppContext) {
    use jellyflow::{ApplyOutcome, CommitError, DropCommitOutcome, GraphChange};
    use jellyflow_gpui::ExternalDragPayload;
    let mut graph: Graph = Graph::new();
    let node = graph.add_node(Node::new("card", CanvasPoint::new(80., 80.), ()));
    let moved = CanvasPoint::new(250., 260.);
    let store = cx.new(|_| GraphStore::new(graph));
    let calls = Rc::new(RefCell::new(Vec::new()));
    let observed = calls.clone();
    let (_, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new(
            "atomic-drop",
            store,
            node_renderer(|_, _, _, _| div().size_full()),
            cx,
        )
        .with_mindmap_preset()
        .with_drop_handler(move |store, request| {
            let id = request.external_payload_id.unwrap();
            observed.borrow_mut().push(id.clone());
            match id.as_str() {
                "fallback" => DropCommitOutcome::Unhandled,
                "noop" => DropCommitOutcome::Noop,
                "reject" => DropCommitOutcome::Rejected(CommitError::ReadOnly),
                "commit" => {
                    let mut batch = request.default_batch;
                    assert_eq!(
                        batch.expected_geometry_rev,
                        Some(store.revisions().geometry)
                    );
                    batch
                        .changes
                        .push(GraphChange::MoveNodes(vec![(node, moved)]));
                    let ApplyOutcome::Applied(receipt) = store.apply_change_batch(&batch) else {
                        panic!("expected a committed move")
                    };
                    DropCommitOutcome::Committed {
                        receipt,
                        semantic_completed: true,
                    }
                }
                _ => unreachable!(),
            }
        })
    });
    let events = Rc::new(RefCell::new(Vec::new()));
    vcx.update(|_, cx| {
        let events = events.clone();
        cx.subscribe(&canvas, move |_, event, _| {
            events.borrow_mut().push(event.clone())
        })
        .detach();
    });
    let ids = ["commit", "fallback", "noop", "reject"];
    for id in ids {
        vcx.update(|window, cx| {
            canvas.update(cx, |c, cx| {
                let result = c.commit_external_drag(
                    ExternalDragPayload::new(id, "card").with_body("text"),
                    point(px(520.), px(230.)),
                    Modifiers::default(),
                    window,
                    cx,
                );
                assert_eq!(result.is_some(), id != "reject");
                assert_eq!(c.engine().view().doc_pos(node), Some(moved));
                assert_eq!(c.source().read(cx).graph().nodes[&node].pos, moved);
            })
        });
    }
    assert_eq!(calls.borrow().as_slice(), ids);
    let events = events.borrow();
    let fallbacks: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            FlowCanvasEvent::ExternalDrop { payload, .. } => Some(payload.id.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(fallbacks, ["fallback"]);
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, FlowCanvasEvent::GraphMutated))
            .count(),
        1
    );
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(
                e,
                FlowCanvasEvent::Engine(CanvasEvent::DropCommitted { .. })
            ))
            .count(),
        1
    );
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, FlowCanvasEvent::MutationRejected(CommitError::ReadOnly)))
            .count(),
        1
    );
}

#[gpui::test]
fn ghost_slot_borrows_dispatch_view_and_clears_on_escape(cx: &mut TestAppContext) {
    let mut graph: Graph = Graph::new();
    let card = |x, y| {
        Node::new("card", CanvasPoint::new(x, y), ()).with_sizing(NodeSizing::fixed(80., 40.))
    };
    let moving = graph.add_node(card(100., 100.));
    let target = graph.add_node(card(400., 200.));
    let store = cx.new(|_| GraphStore::new(graph));
    let ghost = CanvasPoint::new(560., 310.);
    let (handle, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new(
            "ghost-slot",
            store,
            node_renderer(|_, _, _, _| div().size_full()),
            cx,
        )
        .with_mindmap_preset()
        .with_drag_preview(move |store, view, preview, roots| {
            assert_eq!(roots, [moving]);
            assert_eq!(view.doc_pos(target), Some(store.graph().nodes[&target].pos));
            (preview.target_node == Some(target)).then(|| [(target, ghost)].into_iter().collect())
        })
    });
    vcx.simulate_mouse_down(
        point(px(140.), px(120.)),
        MouseButton::Left,
        Modifiers::default(),
    );
    vcx.simulate_mouse_move(
        point(px(440.), px(202.)),
        Some(MouseButton::Left),
        Modifiers::default(),
    );
    vcx.read(|cx| {
        let c = canvas.read(cx);
        assert_eq!(
            c.engine().view().drag_preview_overrides().get(&target),
            Some(&ghost)
        );
        assert_eq!(
            c.engine().drop_probe_pos(target),
            Some(CanvasPoint::new(400., 200.))
        );
    });
    vcx.dispatch_keystroke(handle, Keystroke::parse("escape").unwrap());
    vcx.read(|cx| {
        let c = canvas.read(cx);
        assert!(c.view_snapshot().drag_preview_overrides().is_empty());
        assert!(c.selection().nodes.contains(&moving));
    });
    vcx.dispatch_keystroke(handle, Keystroke::parse("escape").unwrap());
    assert!(vcx.read(|cx| canvas.read(cx).selection().is_empty()));
}

#[gpui::test]
fn summary_bracket_and_mixed_fork_use_independent_styles(cx: &mut TestAppContext) {
    use jellyflow::{
        BranchAttachment, BranchConnectorStyle, BranchSummary, CanvasProfile, EdgeMarkerKind,
        EdgeRoute, FloatingStrategy, NodeEmphasis,
    };
    use jellyflow_gpui::{EdgeStyle, EdgeStyleTarget, StrokeCap, edge_style_resolver};

    let mut graph: Graph = Graph::new();
    let card = |x, y| {
        Node::new("card", CanvasPoint::new(x, y), ()).with_sizing(NodeSizing::fixed(80., 40.))
    };
    let root = graph.add_node(card(100., 180.));
    let fork = graph.add_node(card(400., 100.).with_branch_parent(root, 0));
    let floating = graph.add_node(
        card(400., 260.)
            .with_branch_parent(root, 1)
            .with_branch_connector(BranchConnectorStyle::new().with_attachment(
                BranchAttachment::Floating(FloatingStrategy::RectIntersection),
            )),
    );
    let summary = graph
        .add_node(card(600., 180.).with_branch_summary(BranchSummary::new(root, [fork, floating])));
    let store = cx.new(|_| GraphStore::new(graph));
    let ink = gpui::hsla(0.8, 0.9, 0.5, 1.);
    let seen = Rc::new(RefCell::new(Vec::new()));
    let observed = seen.clone();
    let (_, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new(
            "mixed-fork",
            store,
            node_renderer(|_, _, _, _| div().size_full()),
            cx,
        )
        .with_profile(
            CanvasProfile::mindmap().with_derived_structural_connectors(EdgeRoute::fork_spine()),
        )
        .with_edge_style_resolver(edge_style_resolver(move |_, target, _| match *target {
            EdgeStyleTarget::SummaryBracket {
                summary_node,
                parent,
                branch_depth,
                root_branch,
                selected,
                hovered,
                emphasis,
            } => {
                assert_eq!((summary_node, parent), (summary, root));
                assert_eq!((branch_depth, root_branch), (1, Some(summary)));
                assert_eq!(emphasis, NodeEmphasis::Normal);
                observed.borrow_mut().push((selected, hovered));
                EdgeStyle::default()
                    .with_color(ink)
                    .with_width(3.)
                    .with_dashed(8., 4.)
                    .with_cap(StrokeCap::Square)
                    .with_halo(jellyflow_gpui::EdgeHalo::new(ink).with_width(2.))
                    .with_target_marker(EdgeMarkerKind::Circle)
            }
            EdgeStyleTarget::Edge { target, .. } if target == fork => EdgeStyle::default()
                .with_color(gpui::hsla(0.3, 0.8, 0.5, 1.))
                .with_width(5.),
            EdgeStyleTarget::Edge { target, .. } if target == floating => EdgeStyle::default()
                .with_color(gpui::hsla(0.6, 0.8, 0.5, 1.))
                .with_width(2.),
            _ => panic!("unexpected target {target:?}"),
        }))
    });
    assert_eq!(seen.borrow().last(), Some(&(false, false)));
    vcx.read(|cx| {
        let c = canvas.read(cx);
        let plan = c.view_snapshot().build_edge_paint_plan(
            c.source().read(cx),
            c.viewport_size(),
            &c.current_presentation(cx),
        );
        assert_eq!(plan.fork_trunks.len(), 2);
        assert_eq!(plan.resting_edges.len(), 2);
        for item in &plan.resting_edges {
            assert_eq!(item.source_side, plan.fork_trunks[0].side);
            assert_eq!(item.has_fork_trunk, item.target == fork);
        }
    });
    // GPUI can split the circular marker into several quads with the same bounds.
    vcx.update(|window, _| {
        let quads = window.painted_quads();
        let marker = quads
            .iter()
            .find(|q| {
                q.background == gpui::solid_background(ink) && q.corner_radii.top_left.as_f32() > 0.
            })
            .expect("painted bracket endpoint");
        let center = marker.bounds.center();
        let scale = window.scale_factor();
        // Circle target marker (radius 3.8 at zoom 1.0) sits tangentially inset along the
        // brace tip arriving from spine x=552 to rim x=504 (center x = 504 + 3.8 = 507.8).
        assert!((center.x.as_f32() / scale - 507.8).abs() < 1.);
        assert!((center.y.as_f32() / scale - 300.).abs() < 1.);
    });
    let pos = point(px(630.), px(200.));
    vcx.simulate_mouse_move(pos, None, Modifiers::default());
    vcx.refresh().unwrap();
    assert_eq!(seen.borrow().last(), Some(&(false, true)));
    vcx.simulate_click(pos, Modifiers::default());
    vcx.refresh().unwrap();
    assert!(seen.borrow().last().unwrap().0);
}

#[gpui::test]
fn derived_fork_styles_and_hits_need_no_authored_edge(cx: &mut TestAppContext) {
    use jellyflow::{CanvasProfile, EdgeRoute, ViewEdgeId};
    use jellyflow_gpui::{
        EdgeStyle, EdgeStyleTarget, edge_hover_action_renderer, edge_style_resolver,
    };
    let mut graph: Graph = Graph::new();
    let card = |x, y| {
        Node::new("card", CanvasPoint::new(x, y), ()).with_sizing(NodeSizing::fixed(80., 40.))
    };
    let root = graph.add_node(card(100., 180.));
    let a = graph.add_node(card(400., 180.).with_branch_parent(root, 1));
    let b = graph.add_node(card(400., 300.).with_branch_parent(root, 2));
    let leaf = graph.add_node(card(650., 130.).with_branch_parent(a, 1));
    let store = cx.new(|_| GraphStore::new(graph));
    let red = gpui::hsla(0.01, 0.82, 0.54, 1.);
    let blue = gpui::hsla(0.58, 0.82, 0.54, 1.);
    let seen = Rc::new(RefCell::new(std::collections::BTreeSet::new()));
    let observed = seen.clone();
    let (_, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new(
            "derived-fork",
            store,
            node_renderer(|_, _, _, _| div().size_full().bg(gpui::rgb(0x36445b)).rounded_md()),
            cx,
        )
        .with_profile(
            CanvasProfile::mindmap().with_derived_structural_connectors(EdgeRoute::fork_spine()),
        )
        .with_context_menu(true)
        .with_edge_hover_action_renderer(edge_hover_action_renderer(|_, _, _, _| -> gpui::Div {
            panic!("derived branch has no authored action")
        }))
        .with_edge_style_resolver(edge_style_resolver(move |_, target, _| {
            assert!(target.is_derived_structural());
            assert_eq!(target.authored_edge(), None);
            let EdgeStyleTarget::Edge {
                view_edge,
                source,
                target,
                effective_source,
                effective_target,
                branch_depth,
                root_branch,
                ..
            } = *target
            else {
                unreachable!()
            };
            assert_eq!(view_edge, ViewEdgeId::Structural(target));
            assert_eq!((source, target), (effective_source, effective_target));
            observed
                .borrow_mut()
                .insert((source, target, branch_depth, root_branch));
            EdgeStyle::default()
                .with_color(if root_branch == Some(a) { red } else { blue })
                .with_width(6. / f32::from(branch_depth))
        }))
    });
    assert_eq!(
        *seen.borrow(),
        [
            (root, a, 1, Some(a)),
            (root, b, 1, Some(b)),
            (a, leaf, 2, Some(a))
        ]
        .into_iter()
        .collect()
    );
    vcx.read(|cx| {
        let c = canvas.read(cx);
        let plan = c.view_snapshot().build_edge_paint_plan(
            c.source().read(cx),
            c.viewport_size(),
            &c.current_presentation(cx),
        );
        // Each parent emits its horizontal stem plus vertical spine segment as deduplicated trunks.
        assert_eq!(plan.fork_trunks.len(), 4);
        for parent in [root, a] {
            assert_eq!(
                plan.fork_trunks
                    .iter()
                    .filter(|t| t.parent == parent)
                    .count(),
                2
            );
        }
    });
    let pos = point(px(300.), px(200.));
    vcx.simulate_mouse_move(pos, None, Modifiers::default());
    vcx.refresh().unwrap();
    vcx.simulate_click(pos, Modifiers::default());
    let selection = vcx.read(|cx| canvas.read(cx).selection());
    assert!(selection.structural_branches.contains(&a));
    assert!(selection.edges.is_empty());
    let menu = Rc::new(std::cell::Cell::new(None));
    vcx.update(|_, cx| {
        let menu = menu.clone();
        cx.subscribe(&canvas, move |_, event, _| {
            if let FlowCanvasEvent::ContextMenu(request) = event {
                menu.set(Some(request.target));
            }
        })
        .detach();
    });
    vcx.simulate_mouse_down(pos, MouseButton::Right, Modifiers::default());
    vcx.simulate_mouse_up(pos, MouseButton::Right, Modifiers::default());
    assert_eq!(menu.get(), Some(jellyflow::HitTarget::StructuralBranch(a)));
}

#[gpui::test]
fn default_drop_chrome_rotates_sibling_caps_and_marks_detach(cx: &mut TestAppContext) {
    use jellyflow::{BranchLayoutMode, CanvasProfile, DropIntent};
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(Node::new("root", CanvasPoint::new(80., 140.), ()));
    graph.add_node(
        Node::new("child", CanvasPoint::new(400., 200.), ())
            .with_sizing(NodeSizing::fixed(100., 60.))
            .with_branch_parent(root, 1),
    );
    let store = cx.new(|_| GraphStore::new(graph));
    let (_, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new(
            "drop-chrome",
            store,
            node_renderer(|_, _, _, _| div().size_full()),
            cx,
        )
    });
    let color = vcx.read(|cx| canvas.read(cx).appearance().theme.drop_insert);
    for mode in [
        BranchLayoutMode::TopDown,
        BranchLayoutMode::BottomUp,
        BranchLayoutMode::Right,
        BranchLayoutMode::Left,
        BranchLayoutMode::Bilateral,
    ] {
        let vertical = matches!(mode, BranchLayoutMode::TopDown | BranchLayoutMode::BottomUp);
        let pos = if vertical {
            point(px(402.), px(230.))
        } else {
            point(px(450.), px(202.))
        };
        let endpoints = vcx.update(|w, cx| {
            canvas.update(cx, |c, cx| {
                let mut profile = CanvasProfile::mindmap();
                profile.drop.orientation = mode;
                profile.drop.enable_detach_zone = true;
                c.set_profile(profile, cx);
                let preview = c
                    .update_external_drag("card", pos, Modifiers::default(), w, cx)
                    .unwrap();
                let DropIntent::InsertSibling {
                    indicator_start,
                    indicator_end,
                    ..
                } = preview.intent
                else {
                    panic!("expected sibling insertion for {mode:?}");
                };
                [indicator_start, indicator_end]
                    .map(|p| c.viewport().screen_point_for_canvas(p).unwrap())
            })
        });
        assert_eq!(endpoints[0].x == endpoints[1].x, vertical);
        assert_eq!(endpoints[0].y == endpoints[1].y, !vertical);
        vcx.refresh().unwrap();
        vcx.update(|w, _| {
            let scale = w.scale_factor();
            let quads = w.painted_quads();
            for p in endpoints {
                assert!(
                    quads.iter().any(|q| {
                        let center = q.bounds.center();
                        q.background.as_solid() == Some(color)
                            && (center.x.as_f32() - p.x * scale).abs() < 0.6
                            && (center.y.as_f32() - p.y * scale).abs() < 0.6
                    }),
                    "missing {mode:?} cap at {p:?}"
                );
            }
        });
        vcx.update(|w, cx| canvas.update(cx, |c, cx| c.cancel_external_drag(w, cx)));
    }
    vcx.simulate_mouse_down(
        point(px(450.), px(230.)),
        MouseButton::Left,
        Modifiers::default(),
    );
    vcx.simulate_mouse_move(
        point(px(640.), px(390.)),
        Some(MouseButton::Left),
        Modifiers::default(),
    );
    vcx.refresh().unwrap();
    vcx.update(|w, cx| {
        assert!(matches!(
            canvas.read(cx).drop_preview(cx).unwrap().intent,
            DropIntent::DetachBranch { .. }
        ));
        assert!(
            w.painted_quads()
                .iter()
                .any(|q| q.border_color == color && q.border_style == gpui::BorderStyle::Dashed)
        );
    });
}

mod measured_canvas {
    mod retained;

    use super::mount_canvas as open_canvas;
    use super::*;
    use jellyflow_gpui::{
        CanvasPaintLayer, NodeAdornment, TextSelectionHost, canvas_layer_painter,
        edge_label_renderer, node_adornment_renderer,
    };
    fn command(key: &str) -> Keystroke {
        secondary_keystroke(key, false)
    }
    use jellyflow_gpui::{CanvasPart, HostPartId, RevealOutcome};

    fn observe_events(
        vcx: &mut VisualTestContext,
        canvas: &Entity<FlowCanvas<GraphStore>>,
    ) -> Rc<RefCell<Vec<FlowCanvasEvent>>> {
        let events = Rc::new(RefCell::new(Vec::new()));
        vcx.update(|_, cx| {
            let events = events.clone();
            cx.subscribe(canvas, move |_, event: &FlowCanvasEvent, _| {
                events.borrow_mut().push(event.clone())
            })
            .detach();
        });
        events
    }

    #[gpui::test]
    fn label_clicks_and_menus_preserve_the_measured_slot(cx: &mut TestAppContext) {
        use jellyflow::{EdgeLabel, EdgeLabelPlacement};
        let mut graph: Graph = Graph::new();
        let a = graph.add_node(Node::new("a", CanvasPoint::new(20., 100.), ()));
        let b = graph.add_node(Node::new("b", CanvasPoint::new(640., 100.), ()));
        let anchor = |x| EdgeLabelPlacement::canvas_point(CanvasPoint::new(x, 240.));
        let edge = graph.add_edge(
            Edge::between_nodes(a, b)
                .with_label("first")
                .with_label_placement(anchor(280.))
                .with_extra_label(EdgeLabel::new("second").with_placement(anchor(480.))),
        );
        let source = cx.new(|_| GraphStore::new(graph));
        let (_, mut vcx, canvas) = open_canvas(cx, move |cx| {
            FlowCanvas::new(
                "label-slots",
                source,
                node_renderer(|_, _, _, _| div().size_full()),
                cx,
            )
            .with_context_menu(true)
            .with_edge_label_renderer(edge_label_renderer(|_, _, _, _| {
                div().w(px(60.)).h(px(24.))
            }))
        });
        let events = observe_events(&mut vcx, &canvas);
        for (slot, x) in [300., 500.].into_iter().enumerate() {
            let pos = point(px(x), px(240.));
            let part = CanvasPart::EdgeLabel { edge, slot };
            vcx.simulate_mouse_move(pos, None, Modifiers::default());
            vcx.refresh().unwrap();
            vcx.read(|cx| {
                let c = canvas.read(cx);
                assert_eq!(c.hovered_part(), Some(part));
                let hit = c.pick_detail(pos).unwrap();
                assert_eq!(hit.part, part);
                assert_eq!(hit.bounds.unwrap().size.width, 60.);
            });
            events.borrow_mut().clear();
            let mods = Modifiers {
                shift: true,
                ..Default::default()
            };
            for _ in 0..2 {
                vcx.simulate_click(pos, mods);
                vcx.refresh().unwrap();
            }
            vcx.simulate_mouse_down(pos, MouseButton::Right, Modifiers::default());
            vcx.simulate_mouse_up(pos, MouseButton::Right, Modifiers::default());
            let events = events.borrow();
            let clicks: Vec<_> = events
                .iter()
                .filter_map(|event| match event {
                    FlowCanvasEvent::EdgeLabelClicked {
                        edge,
                        slot,
                        canvas_pos,
                        modifiers,
                    } => Some((*edge, *slot, *canvas_pos, modifiers.shift)),
                    _ => None,
                })
                .collect();
            assert_eq!(clicks, [(edge, slot, CanvasPoint::new(x, 240.), true); 2]);
            assert!(events.iter().any(|e| matches!(
                e,
                FlowCanvasEvent::EdgeLabelDoubleClicked { edge: id, slot: index, .. }
                    if *id == edge && *index == slot
            )));
            assert!(events.iter().any(|e| matches!(
                e,
                FlowCanvasEvent::ContextMenu(request)
                    if request.part == part && request.target == jellyflow::HitTarget::Edge(edge)
            )));
        }
    }

    #[gpui::test]
    fn host_parts_share_frame_order_and_survive_press_redraw(cx: &mut TestAppContext) {
        let mut graph: Graph = Graph::new();
        let node = graph.add_node(
            Node::new("card", CanvasPoint::new(100., 100.), ())
                .with_sizing(NodeSizing::fixed(200., 100.)),
        );
        let source = cx.new(|_| GraphStore::new(graph));
        let (_, mut vcx, canvas) = open_canvas(cx, move |cx| {
            FlowCanvas::new(
                "host-parts",
                source,
                node_renderer(|_, _, _, _| div().size_full()),
                cx,
            )
            .with_layer_painter(canvas_layer_painter(|_, ctx, _, _| {
                let (id, x) = match ctx.layer {
                    CanvasPaintLayer::AboveBackdrop => (HostPartId(10), 50.),
                    CanvasPaintLayer::AboveForeground => (HostPartId(20), 200.),
                    _ => return,
                };
                let rect = gpui::Bounds::new(
                    ctx.bounds.origin + point(px(x), px(120.)),
                    size(px(250.), px(60.)),
                );
                ctx.register_host_part(id, rect);
            }))
        });
        let events = observe_events(&mut vcx, &canvas);
        let at = |x| point(px(x), px(150.));
        assert_eq!(
            vcx.read(|cx| canvas.read(cx).pick_detail(at(150.)).unwrap().part),
            CanvasPart::Node(node)
        );
        for (x, id) in [(75., HostPartId(10)), (250., HostPartId(20))] {
            let pos = at(x);
            vcx.simulate_mouse_move(pos, None, Modifiers::default());
            vcx.refresh().unwrap();
            vcx.read(|cx| {
                let c = canvas.read(cx);
                assert_eq!(c.hovered_part(), Some(CanvasPart::Host(id)));
                assert_eq!(c.pick_detail(pos).unwrap().part, CanvasPart::Host(id));
            });
            events.borrow_mut().clear();
            for _ in 0..2 {
                vcx.simulate_mouse_down(pos, MouseButton::Left, Modifiers::default());
                vcx.refresh().unwrap();
                vcx.simulate_mouse_up(pos, MouseButton::Left, Modifiers::default());
                vcx.refresh().unwrap();
            }
            let events = events.borrow();
            let clicks = events.iter().filter(|e| {
                matches!(
                    e,
                    FlowCanvasEvent::HostPartClicked { part, canvas_pos, .. }
                        if *part == id && *canvas_pos == CanvasPoint::new(x, 150.)
                )
            });
            assert_eq!(clicks.count(), 2);
            assert!(events.iter().any(|e| matches!(
                e, FlowCanvasEvent::HostPartDoubleClicked { part, .. } if *part == id
            )));
        }
        vcx.update(|_, cx| canvas.update(cx, |c, cx| c.set_layer_painter(None, cx)));
        vcx.refresh().unwrap();
        vcx.read(|cx| {
            let c = canvas.read(cx);
            assert_eq!(
                c.pick_detail(at(250.)).unwrap().part,
                CanvasPart::Node(node)
            );
            assert_ne!(c.hovered_part(), Some(CanvasPart::Host(HostPartId(20))));
        });
    }

    #[gpui::test]
    fn wheel_sources_keep_the_start_owner_until_end_or_blur(cx: &mut TestAppContext) {
        use gpui::{
            ScrollDelta, ScrollEvent,
            TouchPhase::{Ended, Moved, Started},
        };
        use jellyflow::{ViewPoint, ViewRect, ViewSize};
        let source: Entity<GraphStore> = cx.new(|_| GraphStore::new(Graph::new()));
        let (_, mut vcx, canvas) = open_canvas(cx, move |cx| {
            let mut profile = jellyflow::CanvasProfile::default();
            profile.camera.wheel_zoom_smoothing_secs = 0.;
            FlowCanvas::new("wheel", source, node_renderer(|_, _, _, _| div()), cx)
                .with_profile(profile)
        });
        vcx.update(|window, _| window.activate_window());
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            window.focus(&canvas.read(cx).focus_handle(cx), cx);
            canvas.update(cx, |c, cx| {
                c.set_occluders(
                    vec![ViewRect::new(
                        ViewPoint::default(),
                        ViewSize::new(160., 400.),
                    )],
                    cx,
                )
            });
        });
        vcx.refresh().unwrap();
        let panel = point(px(60.), px(150.));
        let free = point(px(300.), px(150.));
        let wheel = |position, touch_phase, delta| ScrollEvent {
            position,
            touch_phase,
            delta,
            modifiers: Modifiers::default(),
            source: gpui::ScrollSource::default(),
        };
        let pixels = |y| ScrollDelta::Pixels(point(px(0.), px(y)));
        let viewport = |vcx: &VisualTestContext| vcx.read(|cx| canvas.read(cx).viewport());
        let initial = viewport(&vcx);
        vcx.simulate_event(wheel(panel, Started, pixels(0.)));
        vcx.simulate_event(wheel(free, Moved, pixels(10.)));
        assert_eq!(viewport(&vcx), initial);
        vcx.simulate_event(wheel(free, Ended, pixels(0.)));
        vcx.simulate_event(wheel(free, Started, pixels(10.)));
        vcx.simulate_event(wheel(panel, Moved, pixels(15.)));
        assert_eq!(viewport(&vcx).pan.y, 25.);
        assert_eq!(viewport(&vcx).zoom, initial.zoom);
        vcx.simulate_event(wheel(panel, Ended, pixels(0.)));
        vcx.simulate_event(wheel(panel, Moved, pixels(10.)));
        assert_eq!(viewport(&vcx).pan.y, 25.);
        vcx.update(|window, cx| window.blur(cx));
        vcx.refresh().unwrap();
        vcx.simulate_event(wheel(free, Moved, ScrollDelta::Lines(point(0., 1.))));
        assert!(viewport(&vcx).zoom > initial.zoom);

        let zoomed = viewport(&vcx);
        vcx.deactivate_window();
        vcx.simulate_event(wheel(panel, Moved, pixels(10.)));
        assert_eq!(viewport(&vcx), zoomed);
    }

    #[gpui::test]
    fn child_wheel_and_pinch_blocks_are_independent(cx: &mut TestAppContext) {
        use gpui::{PinchEvent, ScrollDelta, ScrollEvent, TouchPhase};
        let mut graph: Graph = Graph::new();
        let first = graph.add_node(
            Node::new("first", CanvasPoint::new(80., 100.), ())
                .with_sizing(NodeSizing::fixed(160., 80.)),
        );
        graph.add_node(
            Node::new("second", CanvasPoint::new(350., 100.), ())
                .with_sizing(NodeSizing::fixed(160., 80.)),
        );
        let source = cx.new(|_| GraphStore::new(graph));
        let (_, mut vcx, canvas) = open_canvas(cx, move |cx| {
            FlowCanvas::new(
                "child-axes",
                source,
                node_renderer(move |_, ctx, _, _| {
                    let body = div().w(px(160.)).h(px(80.));
                    if ctx.id() == first {
                        ctx.nowheel(body)
                    } else {
                        ctx.nopinch(body)
                    }
                }),
                cx,
            )
        });
        let a = point(px(150.), px(140.));
        let b = point(px(420.), px(140.));
        let wheel = |position, touch_phase| ScrollEvent {
            position,
            touch_phase,
            delta: ScrollDelta::Pixels(point(px(0.), px(5.))),
            modifiers: Modifiers::default(),
            source: gpui::ScrollSource::default(),
        };
        let pinch = |position, phase| PinchEvent {
            position,
            phase,
            delta: 0.1,
            modifiers: Modifiers::default(),
        };
        vcx.simulate_event(wheel(a, TouchPhase::Started));
        vcx.simulate_event(wheel(b, TouchPhase::Moved));
        vcx.simulate_event(wheel(b, TouchPhase::Ended));
        assert_eq!(vcx.read(|cx| canvas.read(cx).viewport().pan.y), 0.);
        vcx.simulate_event(wheel(b, TouchPhase::Started));
        vcx.simulate_event(wheel(a, TouchPhase::Ended));
        assert_eq!(vcx.read(|cx| canvas.read(cx).viewport().pan.y), 10.);
        vcx.simulate_event(pinch(b, TouchPhase::Started));
        vcx.simulate_event(pinch(a, TouchPhase::Ended));
        assert_eq!(vcx.read(|cx| canvas.read(cx).viewport().zoom), 1.);
        vcx.simulate_event(pinch(a, TouchPhase::Started));
        vcx.simulate_event(pinch(b, TouchPhase::Ended));
        assert!((vcx.read(|cx| canvas.read(cx).viewport().zoom) - 1.21).abs() < 0.001);
    }

    #[gpui::test]
    fn checked_reveal_rejects_a_stale_camera_without_moving_it(cx: &mut TestAppContext) {
        let mut graph: Graph = Graph::new();
        let node = graph.add_node(
            Node::new("distant", CanvasPoint::new(1600., 120.), ())
                .with_sizing(NodeSizing::fixed(140., 60.)),
        );
        let source = cx.new(|_| GraphStore::new(graph));
        let (_, mut vcx, canvas) = open_canvas(cx, move |cx| {
            FlowCanvas::new(
                "checked-reveal",
                source,
                node_renderer(|_, _, _, _| div()),
                cx,
            )
        });
        vcx.update(|window, cx| {
            canvas.update(cx, |c, cx| {
                let target = jellyflow::RevealTarget::Node(node);
                let plan = c.plan_reveal(target, Default::default(), cx).unwrap();
                c.set_zoom(1.2, None, window, cx);
                let before = c.viewport();
                assert_eq!(
                    c.apply_reveal_checked(&plan, None, cx),
                    RevealOutcome::Stale
                );
                assert_eq!(c.viewport(), before);
                let fresh = c.plan_reveal(target, Default::default(), cx).unwrap();
                assert_eq!(
                    c.apply_reveal_checked(&fresh, None, cx),
                    RevealOutcome::Revealed
                );
                assert_eq!(c.viewport(), fresh.target_viewport);
            })
        });
    }

    #[gpui::test]
    fn measured_labels_and_knockout_share_the_final_frame(cx: &mut TestAppContext) {
        use jellyflow::{EdgeLabel, EdgeLabelPlacement, ViewPoint};
        for bad in [-1., f32::NAN, f32::INFINITY] {
            assert_eq!(
                EdgeStyle::default()
                    .with_label_knockout(bad)
                    .label_knockout_padding_px,
                None
            );
        }
        let mut graph: Graph = Graph::new();
        let a = graph.add_node(
            Node::new("a", CanvasPoint::new(40., 100.), ())
                .with_sizing(NodeSizing::fixed(100., 60.)),
        );
        let b = graph.add_node(
            Node::new("b", CanvasPoint::new(600., 100.), ())
                .with_sizing(NodeSizing::fixed(100., 60.)),
        );
        let anchor = |x| EdgeLabelPlacement::canvas_point(CanvasPoint::new(x, 130.));
        let edge = graph.add_edge(
            Edge::between_nodes(a, b)
                .with_label("first")
                .with_label_placement(anchor(230.))
                .with_extra_label(EdgeLabel::new("second").with_placement(anchor(440.)))
                .with_extra_label(EdgeLabel::new("empty").with_placement(anchor(520.))),
        );
        let source = cx.new(|_| GraphStore::new(graph));
        let cover = Rc::new(Cell::new(false));
        let covered = cover.clone();
        let (_, mut vcx, canvas) = open_canvas(cx, move |cx| {
            FlowCanvas::new(
                "label-hits",
                source,
                node_renderer(|_, _, _, _| div().size_full()),
                cx,
            )
            .with_edge_label_renderer(edge_label_renderer(move |_, label, _, _| {
                let i = label.item.label_index;
                assert_eq!(
                    label.label.as_deref(),
                    Some(["first", "second", "empty"][i])
                );
                if i == 2 {
                    return div().size(px(0.));
                }
                if covered.get() {
                    div().size(px(1800.))
                } else {
                    div().w(px(50.)).h(px(22.))
                }
            }))
            .with_edge_style_resolver(edge_style_resolver(|_, _, _| {
                EdgeStyle::default()
                    .with_label_knockout(3.)
                    .with_taper(10., 2.)
                    .with_gradient(hsla(0., 1., 0.5, 1.), hsla(0.6, 1., 0.5, 1.))
                    .with_halo(
                        jellyflow_gpui::EdgeHalo::new(hsla(0.2, 1., 0.5, 0.4)).with_width(5.),
                    )
                    .with_dashed(12., 4.)
                    .with_animated(true)
                    .with_speed(36.)
            }))
        });
        vcx.read(|cx| {
            let c = canvas.read(cx);
            let engine = c.engine();
            let plan = engine.hit_plan().unwrap();
            assert_eq!(plan.all_edge_label_bounds().len(), 2);
            for (index, x) in [230., 440.].into_iter().enumerate() {
                let rect = plan.edge_label_bounds_at(edge, index).unwrap();
                assert_eq!(Some(rect), engine.edge_label_bounds_at(edge, index));
                assert_eq!(rect.center(), Some(ViewPoint::new(x, 130.)));
                assert_eq!(rect.size.width, 50.);
            }
            assert!(plan.edge_label_bounds_at(edge, 2).is_none());
        });
        // Drain pending geometry and native selection-layer callbacks before comparing frames.
        let mut callbacks = |occluded, reduced| {
            cover.set(occluded);
            vcx.update(|_, cx| {
                cx.set_reduce_motion(reduced);
                canvas.update(cx, |_, cx| cx.notify());
            });
            vcx.refresh().unwrap();
            vcx.update(|window, cx| window.simulate_next_frame(cx));
            vcx.refresh().unwrap();
            vcx.update(|window, cx| window.simulate_next_frame(cx))
        };
        let moving = callbacks(false, false);
        let hidden = callbacks(true, false);
        let reduced = callbacks(false, true);
        assert_eq!(hidden, reduced);
        assert_eq!(moving, hidden + 1);
    }

    #[gpui::test]
    fn border_adornments_leave_body_size_and_handle_priority_intact(cx: &mut TestAppContext) {
        use jellyflow::{AdornmentPlacement, CanvasSize, HitTarget, NodeLayer, ViewPoint};
        let mut graph: Graph = Graph::new();
        let id = graph.add_node(
            Node::new("body", CanvasPoint::new(100., 100.), ())
                .with_sizing(NodeSizing::auto())
                .with_resizable(true),
        );
        let source = cx.new(|_| GraphStore::new(graph));
        let (_, mut vcx, canvas) = open_canvas(cx, move |cx| {
            FlowCanvas::new(
                "adornment",
                source,
                node_renderer(|_, _, _, _| div().w(px(160.)).h(px(80.))),
                cx,
            )
            .with_spatial_preset()
            .with_node_adornment_renderer(node_adornment_renderer(move |_, ctx, _, _| {
                assert_ne!(ctx.item.layer, NodeLayer::MeasureOnly);
                assert_eq!(ctx.item.screen_rect().size.width, 160.);
                vec![NodeAdornment {
                    slot: 7,
                    placement: AdornmentPlacement::right_center(),
                    layer: NodeLayer::Foreground,
                    interactive: true,
                    element: div().w(px(94.)).h(px(108.)).into_any_element(),
                }]
            }))
        });
        let clicks = Rc::new(Cell::new(0));
        vcx.update(|_, cx| {
            let clicks = clicks.clone();
            cx.subscribe(&canvas, move |_, event, _| {
                if let FlowCanvasEvent::Engine(CanvasEvent::NodeAdornmentClicked {
                    node,
                    slot: 7,
                }) = event
                {
                    assert_eq!(*node, id);
                    clicks.set(clicks.get() + 1);
                }
            })
            .detach();
        });
        vcx.simulate_click(point(px(244.), px(124.)), Modifiers::default());
        assert_eq!(clicks.get(), 1);
        vcx.update(|_, cx| {
            canvas.update(cx, |c, cx| {
                assert_eq!(
                    c.engine().view().node_size(id),
                    Some(CanvasSize::new(160., 80.))
                );
                assert_eq!(
                    c.source().read(cx).graph().nodes[&id].pos,
                    CanvasPoint::new(100., 100.)
                );
                assert!(!c.has_active_gesture());
                c.select_node(Some(id), cx);
            })
        });
        vcx.refresh().unwrap();
        vcx.read(|cx| {
            let c = canvas.read(cx);
            let engine = c.engine();
            let plan = engine.hit_plan().unwrap();
            let pick = |x, y| plan.pick(engine.view(), c.source().read(cx), ViewPoint::new(x, y));
            let connection = c.profile().connection;
            let offset = connection
                .node_connect_handle_offset_px
                .max(connection.node_connect_handle_hit_radius_px + 1.);
            assert_eq!(pick(244., 124.), HitTarget::NodeAdornment(id, 7));
            assert!(matches!(pick(260., 100.), HitTarget::Resize(..)));
            assert!(matches!(pick(260. + offset, 140.), HitTarget::Connect(..)));
        });
    }

    #[gpui::test]
    fn layer_painter_and_badge_see_live_member_hull(cx: &mut TestAppContext) {
        use jellyflow::{CanvasRect, CanvasSize, HullOptions};
        let mut graph: Graph = Graph::new();
        let owner = graph.add_node(Node::container_frame(
            "group",
            CanvasRect::new(CanvasPoint::new(60., 70.), CanvasSize::new(580., 400.)),
            (),
        ));
        graph.add_node(
            Node::new("member", CanvasPoint::new(140., 120.), ())
                .with_sizing(NodeSizing::fixed(160., 80.))
                .with_container(owner),
        );
        let source = cx.new(|_| GraphStore::new(graph));
        let live = Rc::new(Cell::new(None));
        let draw = live.clone();
        let anchor = Rc::new(Cell::new(None));
        let badge = anchor.clone();
        let (_, mut vcx, canvas) = open_canvas(cx, move |cx| {
            let mut c = FlowCanvas::new(
                "hulls",
                source,
                node_renderer(|_, _, _, _| div().size_full()),
                cx,
            )
            .with_node_adornment_renderer(node_adornment_renderer(move |_, context, _, _| {
                if context.item.id == owner {
                    badge.set(context.hull_top_right);
                }
                vec![]
            }))
            .with_layer_painter(canvas_layer_painter(move |_, frame, window, _| {
                let hull = frame.container_hull(owner).unwrap();
                let corner = frame
                    .viewport
                    .screen_point_for_canvas(hull.top_right_anchor());
                draw.set(corner);
                let color = hsla(0.6, 0.7, 0.5, 0.5);
                frame.paint_path_commands(
                    window,
                    hull.path(),
                    Some(color),
                    Some((color, 2.)),
                    (frame.layer() == CanvasPaintLayer::AboveBackdrop).then_some((6., 4.)),
                );
            }));
            assert!(c.set_container_hull(owner, Some(HullOptions::new(12., 8.)), cx));
            c
        });
        let before = live.get().unwrap();
        assert_eq!(live.get(), anchor.get());
        let resting = vcx.read(|cx| canvas.read(cx).container_hull(owner).unwrap());
        let start = point(px(200.), px(160.));
        let end = point(px(280.), px(190.));
        vcx.simulate_mouse_move(start, None, Modifiers::default());
        vcx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
        vcx.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::default());
        vcx.refresh().unwrap();
        assert_eq!(live.get(), anchor.get());
        assert!(live.get().unwrap().x > before.x + 60.);
        assert_eq!(
            vcx.read(|cx| canvas.read(cx).container_hull(owner)),
            Some(resting)
        );
        vcx.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
    }

    #[gpui::test]
    fn native_text_drives_cursor_and_owns_whitespace_copy(cx: &mut TestAppContext) {
        use gpui::{App, Bounds, ClipboardItem, CursorStyle, Pixels, Point, Window};
        use jellyflow::TextDragPolicy;
        struct Host(Rc<Cell<bool>>);
        impl TextSelectionHost for Host {
            fn is_selectable_at(&self, position: Point<Pixels>, _: &Window, _: &mut App) -> bool {
                position.x < px(210.)
            }
            fn has_owned_text_selection(
                &self,
                bounds: Bounds<Pixels>,
                _: &mut Window,
                _: &mut App,
            ) -> bool {
                self.0.get() && bounds.contains(&point(px(150.), px(130.)))
            }
            fn selected_text(&self, _: &mut Window, _: &mut App) -> String {
                " \t  ".into()
            }
            fn clear(&self, _: &mut Window, _: &mut App) {
                self.0.set(false);
            }
        }
        let mut graph: Graph = Graph::new();
        let id = graph.add_node(
            Node::new("text", CanvasPoint::new(100., 100.), ())
                .with_sizing(NodeSizing::fixed(180., 80.)),
        );
        let store = cx.new(|_| GraphStore::new(graph));
        let selected = Rc::new(Cell::new(false));
        let host = Host(selected.clone());
        let (window, mut vcx, canvas) = open_canvas(cx, move |cx| {
            let canvas = FlowCanvas::new(
                "native",
                store,
                node_renderer(|_, _, _, _| div().size_full()),
                cx,
            )
            .with_text_selection_host(host);
            let mut profile = canvas.profile();
            profile.text = TextDragPolicy::SelectWhenSelected;
            canvas.with_profile(profile)
        });
        vcx.update(|w, cx| w.focus(&canvas.read(cx).focus_handle(cx), cx));
        vcx.simulate_mouse_move(point(px(150.), px(130.)), None, Modifiers::default());
        let cursor = |vcx: &VisualTestContext| vcx.read(|cx| canvas.read(cx).cursor_style());
        assert_ne!(cursor(&vcx), CursorStyle::IBeam);
        vcx.update(|_, cx| canvas.update(cx, |c, cx| c.select_node(Some(id), cx)));
        assert_eq!(cursor(&vcx), CursorStyle::IBeam);
        vcx.simulate_event(gpui::KeyDownEvent {
            keystroke: Keystroke::parse("space").unwrap(),
            is_held: false,
            prefer_character_input: false,
        });
        assert_ne!(cursor(&vcx), CursorStyle::IBeam);
        vcx.simulate_event(gpui::KeyUpEvent {
            keystroke: Keystroke::parse("space").unwrap(),
        });
        assert_eq!(cursor(&vcx), CursorStyle::IBeam);
        vcx.update(|w, cx| {
            canvas.update(cx, |c, cx| {
                let mut profile = c.profile();
                profile.text = TextDragPolicy::SelectWithModifier;
                c.set_profile(profile, cx);
                c.sync_modifiers(
                    Modifiers {
                        alt: true,
                        ..Default::default()
                    },
                    w,
                    cx,
                );
            })
        });
        assert_eq!(cursor(&vcx), CursorStyle::IBeam);
        vcx.update(|w, cx| {
            canvas.update(cx, |c, cx| c.sync_modifiers(Modifiers::default(), w, cx))
        });
        assert_ne!(cursor(&vcx), CursorStyle::IBeam);
        selected.set(true);
        assert!(vcx.update(|w, cx| canvas.update(cx, |c, cx| c.has_text_selection(w, cx))));
        vcx.update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string("old".into())));
        vcx.dispatch_keystroke(window, command("c"));
        assert_eq!(
            vcx.read(|cx| cx.read_from_clipboard().unwrap().text())
                .as_deref(),
            Some(" \t  ")
        );
        vcx.dispatch_keystroke(window, command("x"));
        assert!(vcx.read(|cx| {
            canvas
                .read(cx)
                .source()
                .read(cx)
                .graph()
                .nodes
                .contains_key(&id)
        }));
        vcx.dispatch_keystroke(window, Keystroke::parse("escape").unwrap());
        assert!(!selected.get());
        assert!(vcx.read(|cx| canvas.read(cx).selection().nodes.contains(&id)));
    }

    #[gpui::test]
    fn cut_and_paste_arbitrate_native_and_graph_clipboards(cx: &mut TestAppContext) {
        let mut graph: Graph = Graph::new();
        let id = graph.add_node(Node::new("a", CanvasPoint::new(100., 100.), ()));
        let source = cx.new(|_| GraphStore::new(graph));
        let (window, mut vcx, canvas) = open_canvas(cx, move |cx| {
            FlowCanvas::new(
                "cut",
                source,
                node_renderer(|_, _, _, _| div().size_full()),
                cx,
            )
        });
        let events = Rc::new(RefCell::new(Vec::new()));
        vcx.update(|w, cx| {
            let events = events.clone();
            cx.subscribe(&canvas, move |_, event, _| {
                events.borrow_mut().push(event.clone())
            })
            .detach();
            w.focus(&canvas.read(cx).focus_handle(cx), cx);
        });
        vcx.dispatch_keystroke(window, command("v"));
        assert!(events.borrow().iter().any(|event| matches!(event,
            FlowCanvasEvent::PasteRequested(request) if !request.has_graph_clipboard && request.text.is_none()
        )));
        events.borrow_mut().clear();
        vcx.update(|_, cx| {
            canvas.update(cx, |c, cx| {
                c.select_node(Some(id), cx);
                c.begin_edit(id, cx);
            });
            cx.write_to_clipboard(gpui::ClipboardItem::new_string("old".into()));
        });
        vcx.dispatch_keystroke(window, command("x"));
        assert_eq!(
            vcx.read(|cx| canvas.read(cx).source().read(cx).graph().nodes.len()),
            1
        );
        vcx.update(|w, cx| canvas.update(cx, |c, cx| c.end_edit(w, cx)));
        vcx.dispatch_keystroke(window, command("x"));
        assert!(vcx.read(|cx| canvas.read(cx).source().read(cx).graph().nodes.is_empty()));
        vcx.dispatch_keystroke(window, command("v"));
        assert_eq!(
            vcx.read(|cx| canvas.read(cx).source().read(cx).graph().nodes.len()),
            1
        );
        vcx.update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(" new ".into())));
        vcx.dispatch_keystroke(window, command("v"));
        let requests: Vec<_> = events
            .borrow()
            .iter()
            .filter_map(|event| match event {
                FlowCanvasEvent::PasteRequested(request) => Some(request.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].text.as_deref(), Some(" new "));
        assert!(requests[0].has_graph_clipboard);
        assert!(
            vcx.update(|w, cx| canvas.update(cx, |c, cx| c.paste_clipboard(
                CanvasPoint::new(10., 20.),
                w,
                cx
            )))
        );
        assert_eq!(
            events
                .borrow()
                .iter()
                .filter(|e| matches!(
                    e,
                    FlowCanvasEvent::Engine(CanvasEvent::ClipboardPasted { .. })
                ))
                .count(),
            2
        );
        assert_eq!(
            vcx.read(|cx| canvas.read(cx).source().read(cx).graph().nodes.len()),
            2
        );
    }

    #[gpui::test]
    fn read_only_source_preserves_duplicate_rejection(cx: &mut TestAppContext) {
        let mut graph: Graph = Graph::new();
        let id = graph.add_node(Node::new("a", CanvasPoint::new(100., 100.), ()));
        let source = cx.new(|_| jellyflow::ReadOnly::new(GraphStore::new(graph)));
        let (_, mut vcx, canvas) = open_canvas(cx, move |cx| {
            FlowCanvas::new(
                "read-only",
                source,
                node_renderer(|_, _, _, _| div().size_full()),
                cx,
            )
        });
        let rejected = Rc::new(Cell::new(false));
        vcx.update(|window, cx| {
            let observed = rejected.clone();
            cx.subscribe(&canvas, move |_, e, _| {
                if matches!(
                    e,
                    FlowCanvasEvent::MutationRejected(jellyflow::CommitError::ReadOnly)
                ) {
                    observed.set(true);
                }
            })
            .detach();
            canvas.update(cx, |c, cx| {
                assert!(c.select_node(Some(id), cx));
                assert!(!c.duplicate_selection(CanvasPoint::new(10., 10.), window, cx));
            });
        });
        assert!(rejected.get());
    }
}

#[gpui::test]
fn canvas_bookmarks_round_trip_through_view_state_and_clear_on_switch(cx: &mut TestAppContext) {
    let mut graph: Graph = Graph::new();
    let node = graph.add_node(Node::new("topic", CanvasPoint::new(120., 80.), ()));
    let store = cx.new(|_| GraphStore::new(graph));
    let (_, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new(
            "bookmarks",
            store,
            node_renderer(|_, _, _, _| div().size_full()),
            cx,
        )
    });
    vcx.update(|w, cx| {
        canvas.update(cx, |c, cx| {
            c.set_focus_root(Some(node), false, w, cx);
            c.save_bookmark("topic", cx);
            let state = c.engine().view().save_state();
            assert_eq!(state.bookmarks.len(), 1);
            assert_eq!(state.bookmarks[0].focus_root, Some(node));
            assert!(c.remove_bookmark("topic", cx));
            assert!(c.engine().bookmarks().is_empty());
            c.engine_mut()
                .restore_view_state(c.source().read(cx), state.clone());
            assert_eq!(&*c.bookmarks(), state.bookmarks.as_slice());
            assert_eq!(c.bookmark("topic").as_deref(), state.bookmarks.first());
            c.source().update(cx, |store, cx| {
                *store = GraphStore::new(Graph::new());
                cx.notify();
            });
            c.sync_now(cx);
            assert!(c.bookmarks().is_empty());
            assert!(c.engine().view().save_state().bookmarks.is_empty());
        })
    });
}

#[gpui::test]
fn direct_camera_changes_settle_once_and_preview_history_survives_scrubbing(
    cx: &mut TestAppContext,
) {
    let mut graph: Graph = Graph::new();
    graph.add_node(
        Node::new("topic", CanvasPoint::new(100., 100.), ())
            .with_sizing(NodeSizing::fixed(140., 80.)),
    );
    let store = cx.new(|_| GraphStore::new(graph));
    let (_, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new(
            "preview",
            store,
            node_renderer(|_, _, _, _| div().size_full()),
            cx,
        )
    });
    let observed = Rc::new(RefCell::new(Vec::new()));
    let target = ViewportTransform::new(CanvasPoint::new(15., 25.), 1.5).unwrap();
    vcx.update(|_, cx| {
        let events = observed.clone();
        cx.subscribe(&canvas, move |_, event, _| {
            if let FlowCanvasEvent::ViewportSettled { viewport, .. } = event {
                events.borrow_mut().push(*viewport);
            }
        })
        .detach();
        canvas.update(cx, |c, cx| {
            c.engine_mut().set_viewport(target);
            cx.notify();
        });
    });
    vcx.refresh().unwrap();
    vcx.refresh().unwrap();
    assert_eq!(*observed.borrow(), [target]);
    vcx.update(|w, cx| {
        canvas.update(cx, |c, cx| {
            let scrub = ViewportTransform::new(CanvasPoint::new(55., 5.), 0.8).unwrap();
            assert!(c.begin_camera_preview(cx));
            assert!(c.is_camera_preview_active());
            c.preview_viewport(scrub, w, cx);
            assert_eq!(c.viewport(), scrub);
            c.cancel_camera_preview(None, w, cx);
            assert_eq!(c.viewport(), target);
            assert!(c.begin_camera_preview(cx));
            c.preview_viewport(ViewportTransform::default(), w, cx);
            c.preview_viewport(scrub, w, cx);
            c.commit_camera_preview(None, w, cx);
            assert!(!c.is_camera_preview_active());
            c.navigate_back(None, w, cx);
            assert_eq!(c.viewport(), target);
            c.save_bookmark("current", cx);
            c.reset_profile_preserving_view(jellyflow::CanvasProfile::mindmap(), cx);
            assert_eq!(c.viewport(), target);
            assert!(c.bookmark("current").is_some());
            let panel = c.minimap_bounds();
            assert!(c.fit_content_avoiding_panel(panel, 20., None, w, cx));
        })
    });
}

#[gpui::test]
fn branch_orientation_preserves_motion_and_minimap_fit_reads_the_os_preference(
    cx: &mut TestAppContext,
) {
    use jellyflow::{BranchLayoutMode, GraphSource, fit_viewport_avoiding_panel};

    let mut graph: Graph = Graph::new();
    graph.add_node(
        Node::new("topic", CanvasPoint::new(100., 100.), ())
            .with_sizing(NodeSizing::fixed(600., 400.)),
    );
    let store = cx.new(|_| GraphStore::new(graph));
    let (_, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new("minimap-fit", store, node_renderer(|_, _, _, _| div()), cx)
    });
    let transition = Some(ViewportTransition::millis(250));
    vcx.update(|window, cx| {
        cx.set_reduce_motion(false);
        canvas.update(cx, |c, cx| {
            c.set_zoom(1.5, transition, window, cx);
            assert!(c.engine().needs_tick());
            c.set_branch_layout_mode(BranchLayoutMode::TopDown, cx);
            assert_eq!(c.profile().drop.orientation, BranchLayoutMode::TopDown);
            assert!(c.engine().needs_tick());
        });

        cx.set_reduce_motion(true);
        canvas.update(cx, |c, cx| {
            let panel = c.minimap_bounds().unwrap();
            let viewport_size = c.viewport_size();
            let camera = c.profile().camera;
            let content = c.with_engine_mut(cx, |engine, source| {
                assert!(engine.reduce_motion() && !engine.needs_tick());
                assert_eq!(source.node_count(), 1);
                engine.view().content_bounds(source, false).unwrap()
            });
            let expected = fit_viewport_avoiding_panel(
                content,
                viewport_size,
                camera.safe_insets,
                Some(panel),
                20.,
                camera.zoom_range.min(),
                camera.zoom_range.max(),
                camera.constraints,
            )
            .unwrap();
            assert!(c.fit_content_avoiding_minimap(20., transition, window, cx));
            assert_eq!(c.viewport(), expected);
            assert!(!c.engine().needs_tick());
        });
    });
}

#[gpui::test]
fn reload_revokes_bookmarks_copy_precedence_and_stale_selection(cx: &mut TestAppContext) {
    let mut graph: Graph = Graph::new();
    let id = graph.add_node(Node::new("card", CanvasPoint::new(100., 100.), ()));
    let source = cx.new(|_| GraphStore::new(graph));
    let (window, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new(
            "reload",
            source,
            node_renderer(|_, _, _, _| div().size_full()),
            cx,
        )
    });
    vcx.update(|w, cx| {
        w.focus(&canvas.read(cx).focus_handle(cx), cx);
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("system".into()));
        canvas.update(cx, |c, cx| {
            let mut selection = jellyflow::Selection::default();
            selection.nodes.insert(id);
            assert!(c.set_selection(selection.clone(), cx));
            assert!(!c.set_selection(selection, cx));
            c.save_bookmark("old", cx);
            assert!(c.copy_selection(cx));
            c.source().update(cx, |store, cx| {
                store.reload_graph(store.graph().clone()).unwrap();
                assert!(store.has_clipboard());
                cx.notify();
            });
            // The observer has not run yet. Even reused node IDs must be inert.
            assert!(!c.copy_selection(cx));
            assert!(!c.duplicate_selection(CanvasPoint::new(20., 20.), w, cx));
            assert!(c.bookmark("old").is_none());
        });
    });
    vcx.dispatch_keystroke(window, secondary_keystroke("v", false));
    assert_eq!(
        vcx.read(|cx| canvas.read(cx).source().read(cx).graph().nodes.len()),
        1
    );
}

#[gpui::test]
fn deleted_bookmark_root_does_not_change_focus_or_camera(cx: &mut TestAppContext) {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(Node::new("a", CanvasPoint::default(), ()));
    let b = graph.add_node(Node::new("b", CanvasPoint::new(600., 300.), ()));
    let source = cx.new(|_| GraphStore::new(graph));
    let (_, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new(
            "deleted-root",
            source,
            node_renderer(|_, _, _, _| div().size(px(100.))),
            cx,
        )
    });
    vcx.update(|w, cx| {
        canvas.update(cx, |c, cx| {
            c.set_focus_root(Some(a), false, w, cx);
            c.save_bookmark("a", cx);
            c.set_focus_root(Some(b), false, w, cx);
            c.fit_view(20., None, w, cx);
            let before = c.viewport();
            c.source().update(cx, |store, cx| {
                store.delete([a], []);
                cx.notify();
            });
            c.sync_now(cx);
            assert!(!c.goto_bookmark("a", None, w, cx));
            assert_eq!(c.engine().view().focus_root(), Some(b));
            assert_eq!(c.viewport(), before);
        })
    });
}

#[gpui::test]
fn imperative_drag_requires_release_after_reload_and_update_after_cancel(cx: &mut TestAppContext) {
    let source = cx.new(|_| GraphStore::new(Graph::<(), (), ()>::new()));
    let (_, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new(
            "imperative-reload",
            source,
            node_renderer(|_, _, _, _| div().size_full()),
            cx,
        )
    });
    let pos = point(px(340.), px(245.));
    let mods = Modifiers::default();
    let payload = || ExternalDragPayload::new("card", "Card").with_body("Text");
    vcx.update(|w, cx| w.focus(&canvas.read(cx).focus_handle(cx), cx));
    vcx.refresh().unwrap();
    vcx.update(|w, cx| {
        canvas.update(cx, |c, cx| {
            assert!(c.update_external_drag("card", pos, mods, w, cx).is_some());
        });
        // The host can deliver the old release before GPUI's next focus notification.
        w.blur(cx);
        canvas.update(cx, |c, cx| {
            assert!(
                c.commit_external_drag(payload(), pos, mods, w, cx)
                    .is_none()
            );
            assert!(c.active_external_drag_id().is_none());
            assert!(
                c.commit_external_drag(payload(), pos, mods, w, cx)
                    .is_none()
            );
        });
    });
    vcx.refresh().unwrap();
    for leave in [false, true] {
        vcx.update(|w, cx| {
            canvas.update(cx, |c, cx| {
                assert!(c.update_external_drag("card", pos, mods, w, cx).is_some());
                if leave {
                    assert!(
                        c.update_external_drag("card", point(px(-10.), px(245.)), mods, w, cx)
                            .is_none()
                    );
                }
                c.source().update(cx, |store, cx| {
                    store.reload_graph(store.graph().clone()).unwrap();
                    cx.notify();
                });
            })
        });
        vcx.refresh().unwrap();
        vcx.update(|w, cx| {
            canvas.update(cx, |c, cx| {
                if leave {
                    assert!(c.update_external_drag("card", pos, mods, w, cx).is_none());
                }
                assert!(
                    c.commit_external_drag(payload(), pos, mods, w, cx)
                        .is_none()
                );
                assert!(c.active_external_drag_id().is_none());
            })
        });
    }
    vcx.update(|w, cx| {
        canvas.update(cx, |c, cx| {
            assert!(c.update_external_drag("card", pos, mods, w, cx).is_some());
            assert!(c.cancel_external_drag(w, cx));
            assert!(
                c.commit_external_drag(payload(), pos, mods, w, cx)
                    .is_none()
            );
            assert!(c.update_external_drag("card", pos, mods, w, cx).is_some());
            assert!(
                c.commit_external_drag(payload(), pos, mods, w, cx)
                    .is_some()
            );
        })
    });
}

#[gpui::test]
fn successful_custom_copy_takes_precedence_without_a_clipboard_hint(cx: &mut TestAppContext) {
    let mut graph = Graph::new();
    let id = graph.add_node(Node::new("card", CanvasPoint::default(), String::new()));
    let source = cx.new(|_| RejectingStore {
        port_scans: Cell::new(0),
        inner: GraphStore::new(graph),
    });
    let (window, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new(
            "custom-clipboard",
            source,
            node_renderer(|_, _, _, _| div().size_full()),
            cx,
        )
    });
    vcx.update(|w, cx| {
        w.focus(&canvas.read(cx).focus_handle(cx), cx);
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("system".into()));
        canvas.update(cx, |c, cx| {
            c.select_node(Some(id), cx);
            assert!(c.copy_selection(cx));
            assert!(!c.source().read(cx).has_graph_clipboard());
        });
    });
    vcx.dispatch_keystroke(window, secondary_keystroke("v", false));
    assert_eq!(
        vcx.read(|cx| canvas.read(cx).source().read(cx).inner.graph().nodes.len()),
        2
    );
}

#[gpui::test]
fn unindexed_measurements_do_not_scan_the_port_table_per_card(cx: &mut TestAppContext) {
    let mut graph = Graph::new();
    let mut ports = std::collections::BTreeMap::new();
    for i in 0..6 {
        let id = graph.add_node(
            Node::new(
                "card",
                CanvasPoint::new(30., 20. + i as f32 * 80.),
                String::new(),
            )
            .with_sizing(NodeSizing::fixed(150., 60.)),
        );
        ports.insert(id, graph.add_port(Port::new(id, "out", PortDirection::Out)));
    }
    let first = *ports.values().next().unwrap();
    let source = cx.new(|_| {
        jellyflow::ReadOnly::new(RejectingStore {
            port_scans: Cell::new(0),
            inner: GraphStore::new(graph),
        })
    });
    let (_, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new(
            "unindexed",
            source,
            node_renderer(move |_, ctx, _, _| {
                div().size_full().child(ctx.track_port(
                    ports[&ctx.id()],
                    HandlePosition::Right,
                    div().size(px(8.)),
                ))
            }),
            cx,
        )
    });
    vcx.refresh().unwrap();
    vcx.read(|cx| {
        let c = canvas.read(cx);
        assert!(c.engine().view().port_geometry(first).is_some());
        assert_eq!(c.source().read(cx).0.port_scans.get(), 0);
    });
}

#[gpui::test]
fn unindexed_connection_checks_include_unmeasured_destination_ports(cx: &mut TestAppContext) {
    let mut graph = Graph::new();
    let card = |x| {
        Node::new("card", CanvasPoint::new(x, 140.), String::new())
            .with_sizing(NodeSizing::fixed(150., 80.))
    };
    let a = graph.add_node(card(80.));
    let b = graph.add_node(card(360.));
    let out = graph.add_port(Port::new(a, "out", PortDirection::Out));
    let input = graph.add_port(Port::new(b, "in", PortDirection::In));
    let store = cx.new(|_| RejectingStore {
        port_scans: Cell::new(0),
        inner: GraphStore::new(graph),
    });
    let compatible = Rc::new(Cell::new(None));
    let seen = compatible.clone();
    let (_, mut vcx, _) = mount_canvas(cx, move |cx| {
        FlowCanvas::new(
            "unindexed-connect",
            store,
            node_renderer(move |_, ctx, _, _| {
                let body = div().size_full().flex().items_center().justify_end();
                if ctx.id() == a {
                    body.child(ctx.track_port(out, HandlePosition::Right, div().size(px(10.))))
                } else {
                    seen.set(ctx.port_compatibility(input));
                    body
                }
            }),
            cx,
        )
        .with_shader_graph_preset()
    });
    assert_eq!(compatible.get(), None);
    vcx.simulate_mouse_down(
        point(px(228.), px(180.)),
        MouseButton::Left,
        Modifiers::default(),
    );
    vcx.simulate_mouse_move(
        point(px(290.), px(180.)),
        Some(MouseButton::Left),
        Modifiers::default(),
    );
    vcx.refresh().unwrap();
    assert_eq!(compatible.get(), Some(true));
}
