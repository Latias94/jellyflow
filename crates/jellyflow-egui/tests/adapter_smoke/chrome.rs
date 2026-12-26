use egui::{Event, Rect, Shape, pos2, vec2};
use jellyflow::{
    CanvasPoint, CanvasSize, Edge, EdgeAnchor, EdgeEndpoint, EdgeKind, EdgePathAnchor, EdgeRoute,
    Graph, GraphStore, HandlePosition, HitTarget, Node, ResizeHandle, Selection, SelectionMode,
    ViewPoint,
};
use jellyflow_egui::{
    CanvasAppearance, FlowCanvasCallbacks, FlowCanvasState, NodeRenderContext, ScreenOverlay,
};

use super::support::{assert_point, button, card, hit, raw_frame, run_frame, step_canvas};

#[test]
fn hover_toolbar_receives_click_clear_of_selection() {
    use jellyflow_egui::{NodeHoverChromeContext, SelectionOverlayContext};

    let ctx = egui::Context::default();
    let mut store = GraphStore::default();
    let node = store
        .add_node(
            Node::new("card", CanvasPoint::new(180., 10.), ())
                .with_fixed_size(CanvasSize::new(160., 100.)),
        )
        .unwrap();
    let mut canvas = FlowCanvasState::default();
    canvas.select_node(&store, Some(node));
    let mut step = |time, events| {
        let mut selection = Rect::NOTHING;
        let mut hover = Rect::NOTHING;
        let mut selection_clicked = false;
        let mut hover_clicked = false;
        run_frame(&ctx, raw_frame(time, events), |ui| {
            let mut selected =
                |ui: &mut egui::Ui, _: &GraphStore, panel: SelectionOverlayContext| {
                    selection = panel.rect;
                    selection_clicked = ui
                        .add_sized(panel.rect.size(), egui::Button::new("Select"))
                        .clicked();
                };
            let mut hovered = |ui: &mut egui::Ui, _: &GraphStore, panel: NodeHoverChromeContext| {
                hover = panel.rect;
                hover_clicked = ui
                    .add_sized(panel.rect.size(), egui::Button::new("Open"))
                    .clicked();
            };
            let mut render = card;
            let mut callbacks = FlowCanvasCallbacks::new(&mut render);
            let size = vec2(120., 24.);
            callbacks.selection_overlay = Some(ScreenOverlay::new(size, &mut selected));
            callbacks.node_hover_chrome = Some(ScreenOverlay::new(size, &mut hovered));
            canvas.show(ui, &mut store, &mut callbacks);
        });
        (selection, hover, selection_clicked, hover_clicked)
    };
    let (selection, hover, _, _) = step(0., vec![Event::PointerMoved(pos2(280., 65.))]);
    assert!(
        selection.is_positive() && hover.is_positive() && !selection.intersect(hover).is_positive()
    );
    let pos = hover.center();
    assert_eq!(step(0.1, vec![Event::PointerMoved(pos)]).1, hover);
    assert_eq!(step(0.2, vec![button(pos, true)]).1, hover);
    let (selection_after, hover_after, selected, hovered) = step(0.3, vec![button(pos, false)]);
    assert!(!selection_after.intersect(hover_after).is_positive());
    assert!(!selected && hovered);
}

