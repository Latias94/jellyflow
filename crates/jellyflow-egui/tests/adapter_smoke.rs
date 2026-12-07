use egui::{
    Color32, Event, FullOutput, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Sense, Shape,
    Vec2, pos2, vec2,
};
use jellyflow::{
    BranchSide, CanvasEvent, CanvasPoint, CanvasSize, Edge, EdgeAnchor, EdgeKind, EdgeRoute,
    EmphasisMode, Graph, GraphStore, HandlePosition, Node, NodeLod, Port, PortDirection,
    RenderLayoutOptions, ViewportTransform, ViewportTransition,
};
use jellyflow_egui::{
    CanvasAppearance, EdgeStyle, FlowCanvasCallbacks, FlowCanvasState, GridStyle,
    NodeRenderContext, ScreenOverlay, dissolve_node_in_target, set_nodes_locked_in_target,
    set_nodes_muted_in_target,
};

fn raw_frame(time: f64, events: Vec<Event>) -> RawInput {
    RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(640.0, 480.0))),
        time: Some(time),
        events,
        ..Default::default()
    }
}

fn run_frame(ctx: &egui::Context, raw: RawInput, f: impl FnMut(&mut egui::Ui)) -> FullOutput {
    let mut out = ctx.run_ui(raw, f);
    out.textures_delta.clear();
    out
}

#[test]
fn measured_ports_and_paint_order_are_current_on_the_first_frame() {
    let mut graph: Graph = Graph::new();
    let backdrop = graph.add_node(
        Node::new("frame", CanvasPoint::new(28.0, 34.0), ())
            .with_z_index(-1)
            .with_fixed_size(CanvasSize::new(480.0, 220.0)),
    );
    let left = graph.add_node(Node::new("auto", CanvasPoint::new(60.0, 60.0), ()));
    let right = graph.add_node(Node::new("auto", CanvasPoint::new(330.0, 70.0), ()));
    let output = graph.add_port(Port::new(left, "out", PortDirection::Out));
    let input = graph.add_port(Port::new(right, "in", PortDirection::In));
    let edge = graph
        .add_edge(Edge::between_ports(left, output, right, input).with_route(EdgeRoute::Straight));
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default()
        .with_appearance(CanvasAppearance::default().with_grid(GridStyle::None));
    canvas.render_options =
        RenderLayoutOptions::default().with_lod_thresholds(Some(0.8), Some(0.4));

    let egui = egui::Context::default();
    let mut draw = |ui: &mut egui::Ui, _: &GraphStore, ctx: &mut NodeRenderContext<'_>| {
        let size = match ctx.item.lod {
            NodeLod::Full => vec2(120.0, 95.0),
            NodeLod::Compact => vec2(90.0, 40.0),
            _ => vec2(40.0, 20.0),
        } * ctx.zoom;
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        let color = if ctx.item.id == backdrop {
            Color32::DARK_GREEN
        } else {
            Color32::DARK_BLUE
        };
        ui.painter().rect_filled(rect, 0, color);
        if ctx.item.id == left {
            ctx.track_port(
                ui,
                output,
                HandlePosition::Right,
                Rect::from_center_size(
                    rect.right_top() + vec2(0.0, 61.0) * ctx.zoom,
                    Vec2::splat(8.0) * ctx.zoom,
                ),
            );
        }
        if ctx.item.id == right {
            ctx.track_port(
                ui,
                input,
                HandlePosition::Left,
                Rect::from_center_size(
                    rect.left_top() + vec2(0.0, 22.0) * ctx.zoom,
                    Vec2::splat(8.0) * ctx.zoom,
                ),
            );
        }
    };
    let mut edge_style = |_: &GraphStore, _| EdgeStyle::default().with_color(Color32::YELLOW);
    let mut callbacks = FlowCanvasCallbacks::new(&mut draw);
    callbacks.edge_style = Some(&mut edge_style);

    let rendered = run_frame(&egui, raw_frame(0.0, Vec::new()), |ui| {
        canvas.show(ui, &mut store, &mut callbacks);
    });
    let route = canvas.engine.view.edge_route(edge).unwrap();
    assert_eq!(
        canvas.engine.view.node_size(left),
        Some(CanvasSize::new(120.0, 95.0))
    );
    assert_eq!(route.endpoints.source.point.y, 121.0);
    assert_eq!(route.endpoints.target.point.y, 92.0);
    let bounds = rendered
        .shapes
        .iter()
        .find_map(|entry| match &entry.shape {
            Shape::Vec(shapes) if !shapes.is_empty() => Some(shapes[0].visual_bounding_rect()),
            _ => None,
        })
        .expect("an edge must be painted in the first pass");
    assert!(
        bounds.expand(2.0).contains(pos2(
            route.endpoints.source.point.x,
            route.endpoints.source.point.y
        )),
        "edge bounds {bounds:?} should cover source endpoint {:?}",
        route.endpoints.source.point
    );

    let backdrop_idx = rendered
        .shapes
        .iter()
        .position(
            |entry| matches!(&entry.shape, Shape::Rect(item) if item.fill == Color32::DARK_GREEN),
        )
        .unwrap();
    let edge_idx = rendered
        .shapes
        .iter()
        .position(|entry| matches!(&entry.shape, Shape::Vec(items) if !items.is_empty()))
        .unwrap();
    let card_idx = rendered
        .shapes
        .iter()
        .position(
            |entry| matches!(&entry.shape, Shape::Rect(item) if item.fill == Color32::DARK_BLUE),
        )
        .unwrap();
    assert!(backdrop_idx < edge_idx && edge_idx < card_idx);

    for zoom in [0.65, 0.3] {
        canvas.engine.view.viewport = ViewportTransform::new(CanvasPoint::default(), zoom).unwrap();
        let _ = run_frame(&egui, raw_frame(0.1, Vec::new()), |ui| {
            canvas.show(ui, &mut store, &mut callbacks);
        });
        // Canonical measurements stay strictly protected in Compact and Overview LOD.
        assert_eq!(
            canvas.engine.view.node_size(left),
            Some(CanvasSize::new(120.0, 95.0))
        );
        assert_eq!(
            canvas
                .engine
                .view
                .port_geometry(output)
                .unwrap()
                .anchor
                .point
                .y,
            121.0
        );
    }
}

