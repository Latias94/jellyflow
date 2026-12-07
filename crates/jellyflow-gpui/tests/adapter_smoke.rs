use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui_kit::base::{ElementExt as _, TextSelection};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, Focusable as _, InteractiveElement as _,
    Keystroke, Modifiers, ParentElement as _, Point, StatefulInteractiveElement as _, Styled as _,
    TestAppContext, VisualTestContext, WindowBounds, WindowOptions, div, hsla, px, size,
};
use jellyflow::{
    CanvasEvent, CanvasPoint, ChangeApplyReport, ChangeBatch, ConnectionEndpoint, Edge, EdgeAnchor,
    EdgeFacts, EdgeKind, Graph, GraphChange, GraphCommandTarget, GraphRevisions, GraphSource,
    GraphStore, HandlePosition, Node, NodeFacts, NodeId, NodeSizing, Port, PortDirection,
    PortFacts, PortId, ToolMode, ViewportTransform, ViewportTransition,
};
use jellyflow_gpui::{
    CanvasAppearance, CanvasDataSource, CanvasTheme, EdgeStyle, EdgeStyleTarget,
    ExternalDragPayload, FlowCanvas, FlowCanvasEvent, GridStyle, MiniMapPlacement, NodeViewCache,
    edge_hover_action_renderer, edge_splice_resolver, edge_style_resolver,
    node_hover_chrome_renderer, node_renderer, selection_overlay_renderer,
};
use rustc_hash::FxHashSet;

fn assert_data_source<T: CanvasDataSource>() {}

fn mount_canvas<S: CanvasDataSource>(
    cx: &mut TestAppContext,
    canvas_builder: impl FnOnce(&mut gpui_kit::Context<FlowCanvas<S>>) -> FlowCanvas<S> + 'static,
) -> (AnyWindowHandle, VisualTestContext, Entity<FlowCanvas<S>>) {
    let bounds = Bounds {
        origin: Point::default(),
        size: size(px(900.0), px(640.0)),
    };
    let (window, canvas) = cx.update(|cx| {
        let mut canvas_slot: Option<Entity<FlowCanvas<S>>> = None;
        let window = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    ..Default::default()
                },
                |_window, cx| {
                    let entity = cx.new(canvas_builder);
                    canvas_slot = Some(entity.clone());
                    entity
                },
            )
            .expect("open headless test window");
        (window, canvas_slot.expect("canvas created"))
    });
    let handle: AnyWindowHandle = window.into();
    let mut vcx = VisualTestContext::from_window(handle, cx);
    vcx.refresh().expect("refresh test window");
    (handle, vcx, canvas)
}

#[test]
fn graph_store_implements_canvas_data_source() {
    assert_data_source::<GraphStore<String, (), ()>>();
    let mut graph = Graph::<String, (), ()>::new();
    let id = graph.add_node(Node::new(
        "note",
        CanvasPoint::default(),
        "hello".to_owned(),
    ));
    let store = GraphStore::new(graph);
    assert!(store.graph().nodes.contains_key(&id));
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

    let payload = ExternalDragPayload::new("p1", "Section 2.1", "Measured variable height")
        .with_source_ref("p. 4, para 2");
    assert_eq!(payload.id, "p1");
    assert_eq!(payload.source_ref.as_deref(), Some("p. 4, para 2"));
}

#[gpui_kit::test]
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

#[gpui_kit::test]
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
        .read(|cx| canvas.read(cx).engine().view.node_size(node_id))
        .expect("canonical size measured at center");
    assert!((size_center.width - 220.0).abs() < 1.5);
    assert!((size_center.height - 74.0).abs() < 1.5);

    // Pan card near the right edge of the 900px viewport (`x = 120 + 700 = 820px`).
    vcx.update(|window, cx| {
        canvas.update(cx, |c, cx| {
            let mut eng = c.engine_mut();
            let jellyflow::CanvasEngine { view, session } = &mut *eng;
            let _ = session.set_viewport(
                view,
                ViewportTransform::new(CanvasPoint::new(700.0, 0.0), 1.0).unwrap(),
            );
            let _ = window;
            cx.notify();
        });
    });
    vcx.refresh().expect("refresh after pan");

    let size_near_edge = vcx
        .read(|cx| canvas.read(cx).engine().view.node_size(node_id))
        .expect("canonical size preserved near right edge");
    assert!((size_near_edge.width - size_center.width).abs() < 0.5);
    assert!((size_near_edge.height - size_center.height).abs() < 0.5);
}