#[test]
fn retained_edge_action_tracks_the_animated_wire_midpoint() {
    let ctx = egui::Context::default();
    let mut graph = Graph::new();
    let node = |x| {
        Node::new("card", CanvasPoint::new(x, 100.), ()).with_fixed_size(CanvasSize::new(120., 80.))
    };
    let left = graph.add_node(node(20.));
    let right = graph.add_node(node(340.));
    graph.add_edge(Edge::between_nodes(left, right).with_route(EdgeRoute::Straight));
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default();
    let step = |canvas: &mut FlowCanvasState, store: &mut GraphStore, time, pos| {
        let mut anchor = None;
        run_frame(
            &ctx,
            raw_frame(time, vec![Event::PointerMoved(pos)]),
            |ui| {
                let mut render = card;
                let mut action =
                    |_: &mut egui::Ui,
                     _: &GraphStore,
                     panel: jellyflow_egui::EdgeHoverActionContext| {
                        anchor = Some(panel.screen_pos);
                    };
                let mut callbacks = FlowCanvasCallbacks::new(&mut render);
                callbacks.edge_hover_action = Some(ScreenOverlay::new(vec2(36., 36.), &mut action));
                canvas.show(ui, store, &mut callbacks);
            },
        );
        anchor.expect("edge action")
    };
    step_canvas(&ctx, &mut canvas, &mut store, 0., vec![]);
    let midpoint = pos2(240., 140.);
    assert_point(step(&mut canvas, &mut store, 0.02, midpoint), midpoint);
    let before = canvas.capture_layout_snapshot(&store);
    store
        .move_nodes([(right, CanvasPoint::new(500., 100.))])
        .unwrap();
    assert!(canvas.animate_layout_from(&before, &store));
    let pointer = midpoint + vec2(0., 12.);
    assert_point(step(&mut canvas, &mut store, 0.04, pointer), midpoint);
    let anchor = step(&mut canvas, &mut store, 0.06, pointer);
    let live = canvas.engine.presentation(&store).node_visual_overrides[&right];
    assert!(live.x > 340. && live.x < 500.);
    assert_point(anchor, pos2((140. + live.x) * 0.5, 140.));
}

#[test]
fn hover_toolbar_survives_the_gap_and_receives_its_click() {
    let mut store = GraphStore::default();
    let node = store
        .add_node(
            Node::new("card", CanvasPoint::new(180.0, 150.0), ())
                .with_fixed_size(CanvasSize::new(160.0, 100.0)),
        )
        .unwrap();
    let mut canvas = FlowCanvasState::default();
    let egui = egui::Context::default();
    let mut step = |time, events| {
        let mut toolbar = None;
        let mut clicked = false;
        run_frame(&egui, raw_frame(time, events), |ui| {
            let mut render =
                |ui: &mut egui::Ui,
                 _: &GraphStore,
                 chrome: jellyflow_egui::NodeHoverChromeContext| {
                    assert_eq!(chrome.item.id, node);
                    toolbar = Some(chrome.rect);
                    clicked = ui
                        .add_sized(chrome.rect.size(), egui::Button::new("Open"))
                        .clicked();
                };
            let mut render_card = card;
            let mut cb = FlowCanvasCallbacks::new(&mut render_card);
            cb.node_hover_chrome = Some(ScreenOverlay::new(vec2(60.0, 24.0), &mut render));
            canvas.show(ui, &mut store, &mut cb);
        });
        (toolbar, clicked)
    };
    let (toolbar, _) = step(0.0, vec![Event::PointerMoved(pos2(310.0, 155.0))]);
    let toolbar = toolbar.unwrap();
    let gap = pos2(toolbar.center().x, (toolbar.bottom() + 150.0) * 0.5);
    assert_eq!(step(0.1, vec![Event::PointerMoved(gap)]).0, Some(toolbar));
    let center = toolbar.center();
    assert_eq!(
        step(0.2, vec![Event::PointerMoved(center)]).0,
        Some(toolbar)
    );
    step(0.3, vec![button(center, true)]);
    assert!(step(0.4, vec![button(center, false)]).1);
}

