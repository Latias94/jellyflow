use gpui::{
    AppContext as _, Entity, Focusable as _, Modifiers, MouseButton, ParentElement as _,
    Styled as _, TestAppContext, div, hsla, point, px,
};
use jellyflow::{
    CanvasPoint, Edge, Graph, GraphStore, HandlePosition, Node, NodeId, NodeSizing, Port,
    PortDirection, ViewportTransform,
};
use jellyflow_gpui::{FlowCanvas, NodeViewCache, node_renderer};
use rustc_hash::FxHashSet;
use std::cell::Cell;
use std::rc::Rc;

use super::support::{RejectingStore, mount_canvas, secondary_keystroke};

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