#[gpui_kit::test]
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
            c.engine().view.node_rect(src, node_id)
        })
        .expect("node rect resolved");
    assert!((rect.size.width - 180.0).abs() < 1.0);
    assert!((rect.size.height - 120.0).abs() < 1.0);
    assert!((rect.origin.x - 210.0).abs() < 1.0);
    assert!((rect.origin.y - 140.0).abs() < 1.0);
}

#[gpui_kit::test]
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

#[gpui_kit::test]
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
    let renderer = node_renderer(
        move |_src: &Entity<GraphStore<String, (), ()>>, ctx, _window, _cx| {
            div()
                .size_full()
                .flex()
                .flex_col()
                .justify_between()
                .items_end()
                .py(px(12.0))
                .child(ctx.track_port(top_id, HandlePosition::Right, div().w(px(10.0)).h(px(10.0))))
                .child(ctx.track_port(bot_id, HandlePosition::Right, div().w(px(10.0)).h(px(10.0))))
        },
    );
    let (_, vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new("tracked-ports", store, renderer, cx)
    });

    let (top_geom, bot_geom) = vcx.read(|cx| {
        let eng = canvas.read(cx).engine();
        (
            eng.view.port_geometry(top_id),
            eng.view.port_geometry(bot_id),
        )
    });
    let top = top_geom.expect("top port measured");
    let bot = bot_geom.expect("bottom port measured");
    assert!(
        bot.anchor.point.y - top.anchor.point.y > 50.0,
        "stacked right-side ports must have distinct vertical anchors: top={:?}, bot={:?}",
        top.anchor.point,
        bot.anchor.point
    );
}

struct RejectingStore {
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
    fn for_each_node_port(&self, node: NodeId, f: &mut dyn FnMut(PortFacts<'_>)) {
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
    fn policy(&self) -> jellyflow::GraphPolicy {
        self.inner.policy()
    }

    fn apply_change_batch(&mut self, _batch: &ChangeBatch) -> ChangeApplyReport {
        ChangeApplyReport::rejected("read-only document")
    }
}

impl CanvasDataSource for RejectingStore {}

#[gpui_kit::test]
fn controlled_source_rejection_emits_mutation_rejected_not_graph_mutated(cx: &mut TestAppContext) {
    let mut graph = Graph::<String, (), ()>::new();
    let id = graph.add_node(
        Node::new("card", CanvasPoint::new(10.0, 20.0), "locked".to_owned())
            .with_sizing(NodeSizing::fixed(160.0, 80.0)),
    );
    let store = cx.new(|_| RejectingStore {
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
            FlowCanvasEvent::MutationRejected(report) => {
                *rejected_c.borrow_mut() = report.error.clone();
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

#[gpui_kit::test]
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
            {
                let mut eng = c.engine_mut();
                let ctrl = eng.session.controller_mut();
                // Intentionally invert min_zoom > max_zoom.
                ctrl.config.min_zoom = 2.0;
                ctrl.config.max_zoom = 0.5;
            }
            c.zoom_by(1.5, None, window, cx);
        });
    });
    let zoom = vcx.read(|cx| canvas.read(cx).viewport().zoom);
    assert!((0.5..=2.0).contains(&zoom));
}

#[gpui_kit::test]
fn embedded_focusable_child_receives_backspace_without_deleting_canvas_selection(
    cx: &mut TestAppContext,
) {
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

    let renderer = node_renderer(
        move |_src: &Entity<GraphStore<String, (), ()>>, _ctx, _window, _cx| {
            div()
                .size_full()
                .track_focus(&child_focus_render)
                .child("editor")
        },
    );
    let (window, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new("embedded-editor", store.clone(), renderer, cx)
    });

    // Select the card programmatically, then focus the embedded child editor and dispatch Backspace.
    vcx.update(|window, cx| {
        canvas.update(cx, |c, cx| {
            assert!(c.select_node(Some(node_id), cx));
        });
        window.focus(&child_focus, cx);
    });
    vcx.refresh().expect("refresh after child focus");
    vcx.dispatch_keystroke(window, Keystroke::parse("backspace").unwrap());
    vcx.refresh().expect("refresh after backspace");