#[test]
fn stationary_resize_and_bend_presses_create_no_preview_or_undo_entry() {
    let mut graph: Graph = Graph::new();
    let a =
        graph.add_node(Node::new("auto", CanvasPoint::new(80.0, 100.0), ()).with_resizable(true));
    let b = graph.add_node(
        Node::new("target", CanvasPoint::new(400.0, 205.0), ())
            .with_fixed_size(CanvasSize::new(140.0, 80.0)),
    );
    let route = EdgeRoute::orthogonal();
    let edge = graph.add_edge(Edge::between_nodes(a, b).with_route(route));
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default();
    let egui = egui::Context::default();
    let mut selection = Selection::default();
    selection.select_node(a, SelectionMode::Replace);
    selection.select_edge(edge, SelectionMode::Add);
    canvas.engine.set_selection(&store, selection);
    step_canvas(&egui, &mut canvas, &mut store, 0.0, Vec::new());
    let resize = pos2(220.0, 180.0);
    let label = canvas
        .engine
        .view()
        .edge_route(edge)
        .unwrap()
        .path
        .label
        .point;
    assert_eq!(
        hit(&canvas, &store, resize),
        HitTarget::Resize(a, ResizeHandle::BottomRight)
    );
    assert_eq!(
        hit(&canvas, &store, pos2(label.x, label.y)),
        HitTarget::Bend(edge)
    );
    let before = store.revisions();
    for (start, pos) in [(0.1, resize), (0.7, pos2(label.x, label.y))] {
        step_canvas(
            &egui,
            &mut canvas,
            &mut store,
            start,
            vec![Event::PointerMoved(pos), button(pos, true)],
        );
        assert!(canvas.engine.captured_button().is_some());
        for (elapsed, events) in [(0.05, vec![]), (0.1, vec![Event::PointerMoved(pos)])] {
            let response = step_canvas(&egui, &mut canvas, &mut store, start + elapsed, events);
            let presentation = canvas.engine.presentation(&store);
            assert!(presentation.resizing_node.is_none() && presentation.bending_edge.is_none());
            assert!(!response.changed);
        }
        assert!(
            !step_canvas(
                &egui,
                &mut canvas,
                &mut store,
                start + 0.2,
                vec![button(pos, false)]
            )
            .changed
        );
    }
    assert_eq!(
        store.graph().nodes[&a].sizing,
        jellyflow::NodeSizing::default()
    );
    assert_eq!(store.graph().edges[&edge].route, route);
    assert_eq!(store.revisions(), before);
    assert!(!store.undo());
}

#[test]
fn hidden_chrome_cannot_start_resize_bend_or_reconnect_on_the_toggle_frame() {
    for index in 0..3 {
        let mut graph = Graph::new();
        let source = graph.add_node(
            Node::new("resizable", CanvasPoint::new(80.0, 100.0), ())
                .with_fixed_size(CanvasSize::new(140.0, 80.0))
                .with_resizable(true),
        );
        let target = graph.add_node(
            Node::new("target", CanvasPoint::new(400.0, 205.0), ())
                .with_fixed_size(CanvasSize::new(140.0, 80.0)),
        );
        let route = EdgeRoute::orthogonal();
        let edge = graph.add_edge(Edge::between_nodes(source, target).with_route(route));
        let mut store = GraphStore::new(graph);
        let mut profile = jellyflow::CanvasProfile::default();
        // This fixture tests reconnect in isolation. Connect handles take priority where they overlap.
        profile.connection.show_node_connect_handles = false;
        profile.connection.empty_wire_drop = jellyflow::EmptyWireDropPolicy::Disconnect;
        let mut canvas = FlowCanvasState::new(profile);
        let mut selection = Selection::default();
        selection.select_node(source, SelectionMode::Replace);
        selection.select_edge(edge, SelectionMode::Add);
        canvas.engine.set_selection(&store, selection);
        let ctx = egui::Context::default();
        step_canvas(&ctx, &mut canvas, &mut store, 0.0, vec![]);

        let path = &canvas.engine.view().edge_route(edge).unwrap().path;
        let midpoint = path.label.point;
        let endpoint = path.sample(EdgePathAnchor::Source).unwrap();
        let reconnect = pos2(endpoint.point.x, endpoint.point.y)
            + vec2(endpoint.tangent.x, endpoint.tangent.y) * 14.0;
        let (pos, expected_hit) = [
            (
                pos2(220.0, 180.0),
                HitTarget::Resize(source, ResizeHandle::BottomRight),
            ),
            (pos2(midpoint.x, midpoint.y), HitTarget::Bend(edge)),
            (reconnect, HitTarget::Reconnect(edge, EdgeEndpoint::Source)),
        ][index];
        assert_eq!(hit(&canvas, &store, pos), expected_hit);
        let mut scene = canvas.engine.profile().scene;
        match index {
            0 => scene.show_resize_handles = false,
            1 => scene.show_bend_handles = false,
            _ => scene.show_reconnect_knobs = false,
        }
        canvas.engine.set_scene_settings(scene);
        let sizing = store.graph().nodes[&source].sizing;
        step_canvas(
            &ctx,
            &mut canvas,
            &mut store,
            0.1,
            vec![Event::PointerMoved(pos), button(pos, true)],
        );
        assert_ne!(hit(&canvas, &store, pos), expected_hit);
        let end = pos + vec2(55.0, 65.0);
        step_canvas(
            &ctx,
            &mut canvas,
            &mut store,
            0.2,
            vec![Event::PointerMoved(end)],
        );
        let presentation = canvas.engine.presentation(&store);
        assert!(presentation.resizing_node.is_none());
        assert!(presentation.bending_edge.is_none());
        assert!(
            presentation
                .connection_preview
                .is_none_or(|preview| preview.reconnecting_edge.is_none())
        );
        step_canvas(&ctx, &mut canvas, &mut store, 0.3, vec![button(end, false)]);
        assert_eq!(store.graph().nodes[&source].sizing, sizing);
        let connection = &store.graph().edges[&edge];
        assert_eq!(connection.route, route);
        assert_eq!((connection.source, connection.target), (source, target));
    }
}