#[test]
fn zero_idle_repaint_contract_and_animated_edge_toggle() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(
        Node::new("n", CanvasPoint::new(40.0, 60.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 50.0)),
    );
    let b = graph.add_node(
        Node::new("n", CanvasPoint::new(280.0, 60.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 50.0)),
    );
    graph.add_edge(Edge::between_nodes(a, b));
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default();
    let egui = egui::Context::default();

    let mut draw = |ui: &mut egui::Ui, _: &GraphStore, ctx: &mut NodeRenderContext<'_>| {
        ui.allocate_exact_size(vec2(100.0, 50.0) * ctx.zoom, Sense::hover());
    };

    let mut run_once = |time: f64, anim: bool| {
        let mut edge_style = |_: &GraphStore, _| {
            if anim {
                EdgeStyle::default().with_dash(8.0, 5.0).with_animated(42.0)
            } else {
                EdgeStyle::default()
            }
        };
        let mut cb = FlowCanvasCallbacks::new(&mut draw);
        cb.edge_style = Some(&mut edge_style);
        let mut resp_anim = false;
        let out = run_frame(&egui, raw_frame(time, Vec::new()), |ui| {
            resp_anim = canvas.show(ui, &mut store, &mut cb).animated;
        });
        let repaint_delay = out.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
        (resp_anim, repaint_delay)
    };

    let _ = run_once(0.0, false);
    let _ = run_once(0.05, false);
    let (is_anim, delay_idle) = run_once(0.10, false);
    assert!(!is_anim);
    assert!(
        delay_idle.as_secs_f32() > 1.0,
        "resting canvas must not schedule immediate repaints, got {delay_idle:?}"
    );

    let (is_anim, delay_anim) = run_once(0.15, true);
    assert!(is_anim);
    assert!(
        delay_anim.is_zero(),
        "animated wires must request immediate repaint, got {delay_anim:?}"
    );

    let _ = run_once(0.20, false);
    let (is_anim, delay_restored) = run_once(0.25, false);
    assert!(!is_anim);
    assert!(delay_restored.as_secs_f32() > 1.0);
}