    // Node must still exist because canvas did NOT own keyboard focus.
    let still_exists = vcx.read(|cx| {
        canvas
            .read(cx)
            .source()
            .read(cx)
            .graph()
            .nodes
            .contains_key(&node_id)
    });
    assert!(
        still_exists,
        "Backspace while embedded child editor is focused must NOT delete selected canvas node"
    );
}

#[gpui_kit::test]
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
        gpui_kit::point(px(160.0), px(140.0)),
        gpui_kit::MouseButton::Left,
        gpui_kit::Modifiers::default(),
    );
    vcx.simulate_mouse_move(
        gpui_kit::point(px(320.0), px(260.0)),
        Some(gpui_kit::MouseButton::Left),
        gpui_kit::Modifiers::default(),
    );
    vcx.simulate_mouse_up(
        gpui_kit::point(px(320.0), px(260.0)),
        gpui_kit::MouseButton::Left,
        gpui_kit::Modifiers::default(),
    );
    vcx.refresh().expect("refresh after drag attempt");

    let pos = vcx.read(|cx| canvas.read(cx).source().read(cx).graph().nodes[&node_id].pos);
    assert_eq!(
        pos,
        CanvasPoint::new(100.0, 100.0),
        "FlowCanvas must honor GraphStore::policy().default_draggable == false"
    );
}

#[gpui_kit::test]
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
            let mut eng = c.engine_mut();
            let src = c.source().read(cx);
            let jellyflow::CanvasEngine { view, session } = &mut *eng;
            let _ = session.on_external_drag_enter(
                src,
                view,
                jellyflow::ViewPoint::new(8.0, 200.0),
                Some("p1".into()),
            );
            let _ =
                session.on_external_drag_move(src, view, jellyflow::ViewPoint::new(8.0, 200.0), vp);
            let before = session.needs_tick();
            let _ = session.on_external_drag_cancel();
            (
                before,
                session.needs_tick(),
                session.drop_preview(src, view),
            )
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

#[gpui_kit::test]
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
            if let EdgeStyleTarget::Edge { edge, .. } = target
                && *edge == edge_id
            {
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
    let session_idle = vcx.read(|cx| !canvas.read(cx).engine().session.needs_tick());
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
                            .with_animated(48.0)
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
    let still_idle = vcx.read(|cx| !canvas.read(cx).engine().session.needs_tick());
    assert!(still_idle);
}

#[gpui_kit::test]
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
            div().size_full()
        },
    );

    let (_, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new("port-compat-canvas", store, renderer, cx)
    });

    // At rest, no connection is active and compatibility queries return None.
    assert!(!seen_connecting.get());
    assert_eq!(seen_ok.get(), None);
    assert_eq!(seen_bad.get(), None);

    // Begin dragging a connection wire from `out_port`.
    vcx.update(|_window, cx| {
        canvas.update(cx, |c, cx| {
            let mut eng = c.engine_mut();
            let src = c.source().read(cx);
            let policy = src.policy();
            let validate = |from: ConnectionEndpoint, to: ConnectionEndpoint, kind: EdgeKind| {
                src.validate_custom_connection(from, to, kind)
            };
            let jellyflow::CanvasEngine { view, session } = &mut *eng;
            let _ = session.on_port_pointer_down(
                src,
                view,
                out_port,
                jellyflow::ViewPoint::new(230.0, 180.0),
                &policy,
                Some(&validate),
            );
            cx.notify();
        });
    });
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