#[test]
fn four_outside_card_handles_start_reference_wires_and_cancel_on_empty_canvas() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(
        Node::new("card", CanvasPoint::new(180.0, 150.0), ())
            .with_fixed_size(CanvasSize::new(160.0, 100.0)),
    );
    let b = graph.add_node(
        Node::new("target", CanvasPoint::new(400.0, 155.0), ())
            .with_fixed_size(CanvasSize::new(140.0, 90.0)),
    );
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default()
        .with_spatial_preset()
        .with_node_connect_handle_visibility(
            jellyflow::NodeConnectHandleVisibility::HoveredOrSelected,
        );
    let egui = egui::Context::default();
    canvas.select_node(&store, Some(a));
    step_canvas(&egui, &mut canvas, &mut store, 0.0, Vec::new());
    let handles = [
        (HandlePosition::Top, pos2(260.0, 134.0), pos2(260.0, 70.0)),
        (
            HandlePosition::Right,
            pos2(356.0, 200.0),
            pos2(455.0, 200.0),
        ),
        (
            HandlePosition::Bottom,
            pos2(260.0, 266.0),
            pos2(260.0, 330.0),
        ),
        (HandlePosition::Left, pos2(164.0, 200.0), pos2(100.0, 200.0)),
    ];
    let anchor = EdgeAnchor::Floating(jellyflow::FloatingStrategy::NearestSide);
    for (index, (side, start, end)) in handles.into_iter().enumerate() {
        let time = (index + 1) as f64 * 0.5;
        assert_eq!(hit(&canvas, &store, start), HitTarget::Connect(a, side));
        let hover = run_frame(
            &egui,
            raw_frame(time, vec![Event::PointerMoved(start)]),
            |ui| {
                canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut card));
            },
        );
        assert_eq!(
            hover.platform_output.cursor_icon,
            egui::CursorIcon::Crosshair
        );
        step_canvas(
            &egui,
            &mut canvas,
            &mut store,
            time + 0.05,
            vec![button(start, true)],
        );
        step_canvas(
            &egui,
            &mut canvas,
            &mut store,
            time + 0.10,
            vec![Event::PointerMoved(end)],
        );
        let wire = canvas
            .engine
            .presentation(&store)
            .connection_preview
            .unwrap();
        assert_eq!(wire.from.node, a);
        assert_eq!(wire.from.anchor, anchor);
        let response = step_canvas(
            &egui,
            &mut canvas,
            &mut store,
            time + 0.15,
            vec![button(end, false)],
        );
        assert!(response.dropped_wire().is_none());
        assert!(
            canvas
                .engine
                .presentation(&store)
                .connection_preview
                .is_none()
        );
        if side == HandlePosition::Right {
            assert!(response.changed);
            let connection = store.graph().edges.values().next().unwrap();
            assert_eq!(
                (connection.source, connection.target, connection.kind),
                (a, b, EdgeKind::Reference)
            );
            assert_eq!(connection.source_anchor, anchor);
            assert!(store.undo());
        } else {
            assert!(!response.changed);
        }
        assert!(store.graph().edges.is_empty());
        canvas.select_node(&store, Some(a));
        step_canvas(
            &egui,
            &mut canvas,
            &mut store,
            time + 0.2,
            vec![Event::PointerMoved(pos2(80.0, 75.0))],
        );
    }
}