#[test]
fn layer_2c_chrome_f2_edit_history_bookmarks_and_branch_unfold() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(
        Node::new("card", CanvasPoint::new(80.0, 80.0), ())
            .with_fixed_size(CanvasSize::new(140.0, 60.0)),
    );
    let mut child_node = Node::new("card", CanvasPoint::new(300.0, 80.0), ())
        .with_fixed_size(CanvasSize::new(140.0, 60.0));
    child_node.branch_parent = Some(root);
    child_node.branch_side = BranchSide::Right;
    let child = graph.add_node(child_node);
    let edge = graph.add_edge(Edge::between_nodes(root, child).with_kind(EdgeKind::Structural));

    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default().with_mindmap_preset();
    canvas.select_node(&store, Some(root));

    let egui = egui::Context::default();
    let mut saw_selection_overlay = false;
    let mut clamped_overlay_rect = None;
    let mut saw_edge_action = false;
    let mut draw = |ui: &mut egui::Ui, _: &GraphStore, ctx: &mut NodeRenderContext<'_>| {
        ui.allocate_exact_size(vec2(140.0, 60.0) * ctx.zoom, Sense::hover());
    };
    let mut sel_render =
        |_ui: &mut egui::Ui, _: &GraphStore, ctx: jellyflow_egui::SelectionOverlayContext| {
            saw_selection_overlay = !ctx.selected_nodes.is_empty();
            clamped_overlay_rect = Some(ctx.rect);
        };
    let mut edge_render =
        |_ui: &mut egui::Ui, _: &GraphStore, ctx: jellyflow_egui::EdgeHoverActionContext| {
            if ctx.edge == edge {
                saw_edge_action = true;
            }
        };

    let _ = run_frame(&egui, raw_frame(0.0, Vec::new()), |ui| {
        let mut cb = FlowCanvasCallbacks::new(&mut draw);
        cb.selection_overlay = Some(ScreenOverlay::new(vec2(160.0, 28.0), &mut sel_render));
        cb.edge_hover_action = Some(ScreenOverlay::new(vec2(24.0, 24.0), &mut edge_render));
        canvas.show(ui, &mut store, &mut cb);
    });
    assert!(saw_selection_overlay);
    let r = clamped_overlay_rect.expect("selection overlay rect");
    assert!(r.left() >= 0.0 && r.top() >= 0.0 && r.right() <= 640.0 && r.bottom() <= 480.0);

    // Hover midpoint of edge -> Layer 2C edge_hover_action renders.
    let _ = run_frame(
        &egui,
        raw_frame(0.05, vec![Event::PointerMoved(pos2(260.0, 110.0))]),
        |ui| {
            let mut cb = FlowCanvasCallbacks::new(&mut draw);
            cb.edge_hover_action = Some(ScreenOverlay::new(vec2(24.0, 24.0), &mut edge_render));
            canvas.show(ui, &mut store, &mut cb);
        },
    );
    assert!(saw_edge_action);

    // Click to focus canvas, then press F2 -> emits EditRequested and pauses canvas Delete.
    let mut edit_events = Vec::new();
    let _ = run_frame(
        &egui,
        raw_frame(
            0.10,
            vec![
                Event::PointerButton {
                    pos: pos2(120.0, 100.0),
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
                Event::PointerButton {
                    pos: pos2(120.0, 100.0),
                    button: PointerButton::Primary,
                    pressed: false,
                    modifiers: Modifiers::NONE,
                },
                Event::Key {
                    key: Key::F2,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                },
            ],
        ),
        |ui| {
            let mut cb = FlowCanvasCallbacks::new(&mut draw);
            edit_events = canvas.show(ui, &mut store, &mut cb).events;
        },
    );
    assert!(edit_events.contains(&CanvasEvent::EditRequested(root)));
    assert_eq!(canvas.editing_node(), Some(root));

    // Delete while inline editing must NOT delete the node.
    let _ = run_frame(
        &egui,
        raw_frame(
            0.15,
            vec![Event::Key {
                key: Key::Delete,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
        ),
        |ui| {
            let mut cb = FlowCanvasCallbacks::new(&mut draw);
            canvas.show(ui, &mut store, &mut cb);
        },
    );
    assert!(store.graph().nodes.contains_key(&root));

    // Escape ends inline edit cleanly.
    let _ = run_frame(
        &egui,
        raw_frame(
            0.20,
            vec![Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
        ),
        |ui| {
            let mut cb = FlowCanvasCallbacks::new(&mut draw);
            canvas.show(ui, &mut store, &mut cb);
        },
    );
    assert_eq!(canvas.editing_node(), None);

    // Camera history & bookmarks + Alt+Left navigation.
    let bm = canvas.capture_bookmark("Start");
    let shifted = ViewportTransform::new(CanvasPoint::new(150.0, 60.0), 1.25).unwrap();
    canvas.navigate_to(shifted, Some(ViewportTransition::millis(180)));
    assert!(canvas.can_navigate_back());
    assert!(canvas.navigate_back(None));
    assert!(canvas.can_navigate_forward());
    canvas.restore_bookmark(&store, &bm, None);
    assert_eq!(canvas.engine.view.viewport, bm.viewport);

    // Branch fold + unfold triggers spawn animation.
    assert!(canvas.toggle_view_collapsed(&store, root));
    assert!(!canvas.engine.view.is_node_effectively_visible(child));
    assert!(canvas.toggle_view_collapsed(&store, root));
    assert!(canvas.engine.view.is_node_effectively_visible(child));
    assert!(canvas.engine.session.needs_tick());

    // Emphasis + atomic Mute/Lock + DissolveNode helpers.
    canvas.set_emphasis_mode(EmphasisMode::custom_nodes([root]));
    assert!(set_nodes_muted_in_target(&mut store, vec![child], true));
    assert!(store.graph().nodes[&child].muted);
    assert!(set_nodes_locked_in_target(&mut store, vec![child], true));
    assert_eq!(store.graph().nodes[&child].draggable, Some(false));
    assert!(store.undo());
    assert!(store.undo());
    assert!(!store.graph().nodes[&child].muted);

    // Splice & Dissolve roundtrip.
    let mid = store
        .add_node(
            Node::new("mid", CanvasPoint::new(190.0, 80.0), ())
                .with_fixed_size(CanvasSize::new(60.0, 40.0)),
        )
        .unwrap();
    store
        .splice_node_onto_edge(
            edge,
            mid,
            EdgeAnchor::Floating(Default::default()),
            EdgeAnchor::Floating(Default::default()),
        )
        .unwrap();
    assert_eq!(store.graph().edges.len(), 2);
    assert!(dissolve_node_in_target(&mut store, mid));
    assert!(!store.graph().nodes.contains_key(&mid));
    assert_eq!(store.graph().edges.len(), 1);
}