#[gpui_kit::test]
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
        gpui_kit::point(px(310.0), px(140.0)),
        gpui_kit::MouseButton::Left,
        Modifiers::default(),
    );
    vcx.simulate_mouse_move(
        gpui_kit::point(px(310.0), px(340.0)),
        Some(gpui_kit::MouseButton::Left),
        Modifiers::default(),
    );
    vcx.simulate_mouse_up(
        gpui_kit::point(px(310.0), px(340.0)),
        gpui_kit::MouseButton::Left,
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

#[gpui_kit::test]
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

    let copied_flag = Rc::new(Cell::new(false));
    let pasted_counts = Rc::new(RefCell::new(Vec::<(usize, usize)>::new()));
    let cf = copied_flag.clone();
    let pc = pasted_counts.clone();
    vcx.update(|window, cx| {
        cx.subscribe(&canvas, move |_c, ev, _cx| match ev {
            FlowCanvasEvent::ClipboardCopied => cf.set(true),
            FlowCanvasEvent::ClipboardPasted { nodes, edges } => {
                pc.borrow_mut().push((nodes.len(), edges.len()));
            }
            _ => {}
        })
        .detach();
        let focus = canvas.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        canvas.update(cx, |c, cx| {
            let mut eng = c.engine_mut();
            eng.view.selection.nodes.insert(a);
            eng.view.selection.nodes.insert(b);
            cx.notify();
        });
    });
    vcx.refresh().expect("refresh with selection");

    // Copy + Paste preserves both nodes and their internal edge.
    vcx.dispatch_keystroke(window, secondary_keystroke("c", false));
    assert!(copied_flag.get(), "Cmd/Ctrl+C must emit ClipboardCopied");

    vcx.dispatch_keystroke(window, secondary_keystroke("v", false));
    vcx.refresh().expect("refresh after paste");
    let (nodes_after_paste, edges_after_paste) = vcx.read(|cx| {
        let g = canvas.read(cx).source().read(cx).graph();
        (g.nodes.len(), g.edges.len())
    });
    assert_eq!((nodes_after_paste, edges_after_paste), (4, 2));

    // Duplicate creates another 2 nodes + 1 internal edge.
    vcx.dispatch_keystroke(window, secondary_keystroke("d", false));
    vcx.refresh().expect("refresh after duplicate");
    let (nodes_after_dup, edges_after_dup) = vcx.read(|cx| {
        let g = canvas.read(cx).source().read(cx).graph();
        (g.nodes.len(), g.edges.len())
    });
    assert_eq!((nodes_after_dup, edges_after_dup), (6, 3));
    assert_eq!(*pasted_counts.borrow(), vec![(2, 1), (2, 1)]);

    // Undo removes the duplicated subgraph cleanly in one step.
    vcx.dispatch_keystroke(window, secondary_keystroke("z", false));
    vcx.refresh().expect("refresh after undo duplicate");
    let (nodes_after_undo, edges_after_undo) = vcx.read(|cx| {
        let g = canvas.read(cx).source().read(cx).graph();
        (g.nodes.len(), g.edges.len())
    });
    assert_eq!((nodes_after_undo, edges_after_undo), (4, 2));
}

#[gpui_kit::test]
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
                    observed_clone.set(canvas_entity.read(cx).engine().view.viewport.zoom);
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