#[test]
fn chrome_scales_only_hovered_handles_and_exposes_wire_target() {
    use jellyflow_egui::CanvasChromeStyle;
    let mut graph = Graph::new();
    let left = graph.add_node(
        Node::new("left", CanvasPoint::new(100.0, 150.0), ())
            .with_fixed_size(CanvasSize::new(160.0, 100.0))
            .with_resizable(true),
    );
    let right = graph.add_node(
        Node::new("right", CanvasPoint::new(420.0, 150.0), ())
            .with_fixed_size(CanvasSize::new(140.0, 100.0)),
    );
    let edge = graph.add_edge(Edge::between_nodes(left, right).with_route(EdgeRoute::orthogonal()));
    let mut store = GraphStore::new(graph);
    let ctx = egui::Context::default();
    let chrome = CanvasChromeStyle::egui_defaults()
        .with_handle_hover_scale(1.5)
        .with_resize_handle_radius(6.0)
        .with_bend_handle_radius(6.0)
        .with_reconnect_knob_radius(7.0)
        .with_connect_handle_visual_style(jellyflow_egui::ConnectHandleVisualStyle::DotOnly)
        .with_connect_handle_hover_glyph(jellyflow_egui::ConnectHandleGlyph::None);
    let mut canvas =
        FlowCanvasState::default().with_appearance(CanvasAppearance::default().with_chrome(chrome));
    let mut selection = Selection::default();
    selection.select_node(left, SelectionMode::Replace);
    selection.select_edge(edge, SelectionMode::Add);
    canvas.engine.set_selection(&store, selection);
    step_canvas(&ctx, &mut canvas, &mut store, 0.0, vec![]);
    let route = canvas.engine.view().edge_route(edge).unwrap();
    let midpoint = route.path.label.point;
    let endpoint = route.path.sample(EdgePathAnchor::Target).unwrap();
    let reconnect = pos2(endpoint.point.x, endpoint.point.y)
        - vec2(endpoint.tangent.x, endpoint.tangent.y) * 14.0;
    let resize = pos2(260.0, 250.0);
    let bend = pos2(midpoint.x, midpoint.y);
    for (time, center, radius) in [(0.1, resize, 9.0), (0.2, bend, 9.0), (0.3, reconnect, 10.5)] {
        // Inspect the settled radius. The first hover frame starts at the resting size.
        step_canvas(
            &ctx,
            &mut canvas,
            &mut store,
            time,
            vec![Event::PointerMoved(center)],
        );
        canvas.engine.settle_animations();
        let out = run_frame(&ctx, raw_frame(time + 0.01, vec![]), |ui| {
            canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut card));
        });
        assert!(
            out.shapes.iter().any(|entry| match &entry.shape {
                Shape::Circle(knob) => {
                    let rendered_radius = knob.radius + knob.stroke.width * 0.5;
                    knob.center == center && (rendered_radius - radius).abs() < 1e-3
                }
                Shape::Rect(handle) =>
                    handle.rect.center() == center && handle.rect.width() == radius * 2.0,
                _ => false,
            }),
            "missing scaled handle at {center:?}, hit {:?}",
            hit(&canvas, &store, center)
        );
    }
    canvas = canvas
        .with_spatial_preset()
        .with_node_connect_handle_visibility(
            jellyflow::NodeConnectHandleVisibility::HoveredOrSelected,
        );
    canvas.select_node(&store, Some(left));
    step_canvas(&ctx, &mut canvas, &mut store, 0.4, vec![]);
    let start = pos2(276.0, 200.0);
    let mut hovered = None;
    let mut target = None;
    for (time, events) in [
        (0.5, vec![Event::PointerMoved(start)]),
        (0.6, vec![button(start, true)]),
        (0.7, vec![Event::PointerMoved(pos2(470.0, 200.0))]),
    ] {
        let out = run_frame(&ctx, raw_frame(time, events), |ui| {
            let mut render =
                |ui: &mut egui::Ui, graph: &GraphStore, node: &mut NodeRenderContext<'_>| {
                    if let Some(side) = node.hovered_connect_side() {
                        hovered = Some((node.id(), side));
                    }
                    if node.is_connection_target() {
                        target = Some(node.id());
                    }
                    card(ui, graph, node);
                };
            canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut render));
        });
        if time == 0.5 {
            assert!(out.shapes.iter().any(|entry| matches!(
                &entry.shape,
                Shape::Circle(handle)
                    if handle.center == start
                        && (handle.radius + handle.stroke.width * 0.5 - 6.0).abs() < 1e-3
            )));
        }
    }
    assert_eq!(hovered, Some((left, HandlePosition::Right)));
    assert_eq!(target, Some(right));
}

#[test]
fn hud_blocks_hits_pauses_external_drag_and_clamps_overlays() {
    use jellyflow::{ViewInsets, ViewRect, ViewSize};
    use jellyflow_egui::{
        EdgeHoverActionContext, ExternalDragPayload, NodeHoverChromeContext,
        SelectionOverlayContext,
    };
    let mut graph = Graph::new();
    let left = graph.add_node(
        Node::new("left", CanvasPoint::new(20.0, 10.0), ())
            .with_fixed_size(CanvasSize::new(120.0, 80.0)),
    );
    let right = graph.add_node(
        Node::new("right", CanvasPoint::new(340.0, 10.0), ())
            .with_fixed_size(CanvasSize::new(120.0, 80.0)),
    );
    graph.add_edge(Edge::between_nodes(left, right).with_route(EdgeRoute::Straight));
    let mut store = GraphStore::new(graph);
    let ctx = egui::Context::default();
    let mut canvas = FlowCanvasState::default().with_shader_graph_preset();
    canvas.set_safe_insets(ViewInsets::new(40.0, 20.0, 30.0, 90.0));
    let hud = ViewRect::new(ViewPoint::default(), ViewSize::new(90.0, 480.0));
    canvas.set_occluders(&[hud]);
    assert_eq!(canvas.occluders(), &[hud]);
    let blocked = pos2(45.0, 50.0);
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.0,
        vec![
            Event::PointerMoved(blocked),
            button(blocked, true),
            button(blocked, false),
        ],
    );
    assert!(canvas.engine.view().selection().nodes.is_empty());
    assert!(matches!(hit(&canvas, &store, blocked), HitTarget::Occluder));
    canvas.select_node(&store, Some(left));
    let safe = Rect::from_min_max(pos2(90.0, 40.0), pos2(620.0, 450.0));
    let mut overlays = [None; 3];
    for (time, point) in [(0.1, pos2(120.0, 80.0)), (0.2, pos2(240.0, 50.0))] {
        run_frame(
            &ctx,
            raw_frame(time, vec![Event::PointerMoved(point)]),
            |ui| {
                let [selection, node, edge] = &mut overlays;
                let mut selected =
                    |_: &mut egui::Ui, _: &GraphStore, overlay: SelectionOverlayContext| {
                        *selection = Some(overlay.rect)
                    };
                let mut hovered =
                    |_: &mut egui::Ui, _: &GraphStore, overlay: NodeHoverChromeContext| {
                        *node = Some(overlay.rect)
                    };
                let mut action =
                    |_: &mut egui::Ui, _: &GraphStore, overlay: EdgeHoverActionContext| {
                        *edge = Some(overlay.rect)
                    };
                let mut render = card;
                let mut callbacks = FlowCanvasCallbacks::new(&mut render);
                let size = vec2(80.0, 32.0);
                callbacks.selection_overlay = Some(ScreenOverlay::new(size, &mut selected));
                callbacks.node_hover_chrome = Some(ScreenOverlay::new(size, &mut hovered));
                callbacks.edge_hover_action = Some(ScreenOverlay::new(size, &mut action));
                canvas.show(ui, &mut store, &mut callbacks);
            },
        );
    }
    for rect in overlays {
        assert!(safe.contains_rect(rect.expect("missing overlay")));
    }
    canvas.begin_external_drag(ExternalDragPayload::new("op", "Operation"));
    let open = pos2(310.0, 290.0);
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.3,
        vec![button(open, true), Event::PointerMoved(open)],
    );
    assert!(canvas.engine.presentation(&store).drop_preview.is_some());
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.4,
        vec![Event::PointerMoved(blocked)],
    );
    let paused = canvas.engine.presentation(&store);
    assert_eq!(canvas.active_external_drag().unwrap().id, "op");
    assert!(paused.external_payload_id.is_none());
    assert!(paused.drop_preview.is_none());
    assert!(!canvas.engine.needs_tick());
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.5,
        vec![Event::PointerMoved(open)],
    );
    assert!(canvas.engine.presentation(&store).drop_preview.is_some());
    let released = step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.6,
        vec![button(blocked, false)],
    );
    assert!(released.external_drop().is_none());
    assert!(canvas.active_external_drag().is_none());
}