#[gpui_kit::test]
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
        gpui_kit::point(px(140.0), px(120.0)),
        gpui_kit::MouseButton::Left,
        Modifiers::default(),
    );
    vcx.simulate_mouse_move(
        gpui_kit::point(px(170.0), px(125.0)),
        Some(gpui_kit::MouseButton::Left),
        Modifiers::default(),
    );
    vcx.simulate_mouse_up(
        gpui_kit::point(px(170.0), px(125.0)),
        gpui_kit::MouseButton::Left,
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

#[gpui_kit::test]
fn selectable_text_selects_and_copies_to_os_clipboard_without_dragging_card(
    cx: &mut TestAppContext,
) {
    let mut graph = Graph::<String, (), ()>::new();
    let node_id = graph.add_node(
        Node::new(
            "card",
            CanvasPoint::new(100.0, 100.0),
            "Alpha Beta Gamma".to_owned(),
        )
        .with_sizing(NodeSizing::fixed(240.0, 110.0)),
    );
    let store = cx.new(|_| GraphStore::new(graph));

    let renderer = node_renderer(
        |_src: &Entity<GraphStore<String, (), ()>>, ctx, _window, _cx| {
            div()
                .size_full()
                .flex()
                .flex_col()
                // Top 40px drag handle bar (non-selectable)
                .child(div().w_full().h(px(40.0)).child("Header"))
                // Bottom selectable text body
                .child(
                    div()
                        .w_full()
                        .h(px(50.0))
                        .cursor_text()
                        .child(ctx.selectable_text("card-body-sel", "Alpha Beta Gamma")),
                )
        },
    );
    let (window, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new("selectable-text-canvas", store, renderer, cx)
    });

    // Drag across the selectable body text (y = 148, x = 102 -> 280).
    vcx.simulate_mouse_down(
        gpui_kit::point(px(102.0), px(148.0)),
        gpui_kit::MouseButton::Left,
        Modifiers::default(),
    );
    vcx.simulate_mouse_move(
        gpui_kit::point(px(280.0), px(148.0)),
        Some(gpui_kit::MouseButton::Left),
        Modifiers::default(),
    );
    vcx.simulate_mouse_up(
        gpui_kit::point(px(280.0), px(148.0)),
        gpui_kit::MouseButton::Left,
        Modifiers::default(),
    );
    vcx.refresh().expect("refresh after text drag");

    let (selected, pos_after_text_drag) = vcx.update(|window, cx| {
        (
            TextSelection::selected_text(window, cx),
            canvas.read(cx).source().read(cx).graph().nodes[&node_id].pos,
        )
    });
    assert!(
        selected.contains("Alpha"),
        "expected selected text to contain 'Alpha', got {selected:?}"
    );
    assert_eq!(
        pos_after_text_drag,
        CanvasPoint::new(100.0, 100.0),
        "dragging over selectable text must NOT drag the card"
    );

    // Cmd/Ctrl+C copies the selected text to the OS clipboard instead of copying graph nodes.
    vcx.dispatch_keystroke(window, secondary_keystroke("c", false));
    let clip = vcx.read(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(
        clip.as_deref(),
        Some(selected.as_str()),
        "Cmd/Ctrl+C must write active text selection to OS clipboard"
    );

    // Escape clears text selection cleanly.
    vcx.dispatch_keystroke(window, Keystroke::parse("escape").unwrap());
    vcx.refresh().expect("refresh after escape");
    let still_has_sel = vcx.update(TextSelection::has_selection);
    assert!(!still_has_sel, "Escape must clear active text selection");

    // Dragging on the non-selectable top header bar (y = 115) still drags the card normally!
    vcx.simulate_mouse_down(
        gpui_kit::point(px(150.0), px(115.0)),
        gpui_kit::MouseButton::Left,
        Modifiers::default(),
    );
    vcx.simulate_mouse_move(
        gpui_kit::point(px(230.0), px(175.0)),
        Some(gpui_kit::MouseButton::Left),
        Modifiers::default(),
    );
    vcx.simulate_mouse_up(
        gpui_kit::point(px(230.0), px(175.0)),
        gpui_kit::MouseButton::Left,
        Modifiers::default(),
    );
    vcx.refresh().expect("refresh after header drag");

    let moved_pos = vcx.read(|cx| canvas.read(cx).source().read(cx).graph().nodes[&node_id].pos);
    assert!(
        (moved_pos.x - 180.0).abs() < 2.0 && (moved_pos.y - 160.0).abs() < 2.0,
        "header drag must move card to (180, 160), got {moved_pos:?}"
    );
}

#[gpui_kit::test]
fn edge_splice_resolver_commits_drag_and_splice_in_single_atomic_undo(cx: &mut TestAppContext) {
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

    let splice = edge_splice_resolver(
        |_src: &Entity<GraphStore<String, (), ()>>, _edge, _node, _cx| {
            Some((EdgeAnchor::default(), EdgeAnchor::default()))
        },
    );
    let (window, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new("atomic-splice-canvas", store, renderer, cx)
            .with_shader_graph_preset()
            .with_edge_splice_resolver(splice)
    });

    // Drag node C down onto the straight midpoint of edge A -> B (around x = 340, y = 230).
    vcx.simulate_mouse_down(
        gpui_kit::point(px(340.0), px(90.0)),
        gpui_kit::MouseButton::Left,
        Modifiers::default(),
    );
    vcx.simulate_mouse_move(
        gpui_kit::point(px(340.0), px(230.0)),
        Some(gpui_kit::MouseButton::Left),
        Modifiers::default(),
    );
    vcx.simulate_mouse_up(
        gpui_kit::point(px(340.0), px(230.0)),
        gpui_kit::MouseButton::Left,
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

#[gpui_kit::test]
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

    let copied = Rc::new(Cell::new(false));
    let copied_c = copied.clone();
    vcx.update(|window, cx| {
        cx.subscribe(&canvas, move |_c, ev, _cx| {
            if matches!(ev, FlowCanvasEvent::ClipboardCopied) {
                copied_c.set(true);
            }
        })
        .detach();
        let focus = canvas.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        canvas.update(cx, |c, cx| {
            c.select_node(Some(root), cx);
        });
    });
    vcx.refresh().expect("refresh selection");

    // Ctrl/Cmd + Alt + C must NOT trigger canvas copy (exact modifier check).
    let mut extra_mod = secondary_keystroke("c", false);
    extra_mod.modifiers.alt = true;
    vcx.dispatch_keystroke(window, extra_mod);
    assert!(
        !copied.get(),
        "Ctrl/Cmd+Alt+C must not fire canvas clipboard copy"
    );

    // Focus root on `root`, then duplicate -> pasted node is outside `root`'s branch subtree, so
    // it must NOT be selected while `focus_root == Some(root)`.
    vcx.update(|_window, cx| {
        canvas.update(cx, |c, cx| {
            let mut eng = c.engine_mut();
            let src = c.source().read(cx);
            eng.view.set_focus_root(src, Some(root));
            cx.notify();
        });
    });
    vcx.refresh().expect("refresh focus root");
    vcx.dispatch_keystroke(window, secondary_keystroke("d", false));
    vcx.refresh()
        .expect("refresh after duplicate under focus root");

    let selected_after_dup = vcx.read(|cx| canvas.read(cx).engine().view.selection.nodes.clone());
    assert!(
        selected_after_dup.iter().all(|&id| id == root),
        "pasted invisible nodes outside focus_root must not be selected: {selected_after_dup:?}"
    );
}

#[gpui_kit::test]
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
                    let _ = c.read(cx).engine().view.viewport.zoom;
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
    vcx.dispatch_keystroke(window, gpui_kit::Keystroke::parse("tab").unwrap());
    vcx.dispatch_keystroke(window, gpui_kit::Keystroke::parse("right").unwrap());
    vcx.dispatch_keystroke(window, gpui_kit::Keystroke::parse("enter").unwrap());
    vcx.refresh().expect("refresh after keyboard churn");

    assert_eq!(
        vcx.read(|cx| canvas.read(cx).engine().view.focus_root()),
        None,
        "Enter in Blueprint shader preset must NOT hoist focus_root"
    );

    // 3. Delete selected node + Undo restores exact 2,000 nodes + zero idle ticks at rest.
    let before_del = vcx.read(|cx| canvas.read(cx).source().read(cx).graph().nodes.len());
    vcx.dispatch_keystroke(window, gpui_kit::Keystroke::parse("backspace").unwrap());
    vcx.refresh().expect("refresh after delete");
    let after_del = vcx.read(|cx| canvas.read(cx).source().read(cx).graph().nodes.len());
    assert_eq!(after_del, before_del - 1);

    vcx.dispatch_keystroke(window, secondary_keystroke("z", false));
    vcx.refresh().expect("refresh after undo");
    let after_undo = vcx.read(|cx| canvas.read(cx).source().read(cx).graph().nodes.len());
    assert_eq!(after_undo, 2_000);
    assert!(
        !vcx.read(|cx| canvas.read(cx).engine().session.needs_tick()),
        "2,000-node GPUI canvas must maintain zero idle frame ticks at rest"
    );
}

#[gpui_kit::test]
fn screen_space_chrome_clamps_and_handles_clicks_without_measuring_nodes(cx: &mut TestAppContext) {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(Node::new("card", CanvasPoint::new(24.0, 12.0), ()));
    let b = graph.add_node(Node::new("card", CanvasPoint::new(324.0, 12.0), ()));
    let edge = graph.add_edge(Edge::between_nodes(a, b).with_route(jellyflow::EdgeRoute::Straight));
    let store = cx.new(|_| GraphStore::new(graph));
    let renderer =
        node_renderer(|_src: &Entity<GraphStore>, _, _, _| div().w(px(120.0)).h(px(64.0)));
    let toolbar_bounds = Rc::new(Cell::new(None::<Bounds<gpui_kit::Pixels>>));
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
                        assert!(canvas.read(app).engine().view.selection.nodes.contains(&a));
                        assert_eq!(ctx.selected_nodes, [a]);
                        assert_eq!(ctx.zoom, 1.0);
                        assert_eq!(ctx.bounds.size, jellyflow::ViewSize::new(120.0, 64.0));
                        let bounds = toolbar_bounds.clone();
                        let clicks = toolbar_clicks.clone();
                        div()
                            .on_prepaint(move |rect, _, _| bounds.set(Some(rect)))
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
    let measured = vcx.read(|cx| canvas.read(cx).engine().view.measured_node_sizes());
    assert_eq!(measured[&a], jellyflow::CanvasSize::new(120.0, 64.0));
    vcx.update(|_, cx| canvas.update(cx, |c, cx| assert!(c.select_node(Some(a), cx))));
    vcx.refresh().unwrap();
    assert_eq!(toolbar_bounds.get().unwrap().origin, Point::default());

    let empty_corner = Point::new(px(8.0), px(8.0));
    vcx.simulate_mouse_move(empty_corner, None, Modifiers::default());
    vcx.simulate_mouse_down(
        empty_corner,
        gpui_kit::MouseButton::Left,
        Modifiers::default(),
    );
    assert!(vcx.read(|cx| canvas.read(cx).engine().session.captured_button().is_none()));
    vcx.simulate_mouse_up(
        empty_corner,
        gpui_kit::MouseButton::Left,
        Modifiers::default(),
    );
    assert_eq!(toolbar_clicks.get(), 1);

    let node_point = Point::new(px(60.0), px(45.0));
    vcx.simulate_mouse_move(node_point, None, Modifiers::default());
    vcx.refresh().unwrap();
    let rect = node_chrome.get().expect("node hover chrome rendered");
    assert_eq!(rect.origin, jellyflow::ViewPoint::new(24.0, 12.0));
    assert_eq!(rect.size, jellyflow::ViewSize::new(120.0, 64.0));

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
        assert!(engine.view.selection.nodes.contains(&a));
        assert!(engine.view.selection.edges.is_empty());
        assert_eq!(engine.view.measured_node_sizes(), measured);
        assert!(!engine.session.needs_tick());
    });
}