#[test]
fn tactile_builders_and_live_setters_share_engine_settings() {
    use jellyflow_egui::{EguiCanvas, MarqueeSelectionMode, ZoomDetent};
    let detent = Some(ZoomDetent::hundred_percent());
    let mut canvas = EguiCanvas::default()
        .with_suppress_hover_during_camera_motion(false)
        .with_zoom_detent(detent)
        .with_marquee_selection_mode(MarqueeSelectionMode::Directional)
        .with_marquee_select_edges(false);
    let profile = canvas.engine.profile();
    assert_eq!(profile.camera.zoom_detent, detent);
    assert_eq!(
        profile.interaction.marquee_selection_mode,
        MarqueeSelectionMode::Directional
    );
    assert!(
        !profile.interaction.marquee_select_edges
            && !profile.interaction.suppress_hover_during_camera_motion
    );
    assert!(!canvas.set_zoom_detent(detent));
    assert!(canvas.set_zoom_detent(None));
    assert!(canvas.set_suppress_hover_during_camera_motion(true));
    assert!(canvas.set_marquee_selection_mode(MarqueeSelectionMode::Contains));
    assert!(canvas.set_marquee_select_edges(true));
}

#[test]
fn compact_override_disables_hover_chrome_on_an_otherwise_full_card() {
    let ctx = egui::Context::default();
    let mut store = GraphStore::default();
    let id = store
        .add_node(
            Node::new("card", CanvasPoint::new(160., 180.), ())
                .with_fixed_size(CanvasSize::new(160., 80.)),
        )
        .unwrap();
    let mut canvas = FlowCanvasState::default();
    for (time, lod) in [(0., None), (1., Some(jellyflow::NodeLod::Compact))] {
        if lod.is_some() {
            assert!(canvas.set_node_lod_override(id, lod));
        }
        let mut rendered = false;
        run_frame(
            &ctx,
            raw_frame(time, vec![Event::PointerMoved(pos2(225., 215.))]),
            |ui| {
                let mut paint =
                    |_: &mut egui::Ui,
                     _: &GraphStore,
                     _: jellyflow_egui::NodeHoverChromeContext| rendered = true;
                let mut render = card;
                let mut callbacks = FlowCanvasCallbacks::new(&mut render);
                callbacks.node_hover_chrome = Some(ScreenOverlay::new(vec2(76., 24.), &mut paint));
                canvas.show(ui, &mut store, &mut callbacks);
            },
        );
        assert_eq!(rendered, lod.is_none());
    }
}