#[gpui_kit::test]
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
    vcx.dispatch_keystroke(window, Keystroke::parse("space").unwrap());
    vcx.dispatch_keystroke(window, Keystroke::parse("backspace").unwrap());
    assert!(vcx.read(|cx| store.read(cx).node(node).is_some()));
    assert!(!vcx.read(|cx| canvas.read(cx).engine().session.space_held()));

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
    assert!(vcx.read(|cx| canvas.read(cx).engine().session.space_held()));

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

#[gpui_kit::test]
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
            assert_eq!(c.engine().view.focus_root(), None);
            assert!(c.goto_bookmark("branch", Some(ViewportTransition::FAST), window, cx));
            assert_eq!(c.viewport(), branch);
            assert_eq!(c.engine().view.focus_root(), Some(a));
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
    assert!(!vcx.read(|cx| canvas.read(cx).engine().session.needs_tick()));
}

#[gpui_kit::test]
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
    vcx.update(|window, cx| {
        cx.set_reduce_motion(false);
        canvas.update(cx, |c, cx| {
            c.engine_mut().session.layout_animator_mut().duration_secs = 0.01;
            c.toggle_collapse(root, window, cx);
            let engine = c.engine();
            assert!(engine.view.is_node_effectively_visible(child));
            assert!(!engine.view.is_node_effectively_visible(folded));
            assert_eq!(engine.session.layout_animator().active_count(), 1);
            assert_eq!(
                engine.session.layout_animator().visual_pos(child, target),
                anchor
            );
            assert!(engine.session.needs_tick());
        });
    });
    for _ in 0..20 {
        if !vcx.read(|cx| canvas.read(cx).engine().session.needs_tick()) {
            break;
        }
        assert!(vcx.update(|window, cx| window.simulate_next_frame(cx)) > 0);
    }
    vcx.read(|cx| {
        let engine = canvas.read(cx).engine();
        assert!(!engine.session.needs_tick());
        assert_eq!(
            engine.session.layout_animator().visual_pos(child, target),
            target
        );
    });
    vcx.update(|window, cx| {
        window.simulate_next_frame(cx);
        assert_eq!(window.simulate_next_frame(cx), 0);
    });
    vcx.update(|window, cx| {
        cx.set_reduce_motion(true);
        canvas.update(cx, |c, cx| {
            c.toggle_collapse(root, window, cx);
            c.toggle_collapse(root, window, cx);
            assert!(c.engine().view.is_node_effectively_visible(child));
            assert!(!c.engine().session.needs_tick());
        });
    });
}
