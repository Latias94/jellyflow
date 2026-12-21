mod mindmap;
mod parity;
mod recipes;
mod styling;

use egui::{
    Color32, Event, FullOutput, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Sense, Shape,
    Vec2, pos2, vec2,
};
use jellyflow::{
    ApplyOutcome, BranchSide, CanvasEvent, CanvasPoint, CanvasSize, Edge, EdgeAnchor, EdgeEndpoint,
    EdgeKind, EdgePathAnchor, EdgeRoute, EmphasisMode, Graph, GraphStore, HandlePosition,
    HitTarget, Node, NodeLod, Port, PortDirection, ResizeHandle, Selection, SelectionMode,
    TextDragPolicy, ViewPoint, ViewportTransform, ViewportTransition,
};
use jellyflow_egui::{
    CanvasAppearance, EdgeStyle, FlowCanvasCallbacks, FlowCanvasResponse, FlowCanvasState,
    GridStyle, MiniMapPlacement, NodeRenderContext, ScreenOverlay,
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

fn button(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    }
}

fn key(key: Key, modifiers: Modifiers, pressed: bool) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers,
    }
}

fn card(ui: &mut egui::Ui, _: &GraphStore, ctx: &mut NodeRenderContext<'_>) {
    let size = ctx
        .item
        .explicit_size
        .unwrap_or(CanvasSize::new(140.0, 80.0));
    ui.allocate_exact_size(vec2(size.width, size.height) * ctx.zoom, Sense::hover());
}

fn step_canvas(
    ctx: &egui::Context,
    canvas: &mut FlowCanvasState,
    store: &mut GraphStore,
    time: f64,
    events: Vec<Event>,
) -> FlowCanvasResponse {
    let mut response = None;
    run_frame(ctx, raw_frame(time, events), |ui| {
        response = Some(canvas.show(ui, store, &mut FlowCanvasCallbacks::new(&mut card)));
    });
    response.unwrap()
}

fn step_split_canvases(
    ctx: &egui::Context,
    canvases: &mut [FlowCanvasState; 2],
    stores: &mut [GraphStore; 2],
    time: f64,
    events: Vec<Event>,
) -> [FlowCanvasResponse; 2] {
    let mut responses = [None, None];
    run_frame(ctx, raw_frame(time, events), |ui| {
        for (column, (canvas, store)) in canvases.iter_mut().zip(&mut *stores).enumerate() {
            let min = pos2(320.0 * column as f32, 0.0);
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt(column)
                    .max_rect(Rect::from_min_size(min, vec2(320.0, 480.0))),
            );
            responses[column] =
                Some(canvas.show(&mut child, store, &mut FlowCanvasCallbacks::new(&mut card)));
        }
    });
    responses.map(Option::unwrap)
}

fn hit(canvas: &FlowCanvasState, store: &GraphStore, pos: Pos2) -> HitTarget {
    canvas.engine.hit_plan().unwrap().pick(
        canvas.engine.view(),
        store,
        ViewPoint::new(pos.x, pos.y),
    )
}

fn assert_point(actual: Pos2, expected: Pos2) {
    assert!(
        actual.distance(expected) < 0.5,
        "expected {expected:?}, got {actual:?}"
    );
}

#[test]
fn anchored_auto_card_paints_with_post_flush_chrome_and_hit_geometry() {
    let mut graph: Graph = Graph::new();
    let left = graph.add_node(
        Node::new("auto", CanvasPoint::new(190.0, 200.0), ())
            .with_origin((0.5, 0.5))
            .with_resizable(true),
    );
    let right = graph.add_node(
        Node::new("target", CanvasPoint::new(410.0, 155.0), ())
            .with_fixed_size(CanvasSize::new(110.0, 90.0)),
    );
    let out = graph.add_port(Port::new(left, "out", PortDirection::Out));
    let input = graph.add_port(Port::new(right, "in", PortDirection::In));
    let edge = graph.add_edge(
        Edge::between_ports(left, out, right, input)
            .with_route(EdgeRoute::orthogonal())
            .with_label("Connection"),
    );
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default()
        .with_appearance(CanvasAppearance::default().with_grid(GridStyle::None));
    let mut selection = Selection::default();
    selection.select_node(left, SelectionMode::Replace);
    selection.select_edge(edge, SelectionMode::Add);
    canvas.engine.set_selection(&store, selection);
    let egui = egui::Context::default();
    let mut draw = |ui: &mut egui::Ui, _: &GraphStore, ctx: &mut NodeRenderContext<'_>| {
        let size = if ctx.id() == left {
            vec2(180.0, 90.0)
        } else {
            vec2(110.0, 90.0)
        };
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        if ctx.id() == left {
            ui.painter().rect_filled(rect, 0, Color32::BLUE);
            // A socket positioned from the final card bounds must use the rendered measurement.
            let socket = pos2(ctx.rect.right() - 4.0, ctx.rect.top() + 20.0);
            ctx.track_port(
                ui,
                out,
                HandlePosition::Right,
                Rect::from_center_size(socket, Vec2::splat(8.0)),
            );
        }
    };
    let mut bounds = None;
    let mut label = None;
    let rendered = run_frame(&egui, raw_frame(0.0, Vec::new()), |ui| {
        let mut draw_selection =
            |_: &mut egui::Ui, _: &GraphStore, overlay: jellyflow_egui::SelectionOverlayContext| {
                bounds = Some(overlay.bounds);
            };
        let mut draw_label =
            |_: &mut egui::Ui, _: &GraphStore, overlay: jellyflow_egui::EdgeLabelContext| {
                label = Some(overlay.rect.center());
            };
        let mut cb = FlowCanvasCallbacks::new(&mut draw);
        cb.selection_overlay = Some(ScreenOverlay::new(vec2(72.0, 22.0), &mut draw_selection));
        cb.edge_label = Some(ScreenOverlay::new(vec2(62.0, 20.0), &mut draw_label));
        canvas.show(ui, &mut store, &mut cb);
    });
    let expected = Rect::from_min_max(pos2(100.0, 155.0), pos2(280.0, 245.0));
    assert_eq!(bounds, Some(expected));
    assert!(rendered.shapes.iter().any(
        |s| matches!(&s.shape, Shape::Rect(r) if r.fill == Color32::BLUE && r.rect == expected)
    ));
    let resize = expected.right_bottom();
    assert!(rendered.shapes.iter().any(|s| matches!(&s.shape, Shape::Rect(r) if r.rect.center() == resize && r.rect.size() == Vec2::splat(7.0))));
    assert_eq!(
        hit(&canvas, &store, resize),
        HitTarget::Resize(left, ResizeHandle::BottomRight)
    );
    let connect = expected.center_top()
        - vec2(
            0.0,
            canvas
                .engine
                .profile()
                .connection
                .node_connect_handle_offset_px,
        );
    assert!(
        rendered.shapes.iter().any(
            |s| matches!(&s.shape, Shape::Circle(c) if c.center == connect && c.radius == 4.0)
        )
    );
    assert_eq!(
        hit(&canvas, &store, connect),
        HitTarget::Connect(left, HandlePosition::Top)
    );

    let route = canvas.engine.view().edge_route(edge).unwrap();
    assert_eq!(route.endpoints.source.point, CanvasPoint::new(280.0, 175.0));
    let midpoint = route.path.label.point;
    let bend_pos = pos2(midpoint.x, midpoint.y);
    let clearance = canvas.appearance.chrome.bend_handle_radius + 6.0;
    assert_point(
        label.unwrap(),
        pos2(midpoint.x, midpoint.y - clearance - 10.0),
    );
    assert!(rendered.shapes.iter().any(
        |s| matches!(&s.shape, Shape::Circle(c) if c.center == bend_pos
            && c.radius + c.stroke.width * 0.5 == 4.5
            && c.fill == canvas.appearance.theme.surface
            && c.stroke.color == canvas.appearance.theme.accent)
    ));
    let endpoint = route.path.sample(EdgePathAnchor::Source).unwrap();
    let reconnect = pos2(endpoint.point.x, endpoint.point.y)
        + vec2(endpoint.tangent.x, endpoint.tangent.y) * 14.0;
    assert!(
        rendered.shapes.iter().any(
            |s| matches!(&s.shape, Shape::Circle(c) if c.center == reconnect && c.radius == 5.0)
        )
    );
    assert_eq!(
        hit(&canvas, &store, reconnect),
        HitTarget::Reconnect(edge, EdgeEndpoint::Source)
    );
    assert_eq!(hit(&canvas, &store, bend_pos), HitTarget::Bend(edge));
    assert_eq!(hit(&canvas, &store, label.unwrap()), HitTarget::Edge(edge));
    run_frame(&egui, raw_frame(0.1, vec![button(resize, true)]), |ui| {
        canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut draw));
    });
    run_frame(
        &egui,
        raw_frame(0.2, vec![Event::PointerMoved(resize + vec2(30.0, 20.0))]),
        |ui| {
            canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut draw));
        },
    );
    assert!(canvas.engine.presentation(&store).resizing_node.is_some());
}

#[test]
fn measured_port_moves_and_disappearing_port_clears_anchor_in_the_same_frame() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(
        Node::new("source", CanvasPoint::new(70.0, 80.0), ())
            .with_fixed_size(CanvasSize::new(160.0, 128.0)),
    );
    let b = graph.add_node(
        Node::new("target", CanvasPoint::new(390.0, 80.0), ())
            .with_fixed_size(CanvasSize::new(120.0, 128.0)),
    );
    let output = graph.add_port(Port::new(a, "out", PortDirection::Out));
    let input = graph.add_port(Port::new(b, "in", PortDirection::In));
    let edge =
        graph.add_edge(Edge::between_ports(a, output, b, input).with_route(EdgeRoute::Straight));
    let mut store = GraphStore::new(graph);
    let revisions = store.revisions();
    let mut canvas = FlowCanvasState::default().with_workflow_preset();
    let egui = egui::Context::default();
    for (step, offset, unreported, expected_y) in [
        (0, Some(20.0), false, 100.0),
        (1, Some(101.0), false, 181.0),
        (2, None, true, 181.0),
        (3, None, false, 144.0),
    ] {
        run_frame(&egui, raw_frame(f64::from(step) * 0.1, Vec::new()), |ui| {
            let mut draw =
                |ui: &mut egui::Ui, store: &GraphStore, ctx: &mut NodeRenderContext<'_>| {
                    card(ui, store, ctx);
                    if ctx.id() == a {
                        if let Some(y) = offset {
                            let socket = ctx.rect.right_top() + vec2(-4.0, y);
                            ctx.track_port(
                                ui,
                                output,
                                HandlePosition::Right,
                                Rect::from_center_size(socket, Vec2::splat(8.0)),
                            );
                        } else if unreported {
                            ctx.skip_port_measurement();
                        }
                    }
                };
            canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut draw));
        });
        let view = canvas.engine.view();
        assert_eq!(
            view.edge_route(edge).unwrap().endpoints.source.point.y,
            expected_y
        );
        assert_eq!(view.port_geometry(output).is_none(), step == 3);
    }
    assert_ne!(
        hit(&canvas, &store, pos2(226.0, 181.0)),
        HitTarget::Port(output)
    );
    assert_eq!(store.revisions(), revisions);
}

#[test]
fn overlapping_hover_toolbar_receives_click_above_selection() {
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
        (selection.intersect(hover), selection_clicked, hover_clicked)
    };
    let (overlap, _, _) = step(0., vec![Event::PointerMoved(pos2(280., 65.))]);
    assert!(overlap.is_positive());
    let pos = overlap.center();
    step(0.1, vec![Event::PointerMoved(pos)]);
    step(0.2, vec![button(pos, true)]);
    assert_eq!(step(0.3, vec![button(pos, false)]), (overlap, false, true));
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
fn lost_capture_and_window_focus_cancel_a_drag_without_committing() {
    let mut store = GraphStore::default();
    let initial = CanvasPoint::new(80.0, 100.0);
    let node = store
        .add_node(Node::new("card", initial, ()).with_fixed_size(CanvasSize::new(140.0, 80.0)))
        .unwrap();
    let mut canvas = FlowCanvasState::default();
    let egui = egui::Context::default();
    let start = pos2(120.0, 135.0);
    let end = pos2(350.0, 315.0);
    let revisions = store.revisions();
    step_canvas(&egui, &mut canvas, &mut store, 0.0, Vec::new());
    for (i, lose_focus) in [false, true].into_iter().enumerate() {
        let time = (i + 1) as f64;
        step_canvas(
            &egui,
            &mut canvas,
            &mut store,
            time,
            vec![button(start, true)],
        );
        step_canvas(
            &egui,
            &mut canvas,
            &mut store,
            time + 0.1,
            vec![Event::PointerMoved(end)],
        );
        assert!(
            canvas
                .engine
                .presentation(&store)
                .dragging_nodes
                .contains(&node)
        );
        let mut events = vec![button(end, false)];
        if lose_focus {
            events.insert(0, Event::WindowFocused(false));
        }
        run_frame(&egui, raw_frame(time + 0.2, events), |ui| {
            if !lose_focus {
                ui.ctx().set_dragged_id(egui::Id::unique("other-widget"));
            }
            let response = canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut card));
            assert!(!response.changed);
            assert!(
                !response
                    .events
                    .iter()
                    .any(|e| matches!(e, CanvasEvent::DropCommitted { .. }))
            );
        });
        egui.stop_dragging();
        assert!(canvas.engine.captured_button().is_none());
        assert_eq!(store.graph().nodes[&node].pos, initial);
        assert_eq!(store.revisions(), revisions);
    }
}

#[test]
fn minimap_paint_keeps_the_projection_frozen_through_the_drag() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(
        Node::new("near", CanvasPoint::new(100.0, 110.0), ())
            .with_fixed_size(CanvasSize::new(140.0, 80.0)),
    );
    graph.add_node(
        Node::new("far", CanvasPoint::new(1_900.0, 700.0), ())
            .with_fixed_size(CanvasSize::new(140.0, 80.0)),
    );
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default()
        .with_appearance(CanvasAppearance::default().with_minimap(MiniMapPlacement::TopLeft));
    let egui = egui::Context::default();
    let mut step = |time, events| {
        let output = run_frame(&egui, raw_frame(time, events), |ui| {
            let mut style = |_: &GraphStore, item: jellyflow_egui::MiniMapNodeTarget| {
                if item.node == a {
                    jellyflow_egui::MiniMapNodeStyle::default().with_fill(Color32::MAGENTA)
                } else {
                    jellyflow_egui::MiniMapNodeStyle::default()
                }
            };
            let mut render_card = card;
            let mut cb = FlowCanvasCallbacks::new(&mut render_card);
            cb.minimap_style = Some(&mut style);
            canvas.show(ui, &mut store, &mut cb);
        });
        let reported = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Rect(rect) if rect.fill == Color32::MAGENTA => Some(rect.rect),
                _ => None,
            })
            .unwrap();
        (reported, canvas.engine.viewport().pan)
    };
    let (original, initial_pan) = step(0.0, Vec::new());
    assert!(original.left() < 160.0 && original.top() < 100.0);
    let assert_frozen = |rect: Rect| {
        assert!(rect.min.distance(original.min) < 0.01);
        assert!(rect.max.distance(original.max) < 0.01);
    };
    let click = pos2(60.0, 55.0);
    assert_frozen(step(0.1, vec![Event::PointerMoved(click), button(click, true)]).0);
    let end = pos2(153.0, 55.0);
    let (during_drag, pan) = step(0.2, vec![Event::PointerMoved(end)]);
    assert_frozen(during_drag);
    assert_ne!(pan, initial_pan);
    let (after_drag, final_pan) = step(0.3, vec![button(end, false)]);
    assert!(after_drag.min.distance(original.min) > 0.5);
    assert_eq!(final_pan, pan);
}

#[test]
fn drag_card_unless_editing_lets_an_editor_select_text() {
    let mut graph: Graph = Graph::new();
    let initial = CanvasPoint::new(75.0, 110.0);
    let node = graph
        .add_node(Node::new("note", initial, ()).with_fixed_size(CanvasSize::new(280.0, 75.0)));
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default().with_spatial_preset();
    assert_eq!(
        canvas.engine.profile().text,
        TextDragPolicy::DragCardUnlessEditing
    );
    let egui = egui::Context::default();
    let step = |canvas: &mut FlowCanvasState, store: &mut GraphStore, time, events| {
        let mut extent = Rect::NOTHING;
        run_frame(&egui, raw_frame(time, events), |ui| {
            let mut draw = |ui: &mut egui::Ui, _: &GraphStore, ctx: &mut NodeRenderContext<'_>| {
                extent = ctx
                    .selectable_text(ui, "This is the selected passage from a study note.")
                    .rect;
            };
            canvas.show(ui, store, &mut FlowCanvasCallbacks::new(&mut draw));
        });
        extent
    };
    let extent = step(&mut canvas, &mut store, 0.0, Vec::new());
    let start = extent.left_center() + vec2(6.0, 0.0);
    let end = start + vec2(85.0, 40.0);
    step(
        &mut canvas,
        &mut store,
        0.1,
        vec![Event::PointerMoved(start), button(start, true)],
    );
    step(&mut canvas, &mut store, 0.2, vec![Event::PointerMoved(end)]);
    step(&mut canvas, &mut store, 0.3, vec![button(end, false)]);
    let moved = initial + CanvasPoint::new(85.0, 40.0);
    assert_eq!(store.graph().nodes[&node].pos, moved);
    let text_selection = egui.plugin::<egui::text_selection::LabelSelectionState>();
    assert!(!text_selection.lock().has_selection());

    canvas.set_editing_node(Some(node));
    let extent = step(&mut canvas, &mut store, 0.4, Vec::new());
    let start = extent.left_center() + vec2(6.0, 0.0);
    let end = start + vec2(85.0, 0.0);
    step(
        &mut canvas,
        &mut store,
        0.5,
        vec![Event::PointerMoved(start), button(start, true)],
    );
    step(&mut canvas, &mut store, 0.6, vec![Event::PointerMoved(end)]);
    step(&mut canvas, &mut store, 0.7, vec![button(end, false)]);
    assert_eq!(store.graph().nodes[&node].pos, moved);
    assert!(text_selection.lock().has_selection());
}

#[test]
fn only_the_focused_canvas_consumes_delete_and_undo() {
    let egui = egui::Context::default();
    let mut canvases = [FlowCanvasState::default(), FlowCanvasState::default()];
    let mut stores = [GraphStore::default(), GraphStore::default()];
    let ids: Vec<_> = stores
        .iter_mut()
        .map(|store| {
            store
                .add_node(
                    Node::new("card", CanvasPoint::new(60.0, 80.0), ())
                        .with_fixed_size(CanvasSize::new(140.0, 80.0)),
                )
                .unwrap()
        })
        .collect();
    let mut step = |time, events| {
        let mut changed = [false; 2];
        run_frame(&egui, raw_frame(time, events), |ui| {
            for (column, (canvas, store)) in canvases.iter_mut().zip(&mut stores).enumerate() {
                let min = pos2(320.0 * column as f32, 0.0);
                let mut child = ui.new_child(
                    egui::UiBuilder::new()
                        .id_salt(column)
                        .max_rect(Rect::from_min_size(min, vec2(320.0, 480.0))),
                );
                changed[column] = canvas
                    .show(&mut child, store, &mut FlowCanvasCallbacks::new(&mut card))
                    .changed;
            }
        });
        let present = [
            stores[0].graph().nodes.contains_key(&ids[0]),
            stores[1].graph().nodes.contains_key(&ids[1]),
        ];
        (changed, present)
    };
    step(0.0, Vec::new());
    let right = pos2(415.0, 110.0);
    let left = pos2(95.0, 110.0);
    for (index, click) in [right, left].into_iter().enumerate() {
        let time = f64::from(index as u32) * 0.5;
        step(
            time + 0.05,
            vec![
                Event::PointerMoved(click),
                button(click, true),
                button(click, false),
            ],
        );
    }
    let (changed, present) = step(
        0.7,
        vec![
            Event::PointerMoved(right),
            key(Key::Delete, Modifiers::NONE, true),
        ],
    );
    assert_eq!(changed, [true, false]);
    assert_eq!(present, [false, true]);
    assert!(!egui.input(|i| i.key_pressed(Key::Delete)));
    let (changed, present) = step(0.8, vec![key(Key::Z, Modifiers::COMMAND, true)]);
    assert_eq!(changed, [true, false]);
    assert_eq!(present, [true, true]);
    assert!(!egui.input(|i| i.key_pressed(Key::Z)));
    let (changed, present) = step(
        0.9,
        vec![
            button(right, true),
            key(Key::Delete, Modifiers::NONE, true),
            button(right, false),
        ],
    );
    assert_eq!(changed, [false, true]);
    assert_eq!(present, [true, false]);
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
    let mut canvas = FlowCanvasState::default().with_spatial_preset();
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
fn clipboard_paste_uses_one_fixed_step_per_press_and_empty_keeps_selection() {
    let mut graph: Graph = Graph::new();
    let initial = CanvasPoint::new(80.0, 110.0);
    let original = graph
        .add_node(Node::new("card", initial, ()).with_fixed_size(CanvasSize::new(140.0, 80.0)));
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default();
    let egui = egui::Context::default();
    let pos = pos2(120.0, 150.0);
    step_canvas(&egui, &mut canvas, &mut store, 0.0, Vec::new());
    step_canvas(
        &egui,
        &mut canvas,
        &mut store,
        0.1,
        vec![button(pos, true), button(pos, false)],
    );
    let before = store.revisions();
    let empty = step_canvas(
        &egui,
        &mut canvas,
        &mut store,
        0.2,
        vec![
            Event::Paste(String::new()),
            key(Key::V, Modifiers::COMMAND, false),
        ],
    );
    assert!(!empty.changed);
    assert!(empty.events.is_empty());
    assert_eq!(store.revisions(), before);
    assert!(canvas.engine.view().selection().nodes.contains(&original));
    step_canvas(&egui, &mut canvas, &mut store, 0.3, vec![Event::Copy]);

    let first = step_canvas(
        &egui,
        &mut canvas,
        &mut store,
        0.4,
        vec![key(Key::V, Modifiers::COMMAND, true)],
    );
    assert!(!first.changed);
    let echo = step_canvas(
        &egui,
        &mut canvas,
        &mut store,
        0.45,
        vec![Event::Paste("system clipboard".into())],
    );
    assert!(!echo.changed);
    let request = echo.paste_request.unwrap();
    assert_eq!(request.text.as_deref(), Some("system clipboard"));
    assert!(request.has_graph_clipboard);
    assert_eq!(store.graph().nodes.len(), 1);
    let released = step_canvas(
        &egui,
        &mut canvas,
        &mut store,
        0.5,
        vec![key(Key::V, Modifiers::COMMAND, false)],
    );
    assert!(!released.changed);
    let first = step_canvas(
        &egui,
        &mut canvas,
        &mut store,
        0.55,
        vec![
            key(Key::V, Modifiers::COMMAND, true),
            key(Key::V, Modifiers::COMMAND, false),
        ],
    );
    assert!(first.changed);
    let second = step_canvas(
        &egui,
        &mut canvas,
        &mut store,
        0.6,
        vec![
            Event::Paste(String::new()),
            key(Key::V, Modifiers::COMMAND, false),
        ],
    );
    assert!(second.changed);
    // egui-winit reports only the release when the OS clipboard has no contents.
    let third = step_canvas(
        &egui,
        &mut canvas,
        &mut store,
        0.7,
        vec![key(Key::V, Modifiers::COMMAND, false)],
    );
    assert!(third.changed);
    assert_eq!(store.graph().nodes.len(), 4);
    for offset in [0.0, 24.0, 48.0, 72.0] {
        assert!(
            store
                .graph()
                .nodes
                .values()
                .any(|node| node.pos == initial + CanvasPoint::new(offset, offset))
        );
    }
    let selection = &canvas.engine.view().selection().nodes;
    assert_eq!(selection.len(), 1);
    assert_eq!(
        store.graph().nodes[selection.first().unwrap()].pos,
        initial + CanvasPoint::new(72.0, 72.0)
    );
}

fn store_with_graph_clipboard() -> GraphStore {
    let mut graph = Graph::new();
    let node = graph.add_node(
        Node::new("card", CanvasPoint::new(60.0, 80.0), ())
            .with_fixed_size(CanvasSize::new(140.0, 80.0)),
    );
    let mut store = GraphStore::new(graph);
    assert!(store.copy_to_clipboard([node]));
    store
}

#[test]
fn physical_paste_release_stays_with_the_original_canvas() {
    for (press, command_start) in [
        (Some(key(Key::V, Modifiers::COMMAND, true)), true),
        (Some(Event::Paste("clipboard text".into())), true),
        (Some(Event::Paste("clipboard text".into())), false),
        (
            Some(Event::PasteImage(std::sync::Arc::new(
                egui::ColorImage::filled([1, 1], Color32::WHITE),
            ))),
            true,
        ),
        (None, true),
    ] {
        let ctx = egui::Context::default();
        let mut canvases = [FlowCanvasState::default(), FlowCanvasState::default()];
        let mut stores = [store_with_graph_clipboard(), store_with_graph_clipboard()];
        let left = pos2(90.0, 110.0);
        let right = pos2(410.0, 110.0);
        let mut step =
            |time, events| step_split_canvases(&ctx, &mut canvases, &mut stores, time, events);
        step(0.0, vec![]);
        let focus = step(
            0.1,
            vec![
                Event::PointerMoved(left),
                button(left, true),
                button(left, false),
            ],
        );
        assert!(focus[0].response.has_focus());
        let mut pressed: Vec<_> = command_start
            .then_some(Event::ModifiersChanged(Modifiers::COMMAND))
            .into_iter()
            .collect();
        pressed.extend(press.clone());
        let responses = step(0.2, pressed);
        assert_eq!(
            responses[0].paste_request.is_some(),
            matches!(press, Some(Event::Paste(_) | Event::PasteImage(_)))
        );
        assert_eq!(responses.map(|r| r.changed), [false, false]);

        let focus = step(
            0.3,
            vec![
                Event::PointerMoved(right),
                button(right, true),
                button(right, false),
            ],
        );
        assert!(focus[1].response.has_focus());
        if command_start && press.is_some() {
            let echo = step(0.4, vec![Event::Paste("clipboard echo".into())]);
            assert!(echo.iter().all(|r| !r.changed && r.paste_request.is_none()));
        } else {
            step(0.4, vec![]);
        }
        assert_eq!(
            step(0.5, vec![key(Key::V, Modifiers::COMMAND, false)]).map(|r| r.changed),
            [false, false],
        );
        assert_eq!(
            step(
                0.6,
                vec![
                    key(Key::V, Modifiers::COMMAND, true),
                    key(Key::V, Modifiers::COMMAND, false)
                ]
            )
            .map(|r| r.changed),
            [false, true],
        );
        assert_eq!(stores[0].graph().nodes.len(), 1);
        assert_eq!(stores[1].graph().nodes.len(), 2);
        assert!(stores[1].undo());
        assert!(!stores[1].can_undo());
    }
}

#[test]
fn paste_release_cannot_paste_into_a_replacement_document() {
    for (press, pasted) in [
        (Event::Paste("clipboard text".into()), true),
        (Event::ModifiersChanged(Modifiers::COMMAND), false),
    ] {
        let ctx = egui::Context::default();
        let mut canvases = [FlowCanvasState::default(), FlowCanvasState::default()];
        let mut stores = [store_with_graph_clipboard(), store_with_graph_clipboard()];
        let click = pos2(410.0, 110.0);
        let mut step = |stores: &mut [GraphStore; 2], time, events| {
            step_split_canvases(&ctx, &mut canvases, stores, time, events)
        };
        step(&mut stores, 0.0, vec![]);
        step(
            &mut stores,
            0.1,
            vec![
                Event::PointerMoved(click),
                button(click, true),
                button(click, false),
            ],
        );
        assert_eq!(
            step(&mut stores, 0.2, vec![press])[1]
                .paste_request
                .is_some(),
            pasted
        );

        // The first canvas observes the release before the focused canvas mounts its new document.
        let original = std::mem::replace(&mut stores[1], store_with_graph_clipboard());
        let before = stores[1].revisions();
        let [_, released] = step(
            &mut stores,
            0.3,
            vec![key(Key::V, Modifiers::COMMAND, false)],
        );
        assert!(released.response.has_focus());
        assert!(
            !released.changed
                && !released.events.iter().any(|event| {
                    matches!(
                        event,
                        CanvasEvent::ClipboardPasted { .. } | CanvasEvent::MutationRejected(_)
                    )
                }),
            "unexpected release events: {:?}",
            released.events,
        );
        assert_eq!(stores[1].revisions(), before);
        assert_eq!(stores[1].graph().nodes.len(), 1);
        assert!(!stores[1].can_undo());
        assert_eq!(original.graph().nodes.len(), 1);
    }
}

#[test]
fn standalone_paste_events_each_work_without_key_events() {
    let ctx = egui::Context::default();
    let mut canvas = FlowCanvasState::default();
    let mut store = store_with_graph_clipboard();
    let click = pos2(90.0, 110.0);
    let mut step = |time, events| step_canvas(&ctx, &mut canvas, &mut store, time, events);
    step(0.0, vec![]);
    step(
        0.1,
        vec![
            Event::PointerMoved(click),
            button(click, true),
            button(click, false),
        ],
    );
    step(
        0.15,
        vec![
            key(Key::V, Modifiers::NONE, true),
            key(Key::V, Modifiers::NONE, false),
        ],
    );
    let text = Event::Paste("standalone paste".into());
    let result = step(0.2, vec![text.clone(), text]);
    assert!(!result.changed);
    let request = result.paste_request.unwrap();
    assert_eq!(request.text.as_deref(), Some("standalone paste"));
    assert_eq!(result.additional_paste_requests, [request]);
    let image = Event::PasteImage(std::sync::Arc::new(egui::ColorImage::filled(
        [1, 1],
        Color32::WHITE,
    )));
    let mixed = step(
        0.3,
        vec![
            Event::ModifiersChanged(Modifiers::COMMAND),
            Event::Paste(String::new()),
            Event::Paste("caption".into()),
            image,
        ],
    );
    assert!(!mixed.changed);
    assert_eq!(
        mixed.paste_request.unwrap().text.as_deref(),
        Some("caption")
    );
    assert!(mixed.additional_paste_requests[0].has_image);
    assert_eq!(mixed.paste_images[0].pixels(), &[Color32::WHITE]);
    assert!(!step(0.4, vec![key(Key::V, Modifiers::COMMAND, false)]).changed);
    for (time, mods, text) in [
        (0.5, Modifiers::COMMAND, "keyboard paste"),
        (0.6, Modifiers::NONE, "standalone paste after Command"),
    ] {
        let response = step(
            time,
            vec![Event::ModifiersChanged(mods), Event::Paste(text.into())],
        );
        assert_eq!(response.paste_request.unwrap().text.as_deref(), Some(text));
    }
    assert_eq!(store.graph().nodes.len(), 1);
}

#[test]
fn back_to_content_finds_a_visible_card_when_a_full_fit_would_land_in_a_gap() {
    let mut graph: Graph = Graph::new();
    let near = CanvasPoint::new(12_000.0, 1_500.0);
    for pos in [near, CanvasPoint::new(50_000.0, 1_500.0)] {
        graph.add_node(Node::new("card", pos, ()).with_fixed_size(CanvasSize::new(140.0, 80.0)));
    }
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default();
    let egui = egui::Context::default();
    step_canvas(&egui, &mut canvas, &mut store, 0.0, Vec::new());
    assert!(!canvas.has_visible_nodes(&store));
    assert!(canvas.is_content_offscreen(&store));
    assert!(canvas.back_to_content(&store, 32.0, None));
    assert!(canvas.has_visible_nodes(&store));
    assert!(!canvas.is_content_offscreen(&store));
    let point = canvas
        .engine
        .viewport()
        .screen_point_for_canvas(near)
        .unwrap();
    assert!(point.x > 0.0 && point.x < 640.0 && point.y > 0.0 && point.y < 480.0);

    let empty: GraphStore = GraphStore::default();
    assert!(!canvas.has_visible_nodes(&empty));
    assert!(!canvas.is_content_offscreen(&empty));
    assert!(!canvas.back_to_content(&empty, 32.0, None));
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
    let mut profile = *canvas.engine.profile();
    profile.scene.compact_zoom = Some(0.8);
    profile.scene.overview_zoom = Some(0.4);
    canvas.engine.set_profile(profile);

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
    let route = canvas.engine.view().edge_route(edge).unwrap();
    assert_eq!(
        canvas.engine.view().node_size(left),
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
        canvas
            .engine
            .set_viewport(ViewportTransform::new(CanvasPoint::default(), zoom).unwrap());
        let _ = run_frame(&egui, raw_frame(0.1, Vec::new()), |ui| {
            canvas.show(ui, &mut store, &mut callbacks);
        });
        // Canonical measurements stay strictly protected in Compact and Overview LOD.
        assert_eq!(
            canvas.engine.view().node_size(left),
            Some(CanvasSize::new(120.0, 95.0))
        );
        assert_eq!(
            canvas
                .engine
                .view()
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
fn unfocused_canvas_pauses_layout_animation_without_scheduling_repaints() {
    let ctx = egui::Context::default();
    let mut store = store_with_graph_clipboard();
    let node = *store.graph().nodes.keys().next().unwrap();
    let mut canvas = FlowCanvasState::default();
    let step = |canvas: &mut FlowCanvasState, store: &mut GraphStore, time, focused| {
        let mut raw = raw_frame(time, Vec::new());
        raw.focused = focused;
        let out = run_frame(&ctx, raw, |ui| {
            canvas.show(ui, store, &mut FlowCanvasCallbacks::new(&mut card));
        });
        out.viewport_output[&egui::ViewportId::ROOT].repaint_delay
    };
    step(&mut canvas, &mut store, 0.0, true);
    let before = canvas.capture_layout_snapshot(&store);
    store
        .move_nodes([(node, CanvasPoint::new(260.0, 220.0))])
        .unwrap();
    assert!(canvas.animate_layout_from(&before, &store));
    assert!(step(&mut canvas, &mut store, 0.02, true).is_zero());
    let paused = canvas.engine.presentation(&store).node_visual_overrides[&node];
    step(&mut canvas, &mut store, 0.1, false);
    step(&mut canvas, &mut store, 0.2, false);
    let delay = step(&mut canvas, &mut store, 0.3, false);
    assert!(
        delay.as_secs_f32() > 1.0,
        "unfocused canvas repainted in {delay:?}"
    );
    assert!(canvas.engine.needs_tick());
    assert_eq!(
        canvas.engine.presentation(&store).node_visual_overrides[&node],
        paused
    );

    assert!(step(&mut canvas, &mut store, 0.4, true).is_zero());
    for frame in 1..=10 {
        step(&mut canvas, &mut store, 0.4 + f64::from(frame) * 0.05, true);
    }
    assert!(!canvas.engine.needs_tick());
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

    // F2 requests an editor. Only mounting it pauses canvas shortcuts.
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
    assert_eq!(canvas.editing_node(), None);
    canvas.set_editing_node(Some(root));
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
    assert_eq!(canvas.engine.viewport(), bm.viewport);

    // Branch fold + unfold triggers spawn animation.
    assert!(canvas.toggle_view_collapsed(&store, root));
    assert!(!canvas.engine.view().is_node_effectively_visible(child));
    assert!(canvas.toggle_view_collapsed(&store, root));
    assert!(canvas.engine.view().is_node_effectively_visible(child));
    assert!(canvas.engine.needs_tick());

    // Emphasis + atomic Mute/Lock + DissolveNode helpers.
    canvas.set_emphasis_mode(EmphasisMode::custom_nodes([root]));
    assert!(matches!(
        canvas.engine.set_nodes_muted(&mut store, vec![child], true),
        ApplyOutcome::Applied(_)
    ));
    assert!(store.graph().nodes[&child].muted);
    assert!(matches!(
        canvas
            .engine
            .set_nodes_locked(&mut store, vec![child], true),
        ApplyOutcome::Applied(_)
    ));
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
    assert!(matches!(
        canvas.engine.dissolve_node(&mut store, mid),
        ApplyOutcome::Applied(_)
    ));
    assert!(!store.graph().nodes.contains_key(&mid));
    assert_eq!(store.graph().edges.len(), 1);
}

#[test]
fn selectable_text_and_nodrag_buttons_do_not_drag_or_select_parent_card() {
    let mut graph: Graph = Graph::new();
    let card = graph.add_node(
        Node::new("card", CanvasPoint::new(80.0, 80.0), ())
            .with_sizing(jellyflow::NodeSizing::fixed_width(240.0)),
    );
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default()
        .with_mindmap_preset()
        .with_appearance(CanvasAppearance::default().with_grid(GridStyle::None));
    let mut profile = *canvas.engine.profile();
    profile.text = TextDragPolicy::SelectText;
    canvas.engine.set_profile(profile);
    let egui = egui::Context::default();

    struct StepOut {
        header: Rect,
        excerpt: Rect,
        btn: Rect,
        clicked: bool,
    }

    fn step_card(
        egui: &egui::Context,
        canvas: &mut FlowCanvasState,
        store: &mut GraphStore,
        time: f64,
        events: Vec<Event>,
    ) -> StepOut {
        let mut out = StepOut {
            header: Rect::NOTHING,
            excerpt: Rect::NOTHING,
            btn: Rect::NOTHING,
            clicked: false,
        };
        let mut draw = |ui: &mut egui::Ui, _: &GraphStore, ctx: &mut NodeRenderContext<'_>| {
            egui::Frame::new().inner_margin(8.0).show(ui, |ui| {
                ui.set_width(224.0);
                let h = ctx.label(ui, "Drag Header Title");
                out.header = h.rect;
                let ex = ctx.selectable_text(ui, "Selectable quote excerpt text inside card.");
                out.excerpt = ex.rect;
                let btn = ui.button("#Core");
                ctx.nodrag(btn.rect);
                out.btn = btn.rect;
                if btn.clicked() {
                    out.clicked = true;
                }
            });
        };
        let mut cb = FlowCanvasCallbacks::new(&mut draw);
        let _ = run_frame(egui, raw_frame(time, events), |ui| {
            canvas.show(ui, store, &mut cb);
        });
        out
    }

    // Frame 0 measures card and populates `last_nodrag_rects`.
    let f0 = step_card(&egui, &mut canvas, &mut store, 0.0, Vec::new());
    assert!(f0.header.is_positive());
    assert!(f0.excerpt.is_positive());
    assert!(f0.btn.is_positive());
    let initial_pos = store.graph().nodes[&card].pos;

    // 1. Clicking a `nodrag` button triggers the button WITHOUT selecting or dragging the card.
    let _ = step_card(
        &egui,
        &mut canvas,
        &mut store,
        0.05,
        vec![
            Event::PointerMoved(f0.btn.center()),
            Event::PointerButton {
                pos: f0.btn.center(),
                button: PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
        ],
    );
    let f2 = step_card(
        &egui,
        &mut canvas,
        &mut store,
        0.10,
        vec![Event::PointerButton {
            pos: f0.btn.center(),
            button: PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        }],
    );
    assert!(f2.clicked, "nodrag button must fire click");
    assert!(
        canvas.engine.view().selection().is_empty(),
        "clicking a nodrag child button must not select the parent card"
    );
    assert_eq!(store.graph().nodes[&card].pos, initial_pos);

    // 2. Dragging across `selectable_text` selects text WITHOUT dragging the card.
    let sel_start = pos2(f0.excerpt.left() + 4.0, f0.excerpt.center().y);
    let sel_end = pos2(f0.excerpt.right() - 4.0, f0.excerpt.center().y);
    let _ = step_card(
        &egui,
        &mut canvas,
        &mut store,
        0.15,
        vec![
            Event::PointerMoved(sel_start),
            Event::PointerButton {
                pos: sel_start,
                button: PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
        ],
    );
    let _ = step_card(
        &egui,
        &mut canvas,
        &mut store,
        0.20,
        vec![Event::PointerMoved(sel_end)],
    );
    let _ = step_card(
        &egui,
        &mut canvas,
        &mut store,
        0.25,
        vec![Event::PointerButton {
            pos: sel_end,
            button: PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        }],
    );
    assert_eq!(
        store.graph().nodes[&card].pos,
        initial_pos,
        "dragging selectable excerpt text must not move the parent card"
    );
    assert!(
        egui.plugin::<egui::text_selection::LabelSelectionState>()
            .lock()
            .has_selection(),
        "dragging across selectable_text must produce an active egui text selection"
    );

    // 3. Pressing Escape clears the active text selection first.
    let _ = step_card(
        &egui,
        &mut canvas,
        &mut store,
        0.30,
        vec![Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
    );
    assert!(
        !egui
            .plugin::<egui::text_selection::LabelSelectionState>()
            .lock()
            .has_selection(),
        "Escape must clear active label text selection"
    );

    // 4. Dragging the non-selectable header label moves the card cleanly.
    let drag_start = f0.header.center();
    let drag_end = drag_start + vec2(60.0, 40.0);
    let _ = step_card(
        &egui,
        &mut canvas,
        &mut store,
        0.35,
        vec![
            Event::PointerMoved(drag_start),
            Event::PointerButton {
                pos: drag_start,
                button: PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
        ],
    );
    let _ = step_card(
        &egui,
        &mut canvas,
        &mut store,
        0.40,
        vec![Event::PointerMoved(drag_end)],
    );
    let _ = step_card(
        &egui,
        &mut canvas,
        &mut store,
        0.45,
        vec![Event::PointerButton {
            pos: drag_end,
            button: PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        }],
    );
    let moved_pos = store.graph().nodes[&card].pos;
    assert!(
        (moved_pos.x - (initial_pos.x + 60.0)).abs() < 2.0
            && (moved_pos.y - (initial_pos.y + 40.0)).abs() < 2.0,
        "dragging card header must move node by (60, 40), got {moved_pos:?} from {initial_pos:?}"
    );
}

#[test]
fn center_on_and_minimap_click_center_target_world_point() {
    let mut graph: Graph = Graph::new();
    let _near = graph.add_node(
        Node::new("n", CanvasPoint::new(0.0, 0.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 60.0)),
    );
    let _far = graph.add_node(
        Node::new("n", CanvasPoint::new(2000.0, 1200.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 60.0)),
    );
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default().with_appearance(
        CanvasAppearance::default()
            .with_minimap(jellyflow_egui::MiniMapPlacement::BottomRight)
            .with_minimap_style(
                jellyflow_egui::MiniMapStyle::default().with_size(vec2(160.0, 100.0)),
            ),
    );
    let egui = egui::Context::default();
    let mut draw = |ui: &mut egui::Ui, _: &GraphStore, ctx: &mut NodeRenderContext<'_>| {
        ui.allocate_exact_size(vec2(100.0, 60.0) * ctx.zoom, Sense::hover());
    };

    let _ = run_frame(&egui, raw_frame(0.0, Vec::new()), |ui| {
        let mut cb = FlowCanvasCallbacks::new(&mut draw);
        canvas.show(ui, &mut store, &mut cb);
    });

    // `center_on` places the target world coordinate exactly at the viewport center (320, 240).
    let target = CanvasPoint::new(2050.0, 1230.0);
    assert!(canvas.center_on(target, 1.0, None));
    let screen = canvas
        .engine
        .viewport()
        .screen_point_for_canvas(target)
        .unwrap();
    assert!(
        (screen.x - 320.0).abs() < 0.5 && (screen.y - 240.0).abs() < 0.5,
        "center_on should place {target:?} at viewport center (320, 240), got {screen:?}"
    );

    // Clicking the bottom-right corner of the minimap (near `_far` at (2000, 1200)) must pan
    // to positive world coordinates near `_far`, NOT inverted negative space.
    let mm_click = pos2(640.0 - 16.0 - 20.0, 480.0 - 16.0 - 18.0);
    let _ = run_frame(
        &egui,
        raw_frame(
            0.05,
            vec![
                Event::PointerMoved(mm_click),
                Event::PointerButton {
                    pos: mm_click,
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
                Event::PointerButton {
                    pos: mm_click,
                    button: PointerButton::Primary,
                    pressed: false,
                    modifiers: Modifiers::NONE,
                },
            ],
        ),
        |ui| {
            let mut cb = FlowCanvasCallbacks::new(&mut draw);
            canvas.show(ui, &mut store, &mut cb);
        },
    );
    let center_world = canvas
        .engine
        .viewport()
        .canvas_point_at_screen(jellyflow::ViewPoint::new(320.0, 240.0))
        .unwrap();
    assert!(
        center_world.x > 1200.0 && center_world.y > 700.0,
        "clicking near far-right node on minimap must center in positive far world space, got {center_world:?}"
    );
}

#[test]
fn minimap_hit_uses_the_current_viewport_size_and_placement() {
    let ctx = egui::Context::default();
    let mut store = store_with_graph_clipboard();
    let mut canvas = FlowCanvasState::default().with_appearance(
        CanvasAppearance::default()
            .with_minimap(MiniMapPlacement::BottomRight)
            .with_minimap_style(
                jellyflow_egui::MiniMapStyle::default()
                    .with_size(vec2(160.0, 100.0))
                    .with_min_viewport(vec2(560.0, 300.0)),
            ),
    );
    let mut step = |canvas: &mut FlowCanvasState, time, width, click: Option<Pos2>| {
        let events = click.map_or_else(Vec::new, |pos| {
            vec![
                Event::PointerMoved(pos),
                button(pos, true),
                button(pos, false),
            ]
        });
        let mut raw = raw_frame(time, events);
        raw.screen_rect = Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 480.0)));
        run_frame(&ctx, raw, |ui| {
            canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut card));
        });
        canvas.engine.viewport()
    };
    let initial = step(&mut canvas, 0.0, 640.0, None);
    assert_eq!(
        step(&mut canvas, 0.2, 500.0, Some(pos2(490.0, 420.0))),
        initial
    );

    let top_left = pos2(35.0, 45.0);
    canvas.appearance.minimap = MiniMapPlacement::TopLeft;
    let after_left_click = step(&mut canvas, 0.4, 640.0, Some(top_left));
    assert_ne!(after_left_click.pan, initial.pan);

    canvas.appearance.minimap = MiniMapPlacement::TopRight;
    assert_eq!(
        step(&mut canvas, 0.6, 640.0, Some(top_left)),
        after_left_click
    );
    assert_ne!(
        step(&mut canvas, 0.8, 640.0, Some(pos2(600.0, 45.0))).pan,
        after_left_click.pan
    );
}

#[test]
fn external_drag_and_drop_emits_splice_edge_or_canvas_drop_with_preview() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(
        Node::new("a", CanvasPoint::new(40.0, 120.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 60.0)),
    );
    let b = graph.add_node(
        Node::new("b", CanvasPoint::new(340.0, 120.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 60.0)),
    );
    let edge = graph.add_edge(Edge::between_nodes(a, b).with_route(EdgeRoute::Straight));
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default().with_shader_graph_preset();
    let egui = egui::Context::default();
    let mut draw = |ui: &mut egui::Ui, _: &GraphStore, ctx: &mut NodeRenderContext<'_>| {
        ui.allocate_exact_size(vec2(100.0, 60.0) * ctx.zoom, Sense::hover());
    };

    // Frame 0 initializes viewport rect & routes.
    let _ = run_frame(&egui, raw_frame(0.0, Vec::new()), |ui| {
        let mut cb = FlowCanvasCallbacks::new(&mut draw);
        canvas.show(ui, &mut store, &mut cb);
    });

    // Begin external drag from a palette chip and drag right onto the midpoint of `edge` (240, 150).
    canvas.begin_external_drag(jellyflow_egui::ExternalDragPayload::new(
        "mul",
        "Multiply (f32)",
    ));
    let mid = pos2(240.0, 150.0);
    let _ = run_frame(
        &egui,
        raw_frame(
            0.05,
            vec![
                Event::PointerButton {
                    pos: pos2(10.0, 10.0),
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
                Event::PointerMoved(mid),
            ],
        ),
        |ui| {
            let mut cb = FlowCanvasCallbacks::new(&mut draw);
            canvas.show(ui, &mut store, &mut cb);
        },
    );
    assert!(
        canvas.engine.presentation(&store).drop_preview.is_some(),
        "hovering a wire during external drag must expose a live drop preview"
    );

    // Release primary button at edge midpoint -> emits authoritative ExternalDrop with SpliceEdge.
    let mut got_drop = None;
    let _ = run_frame(
        &egui,
        raw_frame(
            0.10,
            vec![Event::PointerButton {
                pos: mid,
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            }],
        ),
        |ui| {
            let mut cb = FlowCanvasCallbacks::new(&mut draw);
            got_drop = canvas.show(ui, &mut store, &mut cb).external_drop();
        },
    );
    let drop = got_drop.expect("releasing external drag over canvas must emit ExternalDrop");
    assert_eq!(drop.payload.id, "mul");
    assert!(
        matches!(drop.intent, jellyflow::DropIntent::SpliceEdge { edge: e, .. } if e == edge),
        "expected DropIntent::SpliceEdge on {edge:?}, got {:?}",
        drop.intent
    );
    assert!(canvas.active_external_drag().is_none());
}

#[test]
fn nodrag_response_fuzzy_edge_click_aligns_with_egui_interact_radius() {
    let mut graph: Graph = Graph::new();
    let _card = graph.add_node(
        Node::new("card", CanvasPoint::new(80.0, 80.0), ())
            .with_sizing(jellyflow::NodeSizing::fixed_width(220.0)),
    );
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default().with_mindmap_preset();
    let egui = egui::Context::default();

    let mut run_step = |time: f64, events: Vec<Event>| -> (Rect, bool) {
        let mut btn_rect = Rect::NOTHING;
        let mut clicked = false;
        let mut draw = |ui: &mut egui::Ui, _: &GraphStore, ctx: &mut NodeRenderContext<'_>| {
            egui::Frame::new().inner_margin(8.0).show(ui, |ui| {
                ui.set_width(200.0);
                let _ = ctx.label(ui, "Header");
                let btn = ui.small_button("− Fold");
                ctx.nodrag_response(&btn);
                btn_rect = btn.rect;
                if btn.clicked() {
                    clicked = true;
                }
                ui.add_space(12.0);
            });
        };
        let mut cb = FlowCanvasCallbacks::new(&mut draw);
        let _ = run_frame(&egui, raw_frame(time, events), |ui| {
            canvas.show(ui, &mut store, &mut cb);
        });
        (btn_rect, clicked)
    };

    let (btn_rect, _) = run_step(0.0, Vec::new());
    assert!(btn_rect.is_positive());

    // Click 3px below the visual bottom edge of `− Fold`: outside `btn_rect`,
    // yet inside egui's default 5px `interact_radius`.
    let edge_pt = pos2(btn_rect.center().x, btn_rect.bottom() + 3.0);
    assert!(!btn_rect.contains(edge_pt));
    let _ = run_step(
        0.05,
        vec![
            Event::PointerMoved(edge_pt),
            Event::PointerButton {
                pos: edge_pt,
                button: PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
        ],
    );
    let (_, clicked) = run_step(
        0.10,
        vec![Event::PointerButton {
            pos: edge_pt,
            button: PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        }],
    );
    assert!(
        clicked,
        "clicking 3px below − Fold within interact_radius must trigger the button click"
    );
    assert!(
        canvas.engine.view().selection().is_empty(),
        "fuzzy edge click on − Fold must not leak selection onto the parent card"
    );
}

#[test]
fn multi_touch_pan_and_pinch_zoom_suppress_single_pointer_drag() {
    let mut graph: Graph = Graph::new();
    let card = graph.add_node(
        Node::new("card", CanvasPoint::new(180.0, 150.0), ())
            .with_fixed_size(CanvasSize::new(140.0, 80.0)),
    );
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default().with_shader_graph_preset();
    let egui = egui::Context::default();
    fn step(
        egui: &egui::Context,
        canvas: &mut FlowCanvasState,
        store: &mut GraphStore,
        time: f64,
        events: Vec<Event>,
    ) -> Vec<CanvasEvent> {
        let mut result = Vec::new();
        let mut draw = |ui: &mut egui::Ui, _: &GraphStore, ctx: &mut NodeRenderContext<'_>| {
            ui.allocate_exact_size(vec2(140.0, 80.0) * ctx.zoom, Sense::hover());
        };
        let _ = run_frame(egui, raw_frame(time, events), |ui| {
            let mut cb = FlowCanvasCallbacks::new(&mut draw);
            result = canvas.show(ui, store, &mut cb).events;
        });
        result
    }

    step(&egui, &mut canvas, &mut store, 0.0, Vec::new());
    let initial_pos = store.graph().nodes[&card].pos;
    let dev = egui::TouchDeviceId(1);
    let f1 = egui::TouchId(1);
    let f2 = egui::TouchId(2);

    // Finger 1 lands on card (and OS emits primary pointer down -> begins card capture).
    step(
        &egui,
        &mut canvas,
        &mut store,
        0.05,
        vec![
            Event::PointerMoved(pos2(220.0, 180.0)),
            Event::PointerButton {
                pos: pos2(220.0, 180.0),
                button: PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
            Event::Touch {
                device_id: dev,
                id: f1,
                phase: egui::TouchPhase::Start,
                pos: pos2(220.0, 180.0),
                force: None,
            },
        ],
    );

    // Finger 2 lands -> egui activates multi_touch, which cancels the single-finger card capture.
    step(
        &egui,
        &mut canvas,
        &mut store,
        0.08,
        vec![Event::Touch {
            device_id: dev,
            id: f2,
            phase: egui::TouchPhase::Start,
            pos: pos2(300.0, 180.0),
            force: None,
        }],
    );

    // Both fingers spread outward and translate right/down -> pinch zoom + pan, zero card drag.
    let pan_before = canvas.engine.viewport().pan;
    let changes = step(
        &egui,
        &mut canvas,
        &mut store,
        0.12,
        vec![
            Event::Touch {
                device_id: dev,
                id: f1,
                phase: egui::TouchPhase::Move,
                pos: pos2(220.0, 210.0),
                force: None,
            },
            Event::Touch {
                device_id: dev,
                id: f2,
                phase: egui::TouchPhase::Move,
                pos: pos2(380.0, 210.0),
                force: None,
            },
            Event::PointerMoved(pos2(300.0, 210.0)),
        ],
    );

    assert!(
        matches!(changes.as_slice(), [CanvasEvent::ViewportChanged {origin: jellyflow::ChangeOrigin::User, viewport}] if *viewport == canvas.engine.viewport()),
        "{changes:?}"
    );
    assert!(
        canvas.engine.viewport().zoom > 1.5,
        "two-finger spread must zoom in, got {}",
        canvas.engine.viewport().zoom
    );
    assert_ne!(
        canvas.engine.viewport().pan,
        pan_before,
        "two-finger translation must pan the viewport"
    );
    assert_eq!(
        store.graph().nodes[&card].pos,
        initial_pos,
        "multi-touch gesture must cancel any single-finger node drag"
    );

    let zoom = canvas.engine.viewport().zoom;
    let pan_only = step(
        &egui,
        &mut canvas,
        &mut store,
        0.14,
        vec![
            touch(1, egui::TouchPhase::Move, pos2(230., 220.)),
            touch(2, egui::TouchPhase::Move, pos2(390., 220.)),
        ],
    );
    assert_eq!(canvas.engine.viewport().zoom, zoom);
    assert!(matches!(
        pan_only.as_slice(),
        [CanvasEvent::ViewportChanged {
            origin: jellyflow::ChangeOrigin::User,
            ..
        }]
    ));

    // Lift finger 2 while finger 1 moves slightly -> lingering touch must NOT drag the card.
    step(
        &egui,
        &mut canvas,
        &mut store,
        0.15,
        vec![
            Event::Touch {
                device_id: dev,
                id: f2,
                phase: egui::TouchPhase::End,
                pos: pos2(380.0, 200.0),
                force: None,
            },
            Event::Touch {
                device_id: dev,
                id: f1,
                phase: egui::TouchPhase::Move,
                pos: pos2(240.0, 220.0),
                force: None,
            },
            Event::PointerMoved(pos2(240.0, 220.0)),
        ],
    );
    step(
        &egui,
        &mut canvas,
        &mut store,
        0.20,
        vec![
            Event::Touch {
                device_id: dev,
                id: f1,
                phase: egui::TouchPhase::End,
                pos: pos2(240.0, 220.0),
                force: None,
            },
            Event::PointerButton {
                pos: pos2(240.0, 220.0),
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            },
        ],
    );
    assert_eq!(
        store.graph().nodes[&card].pos,
        initial_pos,
        "staggered finger lift after multi-touch must not drag the card"
    );
}

fn touch(id: u64, phase: egui::TouchPhase, pos: Pos2) -> Event {
    Event::Touch {
        device_id: egui::TouchDeviceId(1),
        id: egui::TouchId(id),
        phase,
        pos,
        force: None,
    }
}

mod camera_input {
    use super::*;
    use egui::{
        MouseWheelSource, MouseWheelUnit,
        TouchPhase::{self, Cancel, End, Move, Start},
    };
    use jellyflow::{ViewRect, ViewSize};
    use jellyflow_egui::InputPreset;

    type Region = fn(&mut NodeRenderContext<'_>, Rect);

    struct Lab {
        ctx: egui::Context,
        canvas: FlowCanvasState,
        store: GraphStore,
        time: f64,
        region: Region,
    }

    impl Lab {
        fn new(region: Region) -> Self {
            let mut graph = Graph::new();
            graph.add_node(
                Node::new("custom", CanvasPoint::new(70., 70.), ())
                    .with_fixed_size(CanvasSize::new(230., 116.)),
            );
            let mut lab = Self {
                ctx: egui::Context::default(),
                canvas: FlowCanvasState::default().with_preset(InputPreset::Trackpad),
                store: GraphStore::new(graph),
                time: 0.,
                region,
            };
            lab.step(vec![]);
            lab.step(vec![]);
            lab
        }

        fn step(&mut self, events: Vec<Event>) -> ViewportTransform {
            self.time += 0.035;
            run_frame(&self.ctx, raw_frame(self.time, events), |ui| {
                let mut draw =
                    |ui: &mut egui::Ui, _: &GraphStore, n: &mut NodeRenderContext<'_>| {
                        let (rect, _) =
                            ui.allocate_exact_size(vec2(230., 116.) * n.zoom, Sense::hover());
                        (self.region)(n, rect);
                    };
                let response = self.canvas.show(
                    ui,
                    &mut self.store,
                    &mut FlowCanvasCallbacks::new(&mut draw),
                );
                assert!(
                    viewport_changes(&response).len() <= 1,
                    "{:?}",
                    response.events
                );
            });
            self.canvas.engine.viewport()
        }

        fn start(&mut self, a: Pos2) -> ViewportTransform {
            self.step(vec![
                Event::PointerMoved(a),
                button(a, true),
                touch(1, Start, a),
            ]);
            self.step(vec![touch(2, Start, a + vec2(40., 0.))])
        }

        fn spread(&mut self, to: Pos2) -> ViewportTransform {
            self.step(vec![
                Event::PointerMoved(to),
                touch(1, Move, to),
                touch(2, Move, to + vec2(60., 0.)),
            ])
        }

        fn panel(&mut self) {
            self.canvas.set_occluders(vec![ViewRect::new(
                ViewPoint::new(240., 0.),
                ViewSize::new(240., 330.),
            )]);
        }
    }

    fn wheel(phase: TouchPhase, source: MouseWheelSource) -> Event {
        Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta: vec2(12., 9.),
            phase,
            source,
            modifiers: Modifiers::NONE,
        }
    }

    #[test]
    fn two_finger_motion_over_host_panel() {
        let outside = pos2(140., 250.);
        let inside = pos2(280., 250.);
        let mut control = Lab::new(|_, _| {});
        control.start(outside);
        let expected = control.spread(inside);
        assert_eq!(expected.zoom, 1.5);
        assert_point(
            pos2(expected.pan.x, expected.pan.y) * expected.zoom,
            pos2(70., -125.),
        );

        let mut canvas = Lab::new(|_, _| {});
        canvas.panel();
        canvas.start(outside);
        assert_eq!(canvas.spread(inside), expected);
        // A second update also starts inside the panel.
        assert_eq!(
            canvas.spread(inside + vec2(20., 0.)),
            control.spread(inside + vec2(20., 0.))
        );

        for phase in [End, Cancel] {
            let mut blocked = Lab::new(|_, _| {});
            blocked.panel();
            blocked.start(inside);
            assert_eq!(
                blocked.spread(inside + vec2(12., 0.)),
                ViewportTransform::default()
            );
            assert_eq!(blocked.spread(outside), ViewportTransform::default());
            blocked.step(vec![
                touch(1, phase, outside),
                touch(2, phase, outside + vec2(60., 0.)),
                button(outside, false),
            ]);
            assert_ne!(
                blocked
                    .step(vec![
                        Event::PointerMoved(outside),
                        wheel(Move, MouseWheelSource::Trackpad)
                    ])
                    .pan,
                CanvasPoint::default()
            );
        }
    }

    #[test]
    fn two_finger_pan_on_minimap() {
        let mut lab = Lab::new(|_, _| {});
        lab.canvas.appearance.minimap = MiniMapPlacement::BottomRight;
        lab.step(vec![]);
        let area = lab.canvas.minimap_screen_rect().unwrap();
        let pos = area.min + vec2(25., 35.);
        let initial = lab.start(pos);
        assert_eq!(initial.zoom, 1.);
        assert_eq!(lab.spread(pos + vec2(10., 0.)), initial);
        assert_eq!(lab.spread(pos2(200., 200.)), initial);
    }

    #[test]
    fn widget_input_ownership() {
        let pos = pos2(130., 110.);
        let policies: [(Region, bool, bool, bool); 6] = [
            (|_, _| {}, true, true, true),
            (|n, r| n.nodrag(r), false, false, true),
            (|n, r| n.nowheel(r), true, false, true),
            (|n, r| n.nopinch(r), true, true, false),
            (
                |n, r| n.interactive_region(r, false, true, false),
                false,
                true,
                false,
            ),
            (
                |n, r| {
                    n.nowheel(r);
                    n.nopinch(r);
                },
                true,
                false,
                false,
            ),
        ];
        for (region, drag, scroll, pinch) in policies {
            let mut lab = Lab::new(region);
            lab.step(vec![Event::PointerMoved(pos), button(pos, true)]);
            assert_eq!(lab.canvas.engine.captured_button().is_some(), drag);
            let v = Lab::new(region).step(vec![
                Event::PointerMoved(pos),
                wheel(Move, MouseWheelSource::Unknown),
            ]);
            assert_eq!(v.pan != CanvasPoint::default(), scroll);
            let v = Lab::new(region).step(vec![Event::PointerMoved(pos), Event::Zoom(1.5)]);
            assert_eq!(v.zoom, if pinch { 1.5 } else { 1. });
            let mut lab = Lab::new(region);
            lab.start(pos);
            let v = lab.spread(pos + vec2(14., 0.));
            assert_eq!(v.zoom, if pinch { 1.5 } else { 1. });
            assert_eq!(v.pan != CanvasPoint::default(), pinch);
        }
    }

    #[test]
    fn window_blur_ends_the_pinch_until_new_touches_begin() {
        let pos = pos2(140., 250.);
        let mut lab = Lab::new(|_, _| {});
        let start = lab.start(pos);
        lab.step(vec![Event::WindowFocused(false)]);
        lab.step(vec![Event::WindowFocused(true)]);
        assert_eq!(lab.spread(pos + vec2(50., 0.)), start);
        lab.step(vec![
            touch(1, End, pos),
            touch(2, End, pos),
            button(pos, false),
        ]);
        lab.start(pos);
        assert_eq!(lab.spread(pos + vec2(50., 0.)).zoom, 1.5);
    }

    #[test]
    fn modified_wheel_owns_start_through_end_or_timeout_independently_of_pinch() {
        let canvas = pos2(380., 250.);
        let widget = pos2(150., 110.);
        let modified = |pos, phase| {
            vec![
                Event::PointerMoved(pos),
                Event::MouseWheel {
                    unit: MouseWheelUnit::Point,
                    delta: vec2(0., 6.),
                    phase,
                    source: MouseWheelSource::Trackpad,
                    modifiers: Modifiers::CTRL | Modifiers::COMMAND,
                },
            ]
        };
        for timeout in [false, true] {
            let mut lab = Lab::new(|node, rect| node.nowheel(rect));
            let start = lab.step(modified(canvas, Start));
            let zoomed = lab.step(modified(canvas, Move));
            assert!(zoomed.zoom > start.zoom);
            let continued = lab.step(modified(widget, Move));
            assert!(continued.zoom > zoomed.zoom);
            if timeout {
                lab.time += 2.;
                lab.step(vec![]);
                assert!(!lab.ctx.input(|i| i.is_scrolling()));
            } else {
                lab.step(modified(widget, End));
            }
            // A fresh Start would reset even a leaked wheel owner. Probe with a lone Move.
            assert_eq!(lab.step(modified(widget, Move)), continued);
            lab.step(modified(widget, Start));
            assert_eq!(lab.step(modified(widget, Move)), continued);
            assert_eq!(lab.step(modified(canvas, Move)), continued);
            lab.step(modified(canvas, End));
            lab.step(modified(canvas, Start));
            let resumed = lab.step(modified(widget, Move));
            assert!(resumed.zoom > continued.zoom);
            lab.step(modified(widget, End));
            lab.start(widget);
            assert!(lab.spread(widget).zoom > resumed.zoom);
        }
    }

    #[test]
    fn wheel_source_and_zero_delta_boundaries_control_the_whole_scroll() {
        let outside = pos2(140., 250.);
        let inside = pos2(280., 250.);
        let mut lab = Lab::new(|_, _| {});
        lab.canvas = lab.canvas.with_preset(InputPreset::Auto);
        lab.panel();
        let trackpad = |pos, phase| {
            vec![
                Event::PointerMoved(pos),
                wheel(phase, MouseWheelSource::Trackpad),
            ]
        };
        lab.step(trackpad(outside, Start));
        let v = lab.step(trackpad(inside, Move));
        assert_eq!(v.pan, CanvasPoint::new(12., 9.));
        assert_eq!(v.zoom, 1.);
        let v = lab.step(vec![wheel(Move, MouseWheelSource::Momentum)]);
        assert_eq!(v.pan, CanvasPoint::new(24., 18.));
        lab.step(trackpad(inside, End));
        lab.step(trackpad(inside, Start));
        assert_eq!(lab.step(trackpad(outside, Move)), v);
        lab.step(trackpad(outside, Cancel));
        let v = lab.step(vec![wheel(Move, MouseWheelSource::Wheel)]);
        assert!(v.zoom > 1.);
    }
}

#[test]
fn multi_touch_stays_with_one_canvas_until_all_fingers_lift() {
    use egui::TouchPhase::{End, Move, Start};

    let ctx = egui::Context::default();
    let mut canvases = [FlowCanvasState::default(), FlowCanvasState::default()];
    let mut stores = [GraphStore::default(), GraphStore::default()];
    let mut step = |time, events| {
        step_split_canvases(&ctx, &mut canvases, &mut stores, time, events);
        [canvases[0].engine.viewport(), canvases[1].engine.viewport()]
    };
    let left = pos2(100.0, 170.0);
    let right = pos2(410.0, 200.0);
    let initial = step(0.0, vec![]);
    step(
        0.1,
        vec![
            Event::PointerMoved(left),
            button(left, true),
            touch(1, Start, left),
        ],
    );
    step(0.2, vec![touch(2, Start, left + vec2(50.0, 0.0))]);
    let crossed = step(
        0.3,
        vec![
            Event::PointerMoved(right),
            touch(1, Move, right),
            touch(2, Move, right + vec2(120.0, 0.0)),
        ],
    );
    assert!(crossed[0].zoom > initial[0].zoom);
    assert_ne!(crossed[0].pan, initial[0].pan);
    assert_eq!(crossed[1], initial[1]);

    // Dropping back to one finger lets egui recognize a new pinch when the next finger lands.
    step(0.4, vec![touch(2, End, right + vec2(120.0, 0.0))]);
    step(0.5, vec![touch(3, Start, right + vec2(80.0, 0.0))]);
    let resumed = step(0.6, vec![touch(3, Move, right + vec2(55.0, 10.0))]);
    assert_ne!(resumed[0], crossed[0]);
    assert_eq!(resumed[1], initial[1]);

    step(
        0.7,
        vec![
            touch(1, End, right),
            touch(3, End, right),
            button(right, false),
        ],
    );
    step(
        0.8,
        vec![
            Event::PointerMoved(right),
            button(right, true),
            touch(4, Start, right),
        ],
    );
    step(0.9, vec![touch(5, Start, right + vec2(65.0, 0.0))]);
    let new_gesture = step(1.0, vec![touch(5, Move, right + vec2(110.0, 20.0))]);
    assert_eq!(new_gesture[0], resumed[0]);
    assert!(new_gesture[1].zoom > initial[1].zoom);
}

#[test]
fn multi_touch_owners_are_independent_in_each_egui_viewport() {
    use egui::TouchPhase::{Move, Start};

    let ctx = egui::Context::default();
    ctx.set_embed_viewports(false);
    let viewports = [
        egui::ViewportId::ROOT,
        egui::ViewportId::from_hash_of("second viewport"),
    ];
    let mut canvases = [FlowCanvasState::default(), FlowCanvasState::default()];
    let mut stores = [GraphStore::default(), GraphStore::default()];
    let mut step = |index: usize, time, events| {
        let mut raw = raw_frame(time, events);
        raw.viewport_id = viewports[index];
        for viewport in viewports {
            raw.viewports.entry(viewport).or_default();
        }
        run_frame(&ctx, raw, |ui| {
            if index == 0 {
                ctx.show_viewport_deferred(
                    viewports[1],
                    egui::ViewportBuilder::default(),
                    |_, _| {},
                );
            }
            canvases[index].show(
                ui,
                &mut stores[index],
                &mut FlowCanvasCallbacks::new(&mut card),
            );
        });
        canvases[index].engine.viewport()
    };
    let start = pos2(140.0, 150.0);
    for index in 0..2 {
        step(index, 0.0, vec![]);
        step(
            index,
            0.1,
            vec![Event::PointerMoved(start), touch(1, Start, start)],
        );
    }
    for index in 0..2 {
        step(index, 0.2, vec![touch(2, Start, start + vec2(50.0, 0.0))]);
    }
    for index in 0..2 {
        let viewport = step(index, 0.3, vec![touch(2, Move, start + vec2(100.0, 25.0))]);
        assert!(
            viewport.zoom > 1.0,
            "viewport {index} did not own its pinch"
        );
    }
}

#[test]
fn accesskit_widget_info_exposes_canvas_nodes_and_ports() {
    let mut graph: Graph = Graph::new();
    let node = graph.add_node(
        Node::new("shader", CanvasPoint::new(100.0, 100.0), ())
            .with_fixed_size(CanvasSize::new(160.0, 80.0)),
    );
    graph.nodes.get_mut(&node).unwrap().draggable = Some(false);
    let port = graph.add_port(Port::new(node, "base_color", PortDirection::In));
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default().with_shader_graph_preset();
    canvas.select_node(&store, Some(node));

    let egui = egui::Context::default();
    egui.enable_accesskit();

    let mut draw = |ui: &mut egui::Ui, _: &GraphStore, ctx: &mut NodeRenderContext<'_>| {
        ctx.set_accessible_label("PBR Material");
        let (rect, _) = ui.allocate_exact_size(vec2(160.0, 80.0) * ctx.zoom, Sense::hover());
        ctx.track_port_labeled(
            ui,
            port,
            HandlePosition::Left,
            Rect::from_center_size(rect.left_center(), Vec2::splat(10.0)),
            "Base Color",
        );
    };
    let mut cb = FlowCanvasCallbacks::new(&mut draw);
    let out = run_frame(&egui, raw_frame(0.0, Vec::new()), |ui| {
        canvas.show(ui, &mut store, &mut cb);
    });
    let update = out
        .platform_output
        .accesskit_update
        .expect("AccessKit update must be emitted when enabled");
    let find = |prefix: &str| {
        update
            .nodes
            .iter()
            .find(|(_, n)| n.label().is_some_and(|s| s.starts_with(prefix)))
            .map(|(_, n)| n)
            .unwrap()
    };
    let group = find("PBR Material");
    assert_eq!(group.is_selected(), Some(true));
    assert_eq!(group.role(), egui::Role::Group);
    let socket = find("Base Color");
    assert_eq!(socket.role(), egui::Role::Group);
    assert!(!socket.is_disabled());
    let labels: Vec<String> = update
        .nodes
        .iter()
        .filter_map(|(_, n)| n.label().map(str::to_owned))
        .collect();
    assert!(
        labels
            .iter()
            .any(|l| l.contains("Jellyflow canvas, 1 visible nodes, 1 selected")),
        "expected canvas region label in AccessKit tree, got {labels:?}"
    );
    assert!(
        labels
            .iter()
            .any(|l| l == "PBR Material (selected, locked)"),
        "expected node group label with state suffix in AccessKit tree, got {labels:?}"
    );
    assert!(
        labels.iter().any(|l| l == "Base Color, left port"),
        "expected labeled port group in AccessKit tree, got {labels:?}"
    );
}

#[test]
fn double_click_defers_to_release_cancels_on_drag_and_minimap_hides_in_narrow_viewport() {
    let mut graph: Graph = Graph::new();
    let card = graph.add_node(
        Node::new("card", CanvasPoint::new(100.0, 100.0), ())
            .with_fixed_size(CanvasSize::new(140.0, 70.0)),
    );
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default().with_appearance(
        CanvasAppearance::default()
            .with_grid(GridStyle::None)
            .with_minimap(MiniMapPlacement::BottomRight)
            .with_minimap_style(
                jellyflow_egui::MiniMapStyle::default().with_min_viewport(vec2(560.0, 300.0)),
            ),
    );
    let egui = egui::Context::default();

    let run_sized = |canvas: &mut FlowCanvasState,
                     store: &mut GraphStore,
                     time: f64,
                     size: Vec2,
                     events: Vec<Event>|
     -> Vec<CanvasEvent> {
        let mut draw = |ui: &mut egui::Ui, _: &GraphStore, ctx: &mut NodeRenderContext<'_>| {
            ui.allocate_exact_size(vec2(140.0, 70.0) * ctx.zoom, Sense::hover());
        };
        let mut out_events = Vec::new();
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            time: Some(time),
            events,
            ..Default::default()
        };
        let _ = run_frame(&egui, raw, |ui| {
            let mut cb = FlowCanvasCallbacks::new(&mut draw);
            out_events = canvas.show(ui, store, &mut cb).events;
        });
        out_events
    };

    // Frame 0 measures card in wide 640x480 viewport.
    let _ = run_sized(&mut canvas, &mut store, 0.0, vec2(640.0, 480.0), Vec::new());

    // 1. Rapid double-click followed by a drag (>= 4px) moves the card and must NOT emit NodeDoubleClicked.
    let p = pos2(150.0, 130.0);
    let _ = run_sized(
        &mut canvas,
        &mut store,
        0.05,
        vec2(640.0, 480.0),
        vec![
            Event::PointerMoved(p),
            Event::PointerButton {
                pos: p,
                button: PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
            Event::PointerButton {
                pos: p,
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            },
        ],
    );
    let ev_down = run_sized(
        &mut canvas,
        &mut store,
        0.15,
        vec2(640.0, 480.0),
        vec![Event::PointerButton {
            pos: p,
            button: PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        }],
    );
    let is_card_dbl = |events: &[CanvasEvent]| {
        events
            .iter()
            .any(|e| matches!(e, CanvasEvent::NodeDoubleClicked { node, .. } if *node == card))
    };
    assert!(
        !is_card_dbl(&ev_down),
        "double-click must not fire prematurely on mouse_down"
    );
    let p_drag = pos2(180.0, 150.0);
    let ev_drag = run_sized(
        &mut canvas,
        &mut store,
        0.20,
        vec2(640.0, 480.0),
        vec![
            Event::PointerMoved(p_drag),
            Event::PointerButton {
                pos: p_drag,
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            },
        ],
    );
    assert!(
        !is_card_dbl(&ev_drag),
        "double-click that transitions into a drag must cancel NodeDoubleClicked"
    );
    assert_eq!(
        store.graph().nodes[&card].pos,
        CanvasPoint::new(130.0, 120.0)
    );

    // 2. Clean non-drag double-click fires NodeDoubleClicked strictly on release.
    let p2 = pos2(180.0, 150.0);
    let _ = run_sized(
        &mut canvas,
        &mut store,
        1.00,
        vec2(640.0, 480.0),
        vec![
            Event::PointerMoved(p2),
            Event::PointerButton {
                pos: p2,
                button: PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
            Event::PointerButton {
                pos: p2,
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            },
        ],
    );
    let ev_press2 = run_sized(
        &mut canvas,
        &mut store,
        1.10,
        vec2(640.0, 480.0),
        vec![Event::PointerButton {
            pos: p2,
            button: PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        }],
    );
    assert!(!is_card_dbl(&ev_press2));
    let ev_rel2 = run_sized(
        &mut canvas,
        &mut store,
        1.15,
        vec2(640.0, 480.0),
        vec![Event::PointerButton {
            pos: p2,
            button: PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        }],
    );
    assert!(
        is_card_dbl(&ev_rel2),
        "clean double-click must emit NodeDoubleClicked on release: {ev_rel2:?}"
    );

    // 3. Narrow viewport (500x480 < 560x300) auto-hides the minimap so bottom-right clicks do not pan.
    let vp_before = canvas.engine.viewport();
    let mm_narrow_click = pos2(440.0, 420.0);
    let _ = run_sized(
        &mut canvas,
        &mut store,
        1.30,
        vec2(500.0, 480.0),
        vec![
            Event::PointerMoved(mm_narrow_click),
            Event::PointerButton {
                pos: mm_narrow_click,
                button: PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
            Event::PointerButton {
                pos: mm_narrow_click,
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            },
        ],
    );
    assert_eq!(
        canvas.engine.viewport(),
        vp_before,
        "hidden minimap in narrow viewport must not intercept bottom-right clicks"
    );

    // Wide viewport (640x480 >= 560x300) displays minimap and intercepts bottom-right clicks to pan.
    let mm_wide_click = pos2(580.0, 430.0);
    let _ = run_sized(
        &mut canvas,
        &mut store,
        1.40,
        vec2(640.0, 480.0),
        vec![
            Event::PointerMoved(mm_wide_click),
            Event::PointerButton {
                pos: mm_wide_click,
                button: PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
            Event::PointerButton {
                pos: mm_wide_click,
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            },
        ],
    );
    assert_ne!(
        canvas.engine.viewport(),
        vp_before,
        "visible minimap in wide viewport must pan on bottom-right click"
    );
}

#[test]
fn drag_roots_stationary_alt_modifier_and_external_drop_preview_align_with_core() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(
        Node::new("root", CanvasPoint::new(80.0, 100.0), ())
            .with_fixed_size(CanvasSize::new(120.0, 60.0)),
    );
    let child = graph.add_node(
        Node::new("child", CanvasPoint::new(80.0, 220.0), ())
            .with_fixed_size(CanvasSize::new(120.0, 60.0))
            .with_branch_parent(root, 0),
    );
    let target = graph.add_node(
        Node::new("target", CanvasPoint::new(360.0, 100.0), ())
            .with_fixed_size(CanvasSize::new(160.0, 80.0)),
    );
    let mut store = GraphStore::new(graph);
    let mut profile = jellyflow::CanvasProfile::mindmap();
    profile.drop.merge_mode = jellyflow::DropMergeMode::AltOnly;
    let mut canvas = FlowCanvasState::new(profile);
    let egui = egui::Context::default();

    let mut roles = Vec::new();
    let run_step = |canvas: &mut FlowCanvasState,
                    store: &mut GraphStore,
                    time: f64,
                    events: Vec<Event>,
                    roles: &mut Vec<(jellyflow::NodeId, bool, bool)>| {
        roles.clear();
        let raw = raw_frame(time, events);
        let mut drop_out = None;
        let _ = run_frame(&egui, raw, |ui| {
            let mut draw = |_: &mut egui::Ui, _: &GraphStore, ctx: &mut NodeRenderContext<'_>| {
                roles.push((ctx.id(), ctx.is_dragged(), ctx.is_drag_root()));
            };
            let mut cb = FlowCanvasCallbacks::new(&mut draw);
            drop_out = canvas.show(ui, store, &mut cb).external_drop();
        });
        drop_out
    };

    run_step(&mut canvas, &mut store, 0.0, vec![], &mut roles);
    let start = pos2(140.0, 130.0);
    let hover = pos2(380.0, 140.0);
    run_step(
        &mut canvas,
        &mut store,
        0.05,
        vec![
            Event::PointerMoved(start),
            Event::PointerButton {
                pos: start,
                button: PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
            Event::PointerMoved(hover),
        ],
        &mut roles,
    );
    assert!(roles.contains(&(root, true, true)));
    assert!(roles.contains(&(child, true, false)));
    assert_eq!(
        canvas
            .engine
            .presentation(&store)
            .drop_preview
            .unwrap()
            .intent,
        jellyflow::DropIntent::AsChild {
            parent: target,
            side: jellyflow::BranchSide::Left,
        }
    );

    // Holding Alt on a stationary frame (zero pointer events) immediately flips to MergeInto.
    run_step(
        &mut canvas,
        &mut store,
        0.10,
        vec![Event::ModifiersChanged(Modifiers::ALT)],
        &mut roles,
    );
    assert_eq!(
        canvas
            .engine
            .presentation(&store)
            .drop_preview
            .unwrap()
            .intent,
        jellyflow::DropIntent::MergeInto { target }
    );

    // Cancel card drag and verify ExternalDrop carries full DropPreview context.
    run_step(
        &mut canvas,
        &mut store,
        0.15,
        vec![Event::ModifiersChanged(Modifiers::NONE), Event::PointerGone],
        &mut roles,
    );
    canvas.begin_external_drag(jellyflow_egui::ExternalDragPayload::new(
        "excerpt", "Excerpt",
    ));
    run_step(
        &mut canvas,
        &mut store,
        0.20,
        vec![
            Event::ModifiersChanged(Modifiers::ALT),
            Event::PointerButton {
                pos: hover,
                button: PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::ALT,
            },
            Event::PointerMoved(hover),
        ],
        &mut roles,
    );
    let drop = run_step(
        &mut canvas,
        &mut store,
        0.25,
        vec![Event::PointerButton {
            pos: hover,
            button: PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::ALT,
        }],
        &mut roles,
    )
    .expect("external drop over target card must succeed");
    assert_eq!(drop.intent, jellyflow::DropIntent::MergeInto { target });
    assert_eq!(drop.preview.target_node, Some(target));
    assert!(drop.preview.target_rect.is_some());
}

#[test]
fn viewport_settled_and_moving_signals_cover_pan_wheel_resize_and_zero_idle_repaint() {
    let mut graph: Graph = Graph::new();
    graph.add_node(
        Node::new("card", CanvasPoint::new(120.0, 100.0), ())
            .with_fixed_size(CanvasSize::new(160.0, 90.0)),
    );
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default()
        .with_viewport_settle_delay(std::time::Duration::from_millis(150));
    let egui = egui::Context::default();

    let run_sized = |canvas: &mut FlowCanvasState,
                     store: &mut GraphStore,
                     time: f64,
                     size: Vec2,
                     events: Vec<Event>| {
        let mut raw = raw_frame(time, events);
        raw.screen_rect = Some(Rect::from_min_size(Pos2::ZERO, size));
        let mut settled = None;
        let mut card_saw_moving = None;
        let out = run_frame(&egui, raw, |ui| {
            let mut draw = |_: &mut egui::Ui, _: &GraphStore, ctx: &mut NodeRenderContext<'_>| {
                card_saw_moving = Some(ctx.is_viewport_moving());
            };
            let mut cb = FlowCanvasCallbacks::new(&mut draw);
            settled = canvas.show(ui, store, &mut cb).viewport_settled();
        });
        let repaint_delay = out.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
        (settled, card_saw_moving, repaint_delay)
    };

    let size_a = vec2(640.0, 480.0);

    // 1. Initial mount is quiet: no settle, not moving, zero idle repaint after egui warm-up.
    let (settled, card_moving, _) = run_sized(&mut canvas, &mut store, 0.0, size_a, vec![]);
    assert_eq!(settled, None);
    assert_eq!(card_moving, Some(false));
    let (settled, _, _) = run_sized(&mut canvas, &mut store, 0.02, size_a, vec![]);
    assert_eq!(settled, None);
    let (settled, card_moving, delay) = run_sized(&mut canvas, &mut store, 0.05, size_a, vec![]);
    assert_eq!(settled, None);
    assert_eq!(card_moving, Some(false));
    assert!(!canvas.is_viewport_moving());
    assert_eq!(canvas.lod(), jellyflow::NodeLod::Full);
    assert!(
        delay.as_secs_f32() > 1.0,
        "resting idle frame must not request repaint, got {delay:?}"
    );

    // 2. Zero-pixel middle-mouse press+release does not emit ViewportSettled.
    let pan_start = pos2(420.0, 300.0);
    let (settled, _, _) = run_sized(
        &mut canvas,
        &mut store,
        0.10,
        size_a,
        vec![
            Event::PointerButton {
                pos: pan_start,
                button: PointerButton::Middle,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
            Event::PointerButton {
                pos: pan_start,
                button: PointerButton::Middle,
                pressed: false,
                modifiers: Modifiers::NONE,
            },
        ],
    );
    assert_eq!(settled, None);

    // 3. Real pan drag marks moving during drag and settles at 0ms on release.
    let (settled, card_moving, _) = run_sized(
        &mut canvas,
        &mut store,
        0.20,
        size_a,
        vec![
            Event::PointerButton {
                pos: pan_start,
                button: PointerButton::Middle,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
            Event::PointerMoved(pos2(500.0, 340.0)),
        ],
    );
    assert_eq!(settled, None);
    assert!(canvas.is_viewport_moving());
    assert_eq!(card_moving, Some(true));

    let (settled, card_moving, _) = run_sized(
        &mut canvas,
        &mut store,
        0.25,
        size_a,
        vec![Event::PointerButton {
            pos: pos2(500.0, 340.0),
            button: PointerButton::Middle,
            pressed: false,
            modifiers: Modifiers::NONE,
        }],
    );
    let settled = settled.expect("pan release must emit ViewportSettled immediately");
    assert_eq!(settled.viewport, canvas.engine.viewport());
    assert_eq!(
        settled.viewport_size,
        jellyflow::ViewSize::new(640.0, 480.0)
    );
    assert_eq!(settled.lod, jellyflow::NodeLod::Full);
    assert!(!canvas.is_viewport_moving());
    assert!(!canvas.engine.needs_tick());
    assert_eq!(card_moving, Some(false));
    let (settled_1, _, _) = run_sized(&mut canvas, &mut store, 0.30, size_a, vec![]);
    let (settled_2, _, delay) = run_sized(&mut canvas, &mut store, 0.35, size_a, vec![]);
    assert_eq!(settled_1, None);
    assert_eq!(settled_2, None);
    assert!(
        delay.as_secs_f32() > 1.0,
        "resting canvas after pan settle must be idle, got {delay:?}"
    );

    // 4. Wheel burst debounces via request_repaint_after; unrelated hover does not fire early.
    let wheel_event = Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: vec2(0.0, -6.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
        modifiers: Modifiers::NONE,
    };
    let (settled, card_moving, delay) = run_sized(
        &mut canvas,
        &mut store,
        1.00,
        size_a,
        vec![Event::PointerMoved(pos2(320.0, 240.0)), wheel_event.clone()],
    );
    assert_eq!(settled, None);
    assert!(canvas.is_viewport_moving());
    assert_eq!(card_moving, Some(true));
    assert!(
        delay.as_secs_f32() <= 0.20,
        "wheel debounce must schedule a delayed repaint, got {delay:?}"
    );

    let (settled, _, _) = run_sized(
        &mut canvas,
        &mut store,
        1.05,
        size_a,
        vec![Event::PointerMoved(pos2(330.0, 245.0))],
    );
    assert_eq!(settled, None);
    assert!(canvas.is_viewport_moving());

    // Second wheel event resets the 150ms deadline to 1.23.
    let (settled, _, _) = run_sized(&mut canvas, &mut store, 1.08, size_a, vec![wheel_event]);
    assert_eq!(settled, None);
    let (settled, _, _) = run_sized(&mut canvas, &mut store, 1.18, size_a, vec![]);
    assert_eq!(settled, None);
    assert!(canvas.is_viewport_moving());

    // At 1.23s the debounce expires, emits ViewportSettled once, and returns to zero idle repaint.
    let (settled, card_moving, _) = run_sized(&mut canvas, &mut store, 1.23, size_a, vec![]);
    let settled = settled.expect("wheel debounce expiry must emit ViewportSettled");
    assert_eq!(settled.viewport, canvas.engine.viewport());
    assert!(!canvas.is_viewport_moving());
    assert!(!canvas.engine.needs_tick());
    assert_eq!(card_moving, Some(false));
    let (settled_1, _, _) = run_sized(&mut canvas, &mut store, 1.28, size_a, vec![]);
    let (settled_2, _, delay) = run_sized(&mut canvas, &mut store, 1.33, size_a, vec![]);
    assert_eq!(settled_1, None);
    assert_eq!(settled_2, None);
    assert!(
        delay.as_secs_f32() > 1.0,
        "settled frame must return to zero idle repaint, got {delay:?}"
    );

    // 5. Viewport resize debounces and settles with the new viewport_size.
    let size_b = vec2(800.0, 520.0);
    let (settled, _, delay) = run_sized(&mut canvas, &mut store, 2.00, size_b, vec![]);
    assert_eq!(settled, None);
    assert!(canvas.is_viewport_moving());
    assert!(delay.as_secs_f32() <= 0.20);

    let (settled, _, _) = run_sized(&mut canvas, &mut store, 2.16, size_b, vec![]);
    let settled = settled.expect("viewport resize must settle after debounce delay");
    assert_eq!(
        settled.viewport_size,
        jellyflow::ViewSize::new(800.0, 520.0)
    );
    assert!(!canvas.is_viewport_moving());
    assert!(!canvas.engine.needs_tick());
    let (settled_1, _, _) = run_sized(&mut canvas, &mut store, 2.20, size_b, vec![]);
    let (settled_2, _, delay) = run_sized(&mut canvas, &mut store, 2.25, size_b, vec![]);
    assert_eq!(settled_1, None);
    assert_eq!(settled_2, None);
    assert!(delay.as_secs_f32() > 1.0);

    // 6. Programmatic immediate fit_view settles at 0ms on the next frame.
    assert!(canvas.fit_view(&store, 24.0, None));
    let (settled, _, _) = run_sized(&mut canvas, &mut store, 3.00, size_b, vec![]);
    let settled = settled.expect("immediate programmatic fit_view must settle on next frame");
    assert_eq!(settled.viewport, canvas.engine.viewport());
    assert!(!canvas.is_viewport_moving());
    assert!(!canvas.engine.needs_tick());
    let (settled_1, _, _) = run_sized(&mut canvas, &mut store, 3.05, size_b, vec![]);
    let (settled_2, _, delay) = run_sized(&mut canvas, &mut store, 3.10, size_b, vec![]);
    assert_eq!(settled_1, None);
    assert_eq!(settled_2, None);
    assert!(
        delay.as_secs_f32() > 1.0,
        "frame after programmatic fit_view settle must be idle, got {delay:?}"
    );
}

#[test]
fn styled_minimap_matches_all_corners_and_frozen_custom_padding() {
    use jellyflow::{MiniMapProjection, ViewInsets, ViewRect, ViewSize};
    use jellyflow_egui::{MiniMapNodeStyle, MiniMapStyle};
    let mut graph = Graph::new();
    let a = graph.add_node(
        Node::new("near", CanvasPoint::new(40.0, 80.0), ())
            .with_fixed_size(CanvasSize::new(120.0, 80.0)),
    );
    let b = graph.add_node(
        Node::new("far", CanvasPoint::new(820.0, 300.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 60.0)),
    );
    graph.add_edge(Edge::between_nodes(a, b));
    let mut store = GraphStore::new(graph);
    let ctx = egui::Context::default();
    let style = MiniMapStyle::floating_dark()
        .with_insets(ViewInsets::new(13.0, 29.0, 37.0, 41.0))
        .with_size(vec2(180.0, 120.0))
        .with_min_viewport(vec2(300.0, 200.0))
        .with_inner_padding_px(24.0)
        .with_top_rim(Color32::RED)
        .with_show_edges(true)
        .with_edge_width(2.5);
    let mut canvas = FlowCanvasState::default()
        .with_appearance(CanvasAppearance::default().with_minimap_style(style));
    canvas.appearance.minimap_options.show_edges = false;
    let offset = vec2(30.0, 20.0);
    let size = ViewSize::new(600.0, 440.0);
    let draw = |canvas: &mut FlowCanvasState, store: &mut GraphStore, time, events| {
        run_frame(&ctx, raw_frame(time, events), |ui| {
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_size(
                offset.to_pos2(),
                vec2(size.width, size.height),
            )));
            let mut resolve =
                |_: &GraphStore, _| MiniMapNodeStyle::default().with_accent_bar(Color32::MAGENTA);
            let mut render = card;
            let mut cb = FlowCanvasCallbacks::new(&mut render);
            cb.minimap_style = Some(&mut resolve);
            canvas.show(&mut child, store, &mut cb);
        })
    };
    assert_eq!(canvas.minimap_bounds(), None);
    for (i, (placement, x, y)) in [
        (MiniMapPlacement::TopLeft, 41.0, 13.0),
        (MiniMapPlacement::TopRight, 391.0, 13.0),
        (MiniMapPlacement::BottomRight, 391.0, 283.0),
        (MiniMapPlacement::BottomLeft, 41.0, 283.0),
    ]
    .into_iter()
    .enumerate()
    {
        canvas.appearance.minimap = placement;
        let out = draw(&mut canvas, &mut store, i as f64 * 0.01, vec![]);
        let rect = ViewRect::new(ViewPoint::new(x, y), ViewSize::new(180.0, 120.0));
        assert_eq!(canvas.minimap_bounds(), Some(rect));
        assert_eq!(
            canvas.minimap_screen_rect(),
            Some(Rect::from_min_size(pos2(x, y) + offset, vec2(180.0, 120.0)))
        );
        assert_eq!(
            hit(&canvas, &store, pos2(x + 1.0, y + 1.0)),
            HitTarget::MiniMap
        );
        assert!(out.shapes.iter().any(|s| matches!(&s.shape, Shape::Rect(r) if r.fill == style.shadow.unwrap().color && r.blur_width > 0.0)));
        assert!(out.shapes.iter().any(|s| matches!(&s.shape, Shape::LineSegment {stroke, ..} if stroke.color == Color32::RED && stroke.width == 1.0)));
        assert!(
            out.shapes.iter().any(
                |s| matches!(&s.shape, Shape::LineSegment {stroke, ..} if stroke.width == 2.5)
            )
        );
        assert!(out.shapes.iter().any(|s| matches!(&s.shape, Shape::Rect(r) if r.fill == Color32::MAGENTA && r.rect.height() <= 2.0 && r.rect.width() > r.rect.height())));
    }
    let world = MiniMapProjection::world_bounds(
        &store,
        canvas.engine.view(),
        &canvas.engine.presentation(&store),
        size,
    )
    .unwrap();
    let frozen = canvas.minimap_bounds().unwrap();
    let map = MiniMapProjection::build(world, frozen, 24.0).unwrap();
    let screen = |world| {
        let p = map.canvas_to_minimap(world);
        pos2(p.x, p.y) + offset
    };
    let start = CanvasPoint::new(870.0, 330.0);
    let end = CanvasPoint::new(100.0, 120.0);
    let center = |canvas: &FlowCanvasState| {
        let p = canvas
            .engine
            .viewport()
            .canvas_point_at_screen(ViewPoint::new(300.0, 220.0))
            .unwrap();
        pos2(p.x, p.y)
    };
    draw(
        &mut canvas,
        &mut store,
        0.1,
        vec![
            Event::PointerMoved(screen(start)),
            button(screen(start), true),
        ],
    );
    assert_point(center(&canvas), pos2(start.x, start.y));
    canvas.appearance.minimap_style = style.with_inner_padding_px(2.0);
    canvas.appearance.minimap = MiniMapPlacement::TopRight;
    draw(
        &mut canvas,
        &mut store,
        0.2,
        vec![Event::PointerMoved(screen(end))],
    );
    assert_eq!(canvas.minimap_bounds(), Some(frozen));
    assert_point(center(&canvas), pos2(end.x, end.y));
    draw(
        &mut canvas,
        &mut store,
        0.3,
        vec![button(screen(end), false)],
    );
    assert_point(center(&canvas), pos2(end.x, end.y));
    canvas.appearance.minimap_style = style.with_min_viewport(Vec2::splat(800.0));
    draw(&mut canvas, &mut store, 0.4, vec![]);
    assert_eq!(canvas.minimap_screen_rect(), None);
}

#[test]
fn safe_camera_spring_and_inertia_settle_on_last_tick() {
    use jellyflow::{CanvasRect, PanInertia, ViewInsets};
    let ctx = egui::Context::default();
    let mut profile = jellyflow::CanvasProfile::default();
    profile.camera.pan_inertia = Some(PanInertia::crisp());
    let mut canvas = FlowCanvasState::new(profile);
    let mut store = store_with_graph_clipboard();
    let bounds = CanvasRect::new(
        CanvasPoint::new(100.0, 100.0),
        CanvasSize::new(300.0, 200.0),
    );
    assert!(!canvas.fit_bounds(bounds, 0.0, None));
    let safe = ViewInsets::new(70.0, 20.0, 10.0, 120.0);
    canvas.set_safe_insets(safe);
    assert_eq!(canvas.safe_insets(), safe);
    step_canvas(&ctx, &mut canvas, &mut store, 0.0, vec![]);
    let check_motion = |canvas: &mut FlowCanvasState, store: &mut GraphStore, start: f64| {
        assert!(canvas.engine.needs_tick());
        for n in 1..=180 {
            let mut settled = None;
            let now = start + n as f64 / 60.0;
            let out = run_frame(&ctx, raw_frame(now, vec![]), |ui| {
                settled = canvas
                    .show(ui, store, &mut FlowCanvasCallbacks::new(&mut card))
                    .viewport_settled();
            });
            if canvas.engine.needs_tick() {
                assert!(canvas.is_viewport_moving());
                assert_eq!(settled, None);
                assert!(
                    out.viewport_output[&egui::ViewportId::ROOT]
                        .repaint_delay
                        .is_zero()
                );
            } else {
                assert_eq!(settled.unwrap().viewport, canvas.engine.viewport());
                assert!(!canvas.is_viewport_moving());
                for i in 1..=3 {
                    let out = run_frame(&ctx, raw_frame(now + i as f64 / 60.0, vec![]), |ui| {
                        assert!(
                            canvas
                                .show(ui, store, &mut FlowCanvasCallbacks::new(&mut card))
                                .viewport_settled()
                                .is_none()
                        );
                    });
                    if i == 3 {
                        assert!(
                            out.viewport_output[&egui::ViewportId::ROOT]
                                .repaint_delay
                                .as_secs_f32()
                                > 1.0
                        );
                    }
                }
                return;
            }
        }
        panic!("camera failed to settle");
    };
    assert!(canvas.fit_bounds_with_insets(bounds, safe, Some(ViewportTransition::SPRING)));
    check_motion(&mut canvas, &mut store, 0.0);
    let point = canvas
        .engine
        .viewport()
        .screen_point_for_canvas(CanvasPoint::new(250.0, 200.0))
        .unwrap();
    assert_point(pos2(point.x, point.y), pos2(370.0, 270.0));
    assert!(canvas.center_on_with_insets(CanvasPoint::default(), 1.0, ViewInsets::ZERO, None));
    assert_eq!(canvas.safe_insets(), safe);
    let pan = |x, pressed| Event::PointerButton {
        pos: pos2(x, 240.0),
        button: PointerButton::Middle,
        pressed,
        modifiers: Modifiers::NONE,
    };
    step_canvas(&ctx, &mut canvas, &mut store, 4.0, vec![pan(200.0, true)]);
    for i in 1..=4 {
        step_canvas(
            &ctx,
            &mut canvas,
            &mut store,
            4.0 + i as f64 * 0.016,
            vec![Event::PointerMoved(pos2(200.0 + i as f32 * 20.0, 240.0))],
        );
    }
    let release = step_canvas(&ctx, &mut canvas, &mut store, 4.08, vec![pan(300.0, false)]);
    assert_eq!(release.viewport_settled(), None);
    let pan = canvas.engine.viewport().pan;
    check_motion(&mut canvas, &mut store, 4.08);
    assert_ne!(canvas.engine.viewport().pan, pan);
}

#[test]
fn grid_lines_keep_world_phase_after_extreme_pan() {
    let ctx = egui::Context::default();
    let mut store = GraphStore::default();
    let mut canvas = FlowCanvasState::default();
    canvas.appearance.grid = GridStyle::Lines;
    canvas.appearance.grid_spacing = 15.;
    canvas.engine.set_viewport(ViewportTransform {
        pan: CanvasPoint::new(-150_000_000., 0.),
        zoom: 0.98,
    });
    let output = run_frame(&ctx, raw_frame(0., vec![]), |ui| {
        canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut card));
    });
    let first = output.shapes.iter().find_map(|entry| match &entry.shape {
        Shape::LineSegment { points, stroke }
            if stroke.color == canvas.appearance.theme.grid && points[0].x == points[1].x =>
        {
            Some(points[0].x)
        }
        _ => None,
    });
    assert_eq!(first, Some(0.));
}

#[test]
fn grid_tiers_follow_world_pan_and_fade_with_vignette() {
    use jellyflow_egui::{BackgroundPattern, BackgroundVignette, CanvasBackground};
    let ctx = egui::Context::default();
    let mut store = GraphStore::new(Graph::new());
    let mut canvas = FlowCanvasState::default();
    let theme = canvas.appearance.theme;
    let mut draw = |time, pattern, zoom| {
        canvas.appearance.background =
            Some(CanvasBackground::new(pattern).with_vignette(BackgroundVignette::subtle_dark()));
        canvas.engine.set_viewport(ViewportTransform {
            pan: CanvasPoint::new(-30.0, -30.0),
            zoom,
        });
        run_frame(&ctx, raw_frame(time, vec![]), |ui| {
            canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut card));
        })
    };
    let dots = draw(0.0, BackgroundPattern::dots(20.0), 1.0);
    let t = 8.0_f32 / 14.0;
    let fine = 1.0 - t * t * (3.0 - 2.0 * t);
    for (center, color, radius) in [
        (pos2(70.0, 70.0), theme.grid_major, 1.5),
        (pos2(90.0, 70.0), theme.grid, 1.0),
    ] {
        assert!(dots.shapes.iter().any(|entry|matches!(&entry.shape, Shape::Circle(dot) if dot.center==center && dot.fill==color.gamma_multiply(fine) && dot.radius==radius)));
    }
    let vignette = dots
        .shapes
        .iter()
        .find_map(|entry| match &entry.shape {
            Shape::Mesh(mesh) => Some(mesh),
            _ => None,
        })
        .unwrap();
    assert!(vignette.is_valid());
    assert_eq!(vignette.indices.len(), 24);
    assert_eq!(
        vignette
            .vertices
            .iter()
            .filter(|vertex| vertex.color.a() == 0)
            .count(),
        4
    );
    assert_eq!(vignette.calc_bounds().size(), vec2(640.0, 480.0));
    for pattern in [
        BackgroundPattern::lines(20.0),
        BackgroundPattern::cross(20.0),
    ] {
        let out = draw(0.1, pattern, 1.0);
        for color in [theme.grid, theme.grid_major] {
            assert!(out.shapes.iter().any(
                |entry| matches!(&entry.shape, Shape::LineSegment{stroke,..} if stroke.color==color.gamma_multiply(fine))
            ));
        }
    }
    let faded = draw(0.2, BackgroundPattern::dots(20.0), 0.6);
    assert!(faded.shapes.iter().any(
        |entry| matches!(&entry.shape,Shape::Circle(dot) if (1..255).contains(&dot.fill.a()))
    ));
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
    let chrome = CanvasChromeStyle::default()
        .with_handle_hover_scale(1.5)
        .with_resize_handle_radius(6.0)
        .with_bend_handle_radius(6.0)
        .with_reconnect_knob_radius(7.0)
        .with_connect_handle_show_plus(false);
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
        let out = run_frame(
            &ctx,
            raw_frame(time, vec![Event::PointerMoved(center)]),
            |ui| {
                canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut card));
            },
        );
        assert!(
            out.shapes.iter().any(|entry| match &entry.shape {
                Shape::Circle(knob) => {
                    let rendered_radius = if center == bend {
                        knob.radius + knob.stroke.width * 0.5
                    } else {
                        knob.radius
                    };
                    knob.center == center && rendered_radius == radius
                }
                Shape::Rect(handle) =>
                    handle.rect.center() == center && handle.rect.width() == radius * 2.0,
                _ => false,
            }),
            "missing scaled handle at {center:?}, hit {:?}",
            hit(&canvas, &store, center)
        );
    }
    canvas = canvas.with_spatial_preset();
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
            assert!(out.shapes.iter().any(|entry|matches!(&entry.shape,Shape::Circle(handle) if handle.center==start && handle.radius==6.0)));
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
    canvas.set_occluders(vec![hud]);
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
fn ribbon_taper_gradient_halo_markers_and_backoff_share_endpoints() {
    use jellyflow::EdgeMarkerKind;
    use jellyflow_egui::{EdgeHalo, StrokeCap};
    let mut graph = Graph::new();
    let left = graph.add_node(
        Node::new("left", CanvasPoint::new(40.0, 120.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 60.0)),
    );
    let right = graph.add_node(
        Node::new("right", CanvasPoint::new(340.0, 120.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 60.0)),
    );
    graph.add_edge(
        Edge::between_nodes(left, right)
            .with_route(EdgeRoute::Straight)
            .with_label("link"),
    );
    let mut store = GraphStore::new(graph);
    let ctx = egui::Context::default();
    let mut canvas = FlowCanvasState::default();
    let style = EdgeStyle::default()
        .with_taper(12.0, 4.0)
        .with_line_cap(StrokeCap::Butt)
        .with_endpoint_backoff(10.0, 20.0)
        .with_solid();
    let mut draw = |time, style| {
        run_frame(&ctx, raw_frame(time, vec![]), |ui| {
            let mut resolve = |_: &GraphStore, _| style;
            let mut label =
                |_: &mut egui::Ui, _: &GraphStore, label: jellyflow_egui::EdgeLabelContext| {
                    assert!(label.tangent().x > 0.99);
                    assert_eq!(label.kind(), label.item.kind);
                };
            let mut render = card;
            let mut callbacks = FlowCanvasCallbacks::new(&mut render);
            callbacks.edge_style = Some(&mut resolve);
            callbacks.edge_label = Some(ScreenOverlay::new(vec2(24.0, 12.0), &mut label));
            canvas.show(ui, &mut store, &mut callbacks);
        })
        .shapes
        .into_iter()
        .find_map(|entry| match entry.shape {
            Shape::Vec(shapes) if !shapes.is_empty() => Some(shapes),
            _ => None,
        })
        .unwrap()
    };
    let styled = draw(
        0.0,
        style
            .with_gradient(Color32::RED, Color32::BLUE)
            .with_halo(EdgeHalo::new(Color32::GREEN, 5.0))
            .with_source_marker(EdgeMarkerKind::Circle)
            .with_target_marker(EdgeMarkerKind::ArrowClosed)
            .with_marker_scale(2.0)
            .with_marker_color(Color32::MAGENTA),
    );
    let [
        Shape::Mesh(glow),
        Shape::Mesh(stroke),
        Shape::Circle(source),
        Shape::Path(target),
    ] = styled.as_slice()
    else {
        panic!("expected halo, ribbon and markers");
    };
    assert!(glow.is_valid() && stroke.is_valid());
    assert!(
        glow.vertices
            .iter()
            .any(|vertex| vertex.color == Color32::GREEN)
    );
    // Both trims and marker chords consume part of the original 200-point gradient.
    let interval = jellyflow::resolve_edge_stroke_interval(
        200.,
        10.,
        20.,
        1.,
        2.,
        EdgeMarkerKind::Circle,
        EdgeMarkerKind::ArrowClosed,
    )
    .unwrap();
    let radius = |d| 6. - 4. * interval.progress(d) as f32;
    assert!((glow.calc_bounds().height() - (radius(interval.shaft.start) + 5.) * 2.).abs() < 0.001);
    for d in [interval.shaft.start, interval.shaft.end] {
        let t = interval.progress(d) as f32;
        let color: Color32 = (egui::Rgba::from(Color32::RED) * (1. - t)
            + egui::Rgba::from(Color32::BLUE) * t)
            .into();
        let expected = pos2(140. + d as f32, 150. + radius(d));
        assert!(
            stroke
                .vertices
                .iter()
                .any(|v| v.color == color && v.pos.distance(expected) < 0.001)
        );
    }
    assert_point(source.center, pos2(157.6, 150.0));
    assert!((source.radius - 7.6).abs() < 0.01);
    assert_eq!(source.fill, Color32::MAGENTA);
    assert_point(target.points[0], pos2(320.0, 150.0));
    assert_eq!(target.fill, Color32::MAGENTA);
    let solid = draw(
        0.1,
        style
            .with_color(Color32::RED)
            .without_halo()
            .with_line_cap(StrokeCap::Square)
            .with_source_marker(EdgeMarkerKind::None)
            .with_target_marker(EdgeMarkerKind::None),
    );
    let [Shape::Mesh(mesh)] = solid.as_slice() else {
        panic!("expected one solid ribbon");
    };
    let core_bounds = |mesh: &egui::Mesh| {
        let mut rect = Rect::NOTHING;
        for vertex in &mesh.vertices {
            if vertex.color != Color32::TRANSPARENT {
                rect.extend_with(vertex.pos);
            }
        }
        rect
    };
    assert_eq!(core_bounds(mesh).x_range(), egui::Rangef::new(144.2, 322.4));
    let marked = style.with_target_marker(EdgeMarkerKind::Circle);
    let unit_scale = draw(0.12, marked.with_marker_scale(1.));
    assert_eq!(draw(0.12, marked), unit_scale);
    let no_markers = draw(
        0.12,
        style
            .with_target_marker(EdgeMarkerKind::None)
            .with_source_marker(EdgeMarkerKind::None),
    );
    assert_ne!(unit_scale, no_markers);
    for invalid in [f32::NAN, f32::INFINITY, -2., 0.] {
        assert_eq!(draw(0.13, marked.with_marker_scale(invalid)), no_markers);
    }
    let unmarked = EdgeStyle::default().with_target_marker(EdgeMarkerKind::None);
    for invalid in [f32::NAN, f32::INFINITY, -2.0, 0.0] {
        let uniform = draw(0.15, unmarked.with_taper(8.0, invalid));
        assert!(
            matches!(uniform.as_slice(), [Shape::Mesh(mesh)] if (core_bounds(mesh).height() - 8.0).abs() < 0.01)
        );
        let fallback = draw(0.16, unmarked.with_taper(invalid, invalid));
        assert!(
            matches!(fallback.as_slice(), [Shape::Mesh(mesh)] if (core_bounds(mesh).height() - 2.0).abs() < 0.01)
        );
    }
    let dashed = draw(
        0.2,
        style.with_dash(12.0, 8.0).with_line_cap(StrokeCap::Round),
    );
    assert!(
        matches!(&dashed[0], Shape::Mesh(mesh) if mesh.is_valid() && mesh.vertices.len() > 100)
    );
}

fn viewport_changes(response: &FlowCanvasResponse) -> Vec<ViewportTransform> {
    response
        .events
        .iter()
        .filter_map(|event| match event {
            CanvasEvent::ViewportChanged { viewport, .. } => Some(*viewport),
            _ => None,
        })
        .collect()
}

#[test]
fn minimap_override_preserves_scene_and_clicks_once_at_custom_padding() {
    use jellyflow::{CanvasProfile, MiniMapProjection, ViewInsets, ViewSize};
    use jellyflow_egui::MiniMapStyle;
    let mut profile = CanvasProfile::default();
    let insets = ViewInsets::new(27.0, 33.0, 47.0, 55.0);
    profile.scene.minimap_insets = Some(insets);
    profile.scene.minimap_min_viewport = ViewSize::new(650.0, 200.0);
    let style = MiniMapStyle::default()
        .with_inner_padding_px(21.0)
        .with_size(vec2(182.0, 121.0));
    let mut canvas = FlowCanvasState::new(profile).with_appearance(
        CanvasAppearance::default()
            .with_minimap(MiniMapPlacement::TopLeft)
            .with_minimap_style(style),
    );
    let ctx = egui::Context::default();
    let mut store = store_with_graph_clipboard();
    step_canvas(&ctx, &mut canvas, &mut store, 0.0, vec![]);
    assert_eq!(canvas.minimap_bounds(), None);
    let style = style.with_min_viewport(Vec2::ZERO);
    canvas.appearance.minimap_style = style.with_insets(ViewInsets::all(10.0));
    step_canvas(&ctx, &mut canvas, &mut store, 0.1, vec![]);
    assert_eq!(
        canvas.minimap_bounds().unwrap().origin,
        ViewPoint::new(10.0, 10.0)
    );
    canvas.appearance.minimap_style = style;
    step_canvas(&ctx, &mut canvas, &mut store, 0.2, vec![]);
    let panel = canvas.minimap_bounds().unwrap();
    assert_eq!(panel.origin, ViewPoint::new(55.0, 27.0));
    assert_eq!(panel.size, ViewSize::new(182.0, 121.0));
    let size = ViewSize::new(640.0, 480.0);
    let world = MiniMapProjection::world_bounds(
        &store,
        canvas.engine.view(),
        &canvas.engine.presentation(&store),
        size,
    )
    .unwrap();
    let map = MiniMapProjection::build(world, panel, 21.0).unwrap();
    let pos = pos2(56.0, 28.0);
    let mut expected = canvas.engine.viewport();
    expected.pan = map.viewport_pan_for_center(
        map.minimap_to_canvas(ViewPoint::new(pos.x, pos.y)),
        expected,
        size,
    );
    let response = step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.3,
        vec![
            Event::PointerMoved(pos),
            button(pos, true),
            button(pos, false),
        ],
    );
    assert_eq!(viewport_changes(&response), [expected]);
    assert_eq!(canvas.engine.viewport(), expected);
    canvas.appearance.minimap = MiniMapPlacement::Hidden;
    step_canvas(&ctx, &mut canvas, &mut store, 0.4, vec![]);
    assert_eq!(canvas.engine.minimap_panel_rect(), None);
    assert_eq!(canvas.engine.profile().scene.minimap_insets, Some(insets));
    assert_eq!(
        canvas.engine.profile().scene.minimap_min_viewport,
        profile.scene.minimap_min_viewport
    );
}

#[test]
fn reduce_motion_snap_reaches_the_next_response_once() {
    for sync_between_frames in [false, true] {
        let mut canvas = FlowCanvasState::default();
        let ctx = egui::Context::default();
        let mut store = store_with_graph_clipboard();
        step_canvas(&ctx, &mut canvas, &mut store, 0.0, vec![]);
        let target = ViewportTransform {
            pan: CanvasPoint::new(90.0, 25.0),
            zoom: 1.5,
        };
        canvas.navigate_to(target, Some(ViewportTransition::millis(500)));
        assert!(canvas.engine.needs_tick());
        canvas.reduce_motion = true;
        if sync_between_frames {
            canvas.navigate_forward(None);
        }
        let response = step_canvas(&ctx, &mut canvas, &mut store, 0.1, vec![]);
        assert_eq!(viewport_changes(&response), [target]);
        assert_eq!(canvas.engine.viewport(), target);
        assert!(!canvas.engine.needs_tick());
        assert!(
            viewport_changes(&step_canvas(&ctx, &mut canvas, &mut store, 0.2, vec![])).is_empty()
        );
    }
}

#[test]
fn paused_external_drag_termination_allows_the_next_pointer_capture() {
    use jellyflow::{ViewRect, ViewSize};
    use jellyflow_egui::ExternalDragPayload;
    for minimap in [false, true] {
        let outside = pos2(700.0, 500.0);
        for end in [
            Some(button(outside, false)),
            Some(Event::PointerGone),
            Some(key(Key::Escape, Modifiers::NONE, true)),
            None,
        ] {
            let ctx = egui::Context::default();
            let mut store = store_with_graph_clipboard();
            let mut canvas = FlowCanvasState::default();
            if minimap {
                canvas.appearance.minimap = MiniMapPlacement::TopLeft;
            } else {
                canvas.set_occluders(vec![ViewRect::new(
                    ViewPoint::default(),
                    ViewSize::new(100.0, 100.0),
                )]);
            }
            step_canvas(&ctx, &mut canvas, &mut store, 0.0, vec![]);
            let start = pos2(50.0, 50.0);
            assert_eq!(
                hit(&canvas, &store, start),
                if minimap {
                    HitTarget::MiniMap
                } else {
                    HitTarget::Occluder
                }
            );
            canvas.begin_external_drag(ExternalDragPayload::new("op", "Operation"));
            step_canvas(
                &ctx,
                &mut canvas,
                &mut store,
                0.1,
                vec![Event::PointerMoved(start), button(start, true)],
            );
            assert!(canvas.active_external_drag().is_some());
            assert!(canvas.engine.presentation(&store).drop_preview.is_none());
            if end.is_none() {
                canvas.cancel_external_drag();
            }
            let response = step_canvas(
                &ctx,
                &mut canvas,
                &mut store,
                0.2,
                end.into_iter().collect(),
            );
            assert!(response.external_drop().is_none());
            assert!(canvas.active_external_drag().is_none());
            step_canvas(
                &ctx,
                &mut canvas,
                &mut store,
                0.3,
                vec![button(outside, false)],
            );
            let open = pos2(380.0, 320.0);
            step_canvas(
                &ctx,
                &mut canvas,
                &mut store,
                0.4,
                vec![Event::PointerMoved(open), button(open, true)],
            );
            assert_eq!(
                canvas.engine.captured_button(),
                Some(jellyflow::PointerButton::Left)
            );
        }
    }
}

#[test]
fn animated_edges_survive_dash_gaps_but_idle_when_static_or_clipped() {
    let mut graph = Graph::new();
    let [a, b] = [40.0, 143.0].map(|x| {
        graph.add_node(
            Node::new("node", CanvasPoint::new(x, 60.0), ())
                .with_fixed_size(CanvasSize::new(100.0, 50.0)),
        )
    });
    graph.add_edge(Edge::between_nodes(a, b).with_route(EdgeRoute::Straight));
    let mut store = GraphStore::new(graph);
    let ctx = egui::Context::default();
    let mut canvas = FlowCanvasState::default();
    let mut draw = |time, style, reduce, clipped| {
        canvas.reduce_motion = reduce;
        let mut animated = false;
        let out = run_frame(&ctx, raw_frame(time, vec![]), |ui| {
            if clipped {
                ui.set_clip_rect(Rect::from_min_size(Pos2::ZERO, Vec2::splat(30.0)));
            }
            let mut resolve = |_: &GraphStore, _| style;
            let mut render = card;
            let mut cb = FlowCanvasCallbacks::new(&mut render);
            cb.edge_style = Some(&mut resolve);
            animated = canvas.show(ui, &mut store, &mut cb).animated;
        });
        let painted = out
            .shapes
            .iter()
            .any(|s| matches!(&s.shape, Shape::Vec(v) if !v.is_empty()));
        (animated, painted)
    };
    let style = EdgeStyle::default()
        .with_target_marker(jellyflow::EdgeMarkerKind::None)
        .with_dash(4.0, 16.0)
        .with_animated(10.0);
    assert_eq!(draw(0.0, style, false, false), (true, true));
    assert_eq!(draw(0.5, style, false, false), (true, false));
    assert_eq!(draw(0.6, style, true, false), (false, true));
    assert!(!draw(0.7, style, false, true).0);
    for idle in [
        style.with_animated(0.0),
        style.with_animated(f32::NAN),
        style.with_animated(f32::INFINITY),
        style.with_solid().with_animated(36.0),
        style.with_dash(0.0, 5.0),
    ] {
        assert_eq!(draw(1.0, idle, false, false), (false, true));
    }
}

#[test]
fn wire_preview_advances_and_schedules_repaint_unless_motion_is_reduced() {
    use jellyflow_egui::EdgeStyleTarget;
    let mut graph = Graph::new();
    let node = graph.add_node(
        Node::new("left", CanvasPoint::new(100.0, 150.0), ())
            .with_fixed_size(CanvasSize::new(160.0, 100.0)),
    );
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default().with_spatial_preset();
    canvas.select_node(&store, Some(node));
    let ctx = egui::Context::default();
    let start = pos2(276.0, 200.0);
    step_canvas(&ctx, &mut canvas, &mut store, 0.0, vec![]);
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.1,
        vec![Event::PointerMoved(start), button(start, true)],
    );
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.2,
        vec![Event::PointerMoved(pos2(500.0, 200.0))],
    );
    let mut draw = |time, reduce| {
        canvas.reduce_motion = reduce;
        let out = run_frame(&ctx, raw_frame(time, vec![]), |ui| {
            let mut resolve = |_: &GraphStore, target| {
                assert!(matches!(target, EdgeStyleTarget::ConnectionPreview { .. }));
                EdgeStyle::default()
                    .with_color(Color32::MAGENTA)
                    .with_dash(8.0, 6.0)
                    .with_animated(10.0)
            };
            let mut render = card;
            let mut cb = FlowCanvasCallbacks::new(&mut render);
            cb.edge_style = Some(&mut resolve);
            assert_eq!(canvas.show(ui, &mut store, &mut cb).animated, !reduce);
        });
        if !reduce {
            assert!(
                out.viewport_output[&egui::ViewportId::ROOT]
                    .repaint_delay
                    .is_zero()
            );
        }
        out.shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Mesh(mesh) => {
                    let core: Vec<Pos2> = mesh
                        .vertices
                        .iter()
                        .filter(|v| v.color == Color32::MAGENTA)
                        .map(|v| v.pos)
                        .collect();
                    (!core.is_empty()).then_some(core)
                }
                _ => None,
            })
            .expect("missing preview dash")
    };
    assert_ne!(draw(0.3, false), draw(0.5, false));
    assert_eq!(draw(0.7, true), draw(0.9, true));
}

#[test]
fn inset_target_port_and_explicit_backoff_trim_shaft_and_marker_across_bend() {
    use jellyflow::EdgeMarkerKind;
    let mut graph = Graph::new();
    let [a, b] = [40.0, 340.0].map(|x| {
        graph.add_node(
            Node::new("node", CanvasPoint::new(x, 120.0), ())
                .with_fixed_size(CanvasSize::new(100.0, 60.0)),
        )
    });
    let output = graph.add_port(Port::new(a, "out", PortDirection::Out));
    let input = graph.add_port(Port::new(b, "in", PortDirection::In));
    graph.add_edge(
        Edge::between_ports(a, output, b, input)
            .with_route(EdgeRoute::polyline())
            .with_waypoints(vec![
                CanvasPoint::new(350.0, 80.0),
                CanvasPoint::new(350.0, 150.0),
            ]),
    );
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default();
    let out = run_frame(&egui::Context::default(), raw_frame(0.0, vec![]), |ui| {
        let mut render =
            |ui: &mut egui::Ui, graph: &GraphStore, node: &mut NodeRenderContext<'_>| {
                card(ui, graph, node);
                let (port, side, x) = if node.id() == a {
                    (output, HandlePosition::Right, 132.0)
                } else {
                    (input, HandlePosition::Left, 360.0)
                };
                node.track_port(
                    ui,
                    port,
                    side,
                    Rect::from_min_size(pos2(x, 146.0), Vec2::splat(8.0)),
                );
            };
        let mut resolve = |_: &GraphStore, _| {
            EdgeStyle::default()
                .with_solid()
                .with_target_marker(EdgeMarkerKind::ArrowClosed)
                .with_endpoint_backoff(0.0, 4.0)
        };
        let mut cb = FlowCanvasCallbacks::new(&mut render);
        cb.edge_style = Some(&mut resolve);
        canvas.show(ui, &mut store, &mut cb);
    });
    let shapes = out
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            Shape::Vec(v) if !v.is_empty() => Some(v),
            _ => None,
        })
        .unwrap();
    let [.., Shape::Mesh(shaft), Shape::Path(marker)] = shapes.as_slice() else {
        panic!("missing shaft or arrow")
    };
    // 20 px inset + 1.5 px clearance + 4 px style trim crosses the final 10 px segment;
    // ArrowClosed trims the painted shaft 6.8 px back into the triangle base while keeping the
    // marker tip at `tip`.
    let tip = pos2(350.0, 134.5);
    let shaft_end_expected = tip - vec2(0.0, 6.8);
    let has_core = |p: Pos2| {
        shaft
            .vertices
            .iter()
            .any(|v| v.color != Color32::TRANSPARENT && v.pos.distance(p) < 0.05)
    };
    assert!(has_core(shaft_end_expected));
    assert!(has_core(shaft_end_expected - vec2(1.0, 0.0)));
    assert!(has_core(shaft_end_expected + vec2(1.0, 0.0)));
    let shaft_end = shaft
        .vertices
        .iter()
        .filter(|v| v.color != Color32::TRANSPARENT && (v.pos.x - 350.0).abs() <= 1.5)
        .map(|v| v.pos.y)
        .fold(f32::NEG_INFINITY, f32::max);
    assert!(shaft_end >= shaft_end_expected.y && shaft_end <= shaft_end_expected.y + 1.01);
    assert_point(marker.points[0], tip);
    assert_point(
        (marker.points[1] + marker.points[2].to_vec2()) * 0.5,
        tip - vec2(0.0, 9.5),
    );
}

#[test]
fn invalid_opacity_and_corner_radius_keep_dimmed_minimap_strips_inside_nodes() {
    use jellyflow_egui::{
        BackgroundPattern, BackgroundVignette, CanvasBackground, CanvasChromeStyle,
        MiniMapNodeStyle,
    };
    let [fill, bar] = [Color32::YELLOW, Color32::MAGENTA];
    let mut graph = Graph::new();
    let [left, right] = [40.0, 320.0].map(|x| {
        graph.add_node(
            Node::new("node", CanvasPoint::new(x, 100.0), ())
                .with_fixed_size(CanvasSize::new(160.0, 100.0)),
        )
    });
    graph.add_edge(Edge::between_nodes(left, right).with_route(EdgeRoute::Straight));
    let mut store = GraphStore::new(graph);
    let ctx = egui::Context::default();
    let mut canvas = FlowCanvasState::default();
    canvas.appearance.minimap = MiniMapPlacement::BottomRight;
    step_canvas(&ctx, &mut canvas, &mut store, 0.0, vec![]);
    canvas.set_emphasis_mode(EmphasisMode::custom_nodes([left]));
    let defaults = CanvasChromeStyle::default();
    for (invalid, radius) in [
        (f32::NAN, -4.0),
        (f32::INFINITY, f32::NAN),
        (f32::NEG_INFINITY, f32::INFINITY),
    ] {
        canvas.appearance.minimap_style.node_corner_radius = radius;
        canvas.appearance.chrome = defaults
            .with_dimmed_edge_opacity(invalid)
            .with_dimmed_minimap_opacity(invalid);
        canvas.appearance.background = Some(
            CanvasBackground::new(BackgroundPattern::None)
                .with_vignette(BackgroundVignette::subtle_dark().with_strength(invalid)),
        );
        let out = run_frame(&ctx, raw_frame(0.1, vec![]), |ui| {
            let mut render = card;
            let mut cb = FlowCanvasCallbacks::new(&mut render);
            let mut style = |_: &GraphStore, _| {
                MiniMapNodeStyle::default()
                    .with_fill(fill)
                    .with_border(Color32::RED)
                    .with_accent_bar(bar)
            };
            cb.minimap_style = Some(&mut style);
            let mut edge = |_: &GraphStore, _| EdgeStyle::default().with_color(Color32::GREEN);
            cb.edge_style = Some(&mut edge);
            canvas.show(ui, &mut store, &mut cb);
        });
        assert!(
            !out.shapes.iter().any(|s| matches!(s.shape, Shape::Mesh(_))),
            "invalid vignette must be disabled"
        );
        let expected = Color32::GREEN.gamma_multiply(defaults.dimmed_edge_opacity);
        assert!(out.shapes.iter().any(|s| match &s.shape {
            Shape::Vec(v) => matches!(
                v.first(),
                Some(Shape::Mesh(mesh)) if mesh.vertices.iter().any(|v| v.color == expected)
            ),
            _ => false,
        }));
        let rect = |color| {
            out.shapes
                .iter()
                .find_map(|s| match &s.shape {
                    Shape::Rect(r) if r.fill == color => Some(r.rect),
                    _ => None,
                })
                .expect("missing minimap shape")
        };
        for opacity in [1.0, defaults.dimmed_minimap_opacity] {
            let node = rect(fill.gamma_multiply(opacity));
            let strip = rect(bar.gamma_multiply(opacity));
            assert!(node.contains_rect(strip));
            assert_eq!(strip.width(), node.width());
            assert_eq!(strip.top(), node.top() + 1.0);
            assert_eq!(strip.height(), 2.0);
        }
    }
}

#[test]
fn blur_ends_paste_gesture_and_cut_round_trips_without_external_content() {
    let ctx = egui::Context::default();
    let mut canvas = FlowCanvasState::default();
    let mut store = store_with_graph_clipboard();
    let mut step = |time, events| step_canvas(&ctx, &mut canvas, &mut store, time, events);
    step(0., vec![]);
    let p = pos2(90., 110.);
    let click = || vec![Event::PointerMoved(p), button(p, true), button(p, false)];
    step(0.1, click());
    assert!(!step(0.2, vec![key(Key::V, Modifiers::COMMAND, true)]).changed);
    step(0.3, vec![Event::WindowFocused(false)]);
    step(0.4, click());
    let menu = step(0.5, vec![Event::Paste("menu".into())]);
    assert_eq!(menu.paste_request.unwrap().text.as_deref(), Some("menu"));
    assert!(!step(0.6, vec![key(Key::V, Modifiers::COMMAND, false)]).changed);
    step(0.61, vec![key(Key::V, Modifiers::COMMAND, true)]);
    step(0.62, vec![Event::WindowFocused(false)]);
    step(0.63, click());
    step(0.64, vec![]);
    assert!(!step(0.65, vec![key(Key::V, Modifiers::COMMAND, false)]).changed);
    let cut = step(0.7, vec![Event::Cut]);
    assert!(cut.changed && cut.events.contains(&CanvasEvent::ClipboardCopied));
    assert!(store.graph().nodes.is_empty());
    assert!(
        step_canvas(
            &ctx,
            &mut canvas,
            &mut store,
            0.8,
            vec![Event::Paste(String::new())]
        )
        .changed
    );
    assert_eq!(store.graph().nodes.len(), 1);
}

#[test]
fn read_only_source_renders_directly_with_a_disabled_port() {
    let mut graph: Graph = Graph::new();
    let id = graph.add_node(Node::new("card", CanvasPoint::new(40., 40.), ()));
    let port = graph.add_port(Port::new(id, "in", PortDirection::In));
    let mut source = jellyflow::ReadOnly::new(graph);
    let mut canvas = FlowCanvasState::default();
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let output = run_frame(&ctx, raw_frame(0., vec![]), |ui| {
        let mut render = |ui: &mut egui::Ui,
                          _: &jellyflow::ReadOnly<Graph>,
                          node: &mut NodeRenderContext<'_>| {
            let (rect, _) = ui.allocate_exact_size(vec2(100., 50.), Sense::hover());
            node.track_port(
                ui,
                port,
                HandlePosition::Left,
                Rect::from_center_size(rect.left_center(), Vec2::splat(8.)),
            );
        };
        canvas.show(ui, &mut source, &mut FlowCanvasCallbacks::new(&mut render));
    });
    assert_eq!(
        canvas.engine.view().node_size(id),
        Some(CanvasSize::new(100., 50.))
    );
    assert!(
        output
            .platform_output
            .accesskit_update
            .unwrap()
            .nodes
            .iter()
            .any(|(_, n)| n.label() == Some("left port") && n.is_disabled())
    );
}

#[test]
fn select_when_selected_arbitrates_stationary_hover_and_scopes_native_selection() {
    let ctx = egui::Context::default();
    let mut canvases = [FlowCanvasState::default(), FlowCanvasState::default()];
    let mut stores = [store_with_graph_clipboard(), store_with_graph_clipboard()];
    for canvas in &mut canvases {
        let mut profile = *canvas.engine.profile();
        profile.text = TextDragPolicy::SelectWhenSelected;
        canvas.engine.set_profile(profile);
    }
    let mut step = |time, events, mods| {
        let mut input = raw_frame(time, events);
        input.events.insert(0, Event::ModifiersChanged(mods));
        let mut text = Rect::NOTHING;
        let mut ids = [egui::Id::NULL; 2];
        let mut copied = [false; 2];
        let out = run_frame(&ctx, input, |ui| {
            for (i, (canvas, store)) in canvases.iter_mut().zip(&mut stores).enumerate() {
                let mut child = ui.new_child(egui::UiBuilder::new().id_salt(i).max_rect(
                    Rect::from_min_size(pos2(i as f32 * 320., 0.), vec2(320., 480.)),
                ));
                let mut draw =
                    |ui: &mut egui::Ui, _: &GraphStore, node: &mut NodeRenderContext<'_>| {
                        let r = node.selectable_text(ui, "Select this excerpt");
                        if i == 0 {
                            text = r.rect;
                        }
                    };
                let r = canvas.show(&mut child, store, &mut FlowCanvasCallbacks::new(&mut draw));
                ids[i] = r.response.id;
                copied[i] = r.events.contains(&CanvasEvent::ClipboardCopied);
            }
        });
        (
            text,
            out.platform_output.cursor_icon,
            canvases.each_ref().map(|c| c.has_text_selection(&ctx)),
            ids,
            copied,
        )
    };
    let (text, _, _, ids, _) = step(0., vec![], Modifiers::NONE);
    let start = text.left_center() + vec2(3., 0.);
    let end = text.right_center() - vec2(3., 0.);
    assert_ne!(
        step(0.1, vec![Event::PointerMoved(start)], Modifiers::NONE).1,
        egui::CursorIcon::Text
    );
    step(
        0.2,
        vec![button(start, true), button(start, false)],
        Modifiers::NONE,
    );
    assert_eq!(step(0.3, vec![], Modifiers::NONE).1, egui::CursorIcon::Text);
    for mods in [Modifiers::SHIFT, Modifiers::COMMAND] {
        assert_ne!(
            step(0.4, vec![Event::ModifiersChanged(mods)], mods).1,
            egui::CursorIcon::Text
        );
    }
    step(
        0.5,
        vec![
            Event::ModifiersChanged(Modifiers::NONE),
            button(start, true),
        ],
        Modifiers::NONE,
    );
    step(0.6, vec![Event::PointerMoved(end)], Modifiers::NONE);
    assert_eq!(
        step(0.7, vec![button(end, false)], Modifiers::NONE).2,
        [true, false]
    );
    assert_eq!(
        step(0.8, vec![Event::Copy], Modifiers::NONE).4,
        [false, false]
    );
    ctx.memory_mut(|m| m.request_focus(ids[1]));
    assert_eq!(
        step(
            0.9,
            vec![key(Key::Escape, Modifiers::NONE, true)],
            Modifiers::NONE
        )
        .2,
        [true, false]
    );
    ctx.memory_mut(|m| m.request_focus(ids[0]));
    assert_eq!(
        step(
            1.,
            vec![key(Key::Escape, Modifiers::NONE, true)],
            Modifiers::NONE
        )
        .2,
        [false, false]
    );
}

#[test]
fn same_graph_reload_invalidates_pending_paste_key() {
    let ctx = egui::Context::default();
    let mut canvas = FlowCanvasState::default();
    let mut store = store_with_graph_clipboard();
    step_canvas(&ctx, &mut canvas, &mut store, 0., vec![]);
    let p = pos2(90., 110.);
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.1,
        vec![Event::PointerMoved(p), button(p, true), button(p, false)],
    );
    let down = step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.2,
        vec![key(Key::V, Modifiers::COMMAND, true)],
    );
    assert!(down.response.has_focus() && !down.changed);
    store.reload_graph(store.graph().clone()).unwrap();
    let id = *store.graph().nodes.keys().next().unwrap();
    assert!(store.copy_to_clipboard([id]));
    let up = step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.3,
        vec![key(Key::V, Modifiers::COMMAND, false)],
    );
    assert!(!up.changed && up.paste_request.is_none());
    let late = step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.4,
        vec![Event::Paste("late".into())],
    );
    assert!(!late.changed && late.paste_request.is_none());
    assert_eq!(store.graph().nodes.len(), 1);
}

#[test]
fn unlabeled_primary_reaches_custom_size_and_paint_callbacks() {
    let mut graph: Graph = Graph::new();
    let [a, b] = [50., 400.].map(|x| {
        graph.add_node(
            Node::new("card", CanvasPoint::new(x, 90.), ())
                .with_fixed_size(CanvasSize::new(90., 50.)),
        )
    });
    let edge = graph.add_edge(Edge::between_nodes(a, b));
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default();
    let mut scene = canvas.engine.profile().scene;
    scene.include_unlabeled_edge_labels = true;
    canvas.engine.set_scene_settings(scene);
    let mut measured = false;
    let mut painted = false;
    run_frame(&egui::Context::default(), raw_frame(0., vec![]), |ui| {
        let mut node = |_: &mut egui::Ui, _: &GraphStore, _: &mut NodeRenderContext<'_>| {};
        let mut measure =
            |_: &egui::Painter, _: &GraphStore, label: &jellyflow_egui::EdgeLabelContext| {
                assert!(label.text.is_empty());
                measured = true;
                vec2(64., 20.)
            };
        let mut paint =
            |ui: &mut egui::Ui, _: &GraphStore, label: jellyflow_egui::EdgeLabelContext| {
                assert!(label.text.is_empty());
                painted = true;
                ui.label("custom");
            };
        let mut cb = FlowCanvasCallbacks::new(&mut node);
        cb.edge_label = Some(ScreenOverlay::with_size_resolver(&mut measure, &mut paint));
        canvas.show(ui, &mut store, &mut cb);
    });
    assert!(measured && painted && canvas.engine.edge_label_bounds(edge).is_some());
}

#[test]
fn drag_across_sibling_canvases_copies_only_origin_text() {
    let ctx = egui::Context::default();
    let mut canvases = [FlowCanvasState::default(), FlowCanvasState::default()];
    let mut stores = [store_with_graph_clipboard(), store_with_graph_clipboard()];
    for c in &mut canvases {
        let mut profile = *c.engine.profile();
        profile.text = TextDragPolicy::SelectText;
        c.engine.set_profile(profile);
    }
    let mut step = |time, events| {
        let mut labels = [Rect::NOTHING; 2];
        let out = run_frame(&ctx, raw_frame(time, events), |ui| {
            for (i, (canvas, store)) in canvases.iter_mut().zip(&mut stores).enumerate() {
                let mut child = ui.new_child(egui::UiBuilder::new().id_salt(i).max_rect(
                    Rect::from_min_size(pos2(i as f32 * 320., 0.), vec2(320., 480.)),
                ));
                let mut draw =
                    |ui: &mut egui::Ui, _: &GraphStore, node: &mut NodeRenderContext<'_>| {
                        labels[i] = node
                            .selectable_text(ui, ["Alpha origin", "Sibling only"][i])
                            .rect;
                    };
                canvas.show(&mut child, store, &mut FlowCanvasCallbacks::new(&mut draw));
            }
        });
        (
            labels,
            out.platform_output.commands,
            canvases.each_ref().map(|c| c.has_text_selection(&ctx)),
        )
    };
    let ([a, b], _, _) = step(0., vec![]);
    let start = a.left_center() + vec2(1., 0.);
    let end = b.right_center();
    step(0.1, vec![Event::PointerMoved(start), button(start, true)]);
    step(0.2, vec![Event::PointerMoved(a.right_center())]);
    step(0.3, vec![Event::PointerMoved(end)]);
    assert_eq!(step(0.4, vec![button(end, false)]).2, [true, false]);
    let (_, commands, _) = step(0.5, vec![Event::Copy]);
    let copied: Vec<_> = commands
        .iter()
        .filter_map(|cmd| match cmd {
            egui::OutputCommand::CopyText(text) => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(copied, ["Alpha origin"]);
}

#[test]
fn child_viewport_range_does_not_own_root_clipboard_or_escape() {
    let ctx = egui::Context::default();
    let child = egui::ViewportId::from_hash_of("child");
    let mut canvases = [FlowCanvasState::default(), FlowCanvasState::default()];
    let mut stores = [store_with_graph_clipboard(), store_with_graph_clipboard()];
    for (canvas, store) in canvases.iter_mut().zip(&stores) {
        let mut profile = *canvas.engine.profile();
        profile.text = TextDragPolicy::SelectText;
        canvas.engine.set_profile(profile);
        canvas
            .engine
            .select_node(store, store.graph().nodes.keys().next().copied());
    }
    let mut step = |i: usize, time, events| {
        let mut raw = raw_frame(time, events);
        if i == 1 {
            raw.viewport_id = child;
            raw.viewports.insert(
                child,
                egui::ViewportInfo {
                    parent: Some(egui::ViewportId::ROOT),
                    ..Default::default()
                },
            );
        }
        let mut range = false;
        let mut copied = false;
        let mut rect = Rect::NOTHING;
        run_frame(&ctx, raw, |ui| {
            let mut draw = |ui: &mut egui::Ui, _: &GraphStore, n: &mut NodeRenderContext<'_>| {
                rect = n.selectable_text(ui, "viewport label").rect;
            };
            let r = canvases[i].show(ui, &mut stores[i], &mut FlowCanvasCallbacks::new(&mut draw));
            r.response.request_focus();
            copied = r.events.contains(&CanvasEvent::ClipboardCopied);
            range = canvases[i].has_text_selection(&ctx);
        });
        (rect, range, copied)
    };
    let text = step(1, 0., vec![]).0;
    let p = text.left_center() + vec2(1., 0.);
    let end = text.right_center();
    step(1, 0.1, vec![Event::PointerMoved(p), button(p, true)]);
    step(1, 0.2, vec![Event::PointerMoved(end)]);
    assert!(step(1, 0.3, vec![button(end, false)]).1);
    step(0, 0.4, vec![]);
    step(
        0,
        0.5,
        vec![Event::PointerMoved(p), button(p, true), button(p, false)],
    );
    let (_, range, copied) = step(0, 0.6, vec![Event::Copy]);
    assert!(!range && copied);
    assert!(step(0, 0.7, vec![Event::Cut]).2);
    step(0, 0.8, vec![key(Key::Escape, Modifiers::NONE, true)]);
    assert!(step(1, 0.9, vec![]).1);
}

fn copied_text(out: &FullOutput) -> Option<&str> {
    out.platform_output
        .commands
        .iter()
        .find_map(|cmd| match cmd {
            egui::OutputCommand::CopyText(text) => Some(text.as_str()),
            _ => None,
        })
}

#[test]
fn graph_copy_and_cut_replace_prior_os_text_until_external_copy() {
    for cut in [false, true] {
        let ctx = egui::Context::default();
        let mut canvas = FlowCanvasState::default();
        let mut store = store_with_graph_clipboard();
        let original = *store.graph().nodes.keys().next().unwrap();
        canvas.select_node(&store, Some(original));
        let mut step = |time, events| {
            let mut response = None;
            let output = run_frame(&ctx, raw_frame(time, events), |ui| {
                let r = canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut card));
                r.response.request_focus();
                response = Some(r);
            });
            (response.unwrap(), output)
        };
        step(0., vec![]);
        let mut os = String::from("prior");
        let (r, out) = step(0.1, vec![if cut { Event::Cut } else { Event::Copy }]);
        assert_eq!(r.changed, cut);
        if let Some(text) = copied_text(&out) {
            os = text.to_owned();
        }
        assert!(!os.is_empty() && os != "prior");
        let paste = step(0.2, vec![Event::Paste(os.clone())]).0;
        assert!(paste.changed && paste.paste_request.is_none());
        for (time, text) in [(0.3, "hello"), (0.4, os.as_str())] {
            let r = step(time, vec![Event::Paste(text.into())]).0;
            assert!(!r.changed);
            assert_eq!(r.paste_request.unwrap().text.as_deref(), Some(text));
        }
        assert_eq!(store.graph().nodes.len(), if cut { 1 } else { 2 });
    }
}

#[test]
fn cut_key_and_native_echo_are_consumed_once() {
    for reverse in [false, true] {
        let ctx = egui::Context::default();
        let mut canvas = FlowCanvasState::default();
        let mut store = store_with_graph_clipboard();
        canvas.select_node(&store, store.graph().nodes.keys().next().copied());
        let mut step = |time, events| {
            let mut copied = 0;
            run_frame(&ctx, raw_frame(time, events), |ui| {
                let r = canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut card));
                r.response.request_focus();
                copied = r
                    .events
                    .iter()
                    .filter(|e| **e == CanvasEvent::ClipboardCopied)
                    .count();
                assert!(!ui.input(|i| i.events.contains(&Event::Cut)));
            });
            copied
        };
        step(0., vec![]);
        let mut events = vec![key(Key::X, Modifiers::COMMAND, true), Event::Cut];
        if reverse {
            events.reverse();
        }
        assert_eq!(step(0.1, events), 1);
        assert_eq!(step(0.2, vec![Event::Cut]), 0);
        step(0.3, vec![key(Key::X, Modifiers::COMMAND, false)]);
        assert!(store.graph().nodes.is_empty());
    }
}

#[test]
fn paste_batch_cannot_cross_focus_or_reload_in_either_order() {
    for reload in [false, true] {
        for release_first in [false, true] {
            for payload in [
                Event::Paste("late".into()),
                Event::PasteImage(std::sync::Arc::new(egui::ColorImage::filled(
                    [1, 1],
                    Color32::WHITE,
                ))),
            ] {
                let ctx = egui::Context::default();
                let mut canvases = [FlowCanvasState::default(), FlowCanvasState::default()];
                let mut stores = [store_with_graph_clipboard(), store_with_graph_clipboard()];
                let mut step = |stores: &mut [GraphStore; 2], time, events| {
                    step_split_canvases(&ctx, &mut canvases, stores, time, events)
                };
                let ids = step(&mut stores, 0., vec![]).map(|r| r.response.id);
                ctx.memory_mut(|m| m.request_focus(ids[usize::from(reload)]));
                step(
                    &mut stores,
                    0.1,
                    vec![key(Key::V, Modifiers::COMMAND, true)],
                );
                if reload {
                    stores[1].reload_graph(stores[1].graph().clone()).unwrap();
                } else {
                    ctx.memory_mut(|m| m.request_focus(ids[1]));
                }
                let mut events = vec![payload, key(Key::V, Modifiers::COMMAND, false)];
                if release_first {
                    events.reverse();
                }
                let batch = step(&mut stores, 0.2, events);
                assert!(
                    batch.iter().all(|r| !r.changed
                        && r.paste_request.is_none()
                        && r.paste_images.is_empty())
                );
                let fresh = step(&mut stores, 0.3, vec![Event::Paste("fresh".into())]);
                assert_eq!(
                    fresh[1].paste_request.as_ref().unwrap().text.as_deref(),
                    Some("fresh")
                );
            }
        }
    }
}

#[test]
fn focused_sibling_observes_fresh_document_and_ime_blocks_until_release() {
    let ctx = egui::Context::default();
    let mut canvases = [FlowCanvasState::default(), FlowCanvasState::default()];
    let mut stores = [store_with_graph_clipboard(), store_with_graph_clipboard()];
    let mut step = |stores: &mut [GraphStore; 2], time, events| {
        step_split_canvases(&ctx, &mut canvases, stores, time, events)
    };
    let id = step(&mut stores, 0., vec![])[1].response.id;
    ctx.memory_mut(|m| m.request_focus(id));
    step(&mut stores, 0.1, vec![]);
    stores[1].reload_graph(stores[1].graph().clone()).unwrap();
    let node = *stores[1].graph().nodes.keys().next().unwrap();
    stores[1].copy_to_clipboard([node]);
    let fresh = step(&mut stores, 0.2, vec![Event::Paste("new".into())]);
    assert_eq!(
        fresh[1].paste_request.as_ref().unwrap().text.as_deref(),
        Some("new")
    );
    step(
        &mut stores,
        0.3,
        vec![
            Event::Ime(egui::ImeEvent::Preedit {
                text: "a".into(),
                active_range_chars: None,
            }),
            key(Key::V, Modifiers::COMMAND, true),
        ],
    );
    step(
        &mut stores,
        0.4,
        vec![Event::Ime(egui::ImeEvent::Commit("a".into()))],
    );
    let up = step(
        &mut stores,
        0.5,
        vec![key(Key::V, Modifiers::COMMAND, false)],
    );
    assert!(!up[1].changed && up[1].paste_request.is_none());
    assert!(
        step(
            &mut stores,
            0.6,
            vec![
                key(Key::V, Modifiers::COMMAND, true),
                key(Key::V, Modifiers::COMMAND, false)
            ]
        )[1]
        .changed
    );
}

#[test]
fn selectable_text_stays_behind_overlapping_button_and_reload_breaks_click() {
    let mut graph = Graph::new();
    let [back, front] = [0, 1].map(|z| {
        graph.add_node(
            Node::new("card", CanvasPoint::new(60. + z as f32 * 50., 80.), ())
                .with_z_index(z)
                .with_fixed_size(CanvasSize::new(170., 45.)),
        )
    });
    let mut store = GraphStore::new(graph);
    let ctx = egui::Context::default();
    let mut canvas = FlowCanvasState::default();
    let mut profile = *canvas.engine.profile();
    profile.text = TextDragPolicy::SelectText;
    canvas.engine.set_profile(profile);
    let mut step = |store: &mut GraphStore, time, events| {
        let mut label = Rect::NOTHING;
        let mut control = Rect::NOTHING;
        let mut clicked = false;
        let out = run_frame(&ctx, raw_frame(time, events), |ui| {
            let mut draw = |ui: &mut egui::Ui, _: &GraphStore, n: &mut NodeRenderContext<'_>| {
                if n.id() == back {
                    ui.painter().rect_filled(n.rect, 3, Color32::DARK_GRAY);
                    let text = n.selectable_text(ui, "Behind the foreground");
                    assert_eq!(text.layer_id, ui.layer_id());
                    label = text.rect;
                } else {
                    ui.painter().rect_filled(n.rect, 3, Color32::DARK_BLUE);
                    if time >= 1. {
                        control = n.rect;
                        return;
                    }
                    let button = ui.add_sized([120., 25.], egui::Button::new("Foreground"));
                    n.nodrag_response(&button);
                    control = button.rect;
                    clicked = button.clicked();
                }
            };
            canvas.show(ui, store, &mut FlowCanvasCallbacks::new(&mut draw));
        });
        let overlap = label.intersect(control);
        assert!(overlap.is_positive());
        (overlap.center(), clicked, out)
    };
    let (p, _, out) = step(&mut store, 0., vec![]);
    let lower = out
        .shapes
        .iter()
        .position(
            |s| matches!(&s.shape, Shape::Text(t) if t.galley.text() == "Behind the foreground"),
        )
        .unwrap();
    let higher = out
        .shapes
        .iter()
        .position(|s| matches!(&s.shape, Shape::Rect(r) if r.fill == Color32::DARK_BLUE))
        .unwrap();
    assert!(lower < higher);
    step(
        &mut store,
        0.1,
        vec![Event::PointerMoved(p), button(p, true)],
    );
    assert!(step(&mut store, 0.2, vec![button(p, false)]).1);
    step(&mut store, 0.6, vec![button(p, true)]);
    store.reload_graph(store.graph().clone()).unwrap();
    assert!(!step(&mut store, 0.7, vec![button(p, false)]).1);
    let p = step(&mut store, 1., vec![]).0;
    step(
        &mut store,
        1.1,
        vec![Event::PointerMoved(p), button(p, true), button(p, false)],
    );
    assert!(canvas.engine.view().selection().nodes.contains(&front));
}

#[test]
fn native_word_line_and_shift_ranges_survive_blur_and_own_cut() {
    for policy in [
        TextDragPolicy::SelectText,
        TextDragPolicy::SelectWhenSelected,
    ] {
        let mut store = store_with_graph_clipboard();
        let id = *store.graph().nodes.keys().next().unwrap();
        let ctx = egui::Context::default();
        let mut canvas = FlowCanvasState::default();
        let mut profile = *canvas.engine.profile();
        profile.text = policy;
        canvas.engine.set_profile(profile);
        canvas.select_node(&store, Some(id));
        let mut step = |time, events| {
            let mut text = Rect::NOTHING;
            let mut response = None;
            let out = run_frame(&ctx, raw_frame(time, events), |ui| {
                let mut draw =
                    |ui: &mut egui::Ui, _: &GraphStore, n: &mut NodeRenderContext<'_>| {
                        text = n.selectable_text(ui, "Alpha beta gamma").rect;
                    };
                let r = canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut draw));
                assert!(!r.events.contains(&CanvasEvent::ClipboardCopied));
                response = Some(r.response.id);
            });
            assert!(canvas.engine.view().selection().nodes.contains(&id));
            assert_eq!(store.graph().nodes.len(), 1);
            (
                text,
                canvas.has_text_selection(&ctx),
                copied_text(&out).map(str::to_owned),
                response.unwrap(),
            )
        };
        let (text, _, _, widget) = step(0., vec![]);
        let p = text.left_center() + vec2(10., 0.);
        let click = || vec![Event::PointerMoved(p), button(p, true), button(p, false)];
        step(0.1, click());
        assert!(step(0.2, click()).1);
        assert_eq!(step(0.21, vec![Event::Copy]).2.as_deref(), Some("Alpha"));
        assert!(step(0.3, click()).1);
        assert_eq!(
            step(0.31, vec![Event::Copy]).2.as_deref(),
            Some("Alpha beta gamma")
        );
        step(1., vec![button(p, true)]);
        step(1.1, vec![Event::PointerMoved(text.center())]);
        assert!(step(1.2, vec![button(text.center(), false)]).1);
        let end = text.right_bottom() - vec2(1., 2.);
        let shift = |pressed| Event::PointerButton {
            pos: end,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::SHIFT,
        };
        assert!(
            step(
                2.,
                vec![
                    Event::ModifiersChanged(Modifiers::SHIFT),
                    Event::PointerMoved(end),
                    shift(true)
                ]
            )
            .1
        );
        step(2.05, vec![shift(false)]);
        let copied = step(
            2.1,
            vec![
                Event::ModifiersChanged(Modifiers::NONE),
                key(Key::C, Modifiers::COMMAND, true),
                Event::Copy,
            ],
        )
        .2
        .unwrap();
        assert!(copied.ends_with("gamma"), "{policy:?}: {copied}");
        assert!(step(2.2, vec![Event::WindowFocused(false)]).1);
        ctx.memory_mut(|m| m.request_focus(widget));
        let cut = step(
            2.3,
            vec![
                Event::WindowFocused(true),
                key(Key::X, Modifiers::COMMAND, true),
                Event::Cut,
            ],
        );
        assert_eq!(cut.2.as_deref(), Some(copied.as_str()));
        assert!(!step(2.4, vec![key(Key::Escape, Modifiers::NONE, true)]).1);
        assert!(
            !ctx.plugin::<egui::text_selection::LabelSelectionState>()
                .lock()
                .has_selection()
        );
    }
}

#[test]
fn simultaneous_trackpad_scroll_and_zoom_emit_one_user_change() {
    let ctx = egui::Context::default();
    let mut canvas = FlowCanvasState::default().with_preset(jellyflow::InputPreset::Trackpad);
    let mut store = store_with_graph_clipboard();
    step_canvas(&ctx, &mut canvas, &mut store, 0., vec![]);
    let pos = pos2(300., 200.);
    let events = vec![
        Event::PointerMoved(pos),
        Event::Zoom(1.5),
        Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(4., 3.),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            modifiers: Modifiers::NONE,
        },
    ];
    run_frame(&ctx, raw_frame(0.1, events), |ui| {
        let delta = ui.input(|i| i.smooth_scroll_delta());
        assert!(delta.length_sq() > 0.);
        let r = canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut card));
        assert_eq!(ui.input(|i| i.smooth_scroll_delta()), Vec2::ZERO);
        let v = canvas.engine.viewport();
        assert_eq!(v.zoom, 1.5);
        assert_point(
            pos2(v.pan.x * v.zoom, v.pan.y * v.zoom),
            pos + (delta - pos.to_vec2()) * v.zoom,
        );
        assert!(
            matches!(r.events.as_slice(), [CanvasEvent::ViewportChanged {origin: jellyflow::ChangeOrigin::User, viewport}] if *viewport == v)
        );
    });
}

#[test]
fn overview_ports_are_disabled_for_scene_and_override() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut graph = Graph::new();
    let node = graph.add_node(
        Node::new("card", CanvasPoint::new(120., 120.), ())
            .with_fixed_size(CanvasSize::new(120., 50.)),
    );
    let port = graph.add_port(Port::new(node, "input", PortDirection::In));
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default();
    let mut scene = canvas.engine.profile().scene;
    scene.compact_zoom = Some(0.8);
    scene.overview_zoom = Some(0.4);
    canvas.engine.set_scene_settings(scene);
    let mut run = |canvas: &mut FlowCanvasState, time, disabled| {
        let out = run_frame(&ctx, raw_frame(time, vec![]), |ui| {
            let mut draw = |ui: &mut egui::Ui, _: &GraphStore, n: &mut NodeRenderContext<'_>| {
                n.track_port(
                    ui,
                    port,
                    HandlePosition::Left,
                    Rect::from_center_size(n.rect.left_center(), Vec2::splat(8.)),
                );
            };
            canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut draw));
        });
        assert!(
            out.platform_output
                .accesskit_update
                .unwrap()
                .nodes
                .iter()
                .any(|(_, n)| n.label() == Some("left port") && n.is_disabled() == disabled)
        );
    };
    run(&mut canvas, 0., false);
    canvas.set_node_lod_override(node, Some(NodeLod::Overview));
    run(&mut canvas, 0.1, true);
    canvas.clear_node_lod_overrides();
    canvas
        .engine
        .set_viewport(ViewportTransform::new(CanvasPoint::default(), 0.3).unwrap());
    run(&mut canvas, 0.2, true);
    assert_eq!(canvas.lod(), NodeLod::Overview);
}

#[test]
fn unfocused_escape_and_secondary_press_clear_only_local_text_ownership() {
    let ctx = egui::Context::default();
    let child = egui::ViewportId::from_hash_of("second");
    let mut canvases = [FlowCanvasState::default(), FlowCanvasState::default()];
    let mut stores = [store_with_graph_clipboard(), store_with_graph_clipboard()];
    for canvas in &mut canvases {
        let mut profile = *canvas.engine.profile();
        profile.text = TextDragPolicy::SelectText;
        canvas.engine.set_profile(profile);
    }
    let mut step = |i: usize, time, events| {
        let mut raw = raw_frame(time, events);
        if i == 1 {
            raw.viewport_id = child;
            raw.viewports.insert(
                child,
                egui::ViewportInfo {
                    parent: Some(egui::ViewportId::ROOT),
                    ..Default::default()
                },
            );
        }
        let mut owned = false;
        run_frame(&ctx, raw, |ui| {
            let mut draw = |ui: &mut egui::Ui, _: &GraphStore, n: &mut NodeRenderContext<'_>| {
                n.selectable_text(ui, "Native text");
            };
            let r = canvases[i].show(ui, &mut stores[i], &mut FlowCanvasCallbacks::new(&mut draw));
            r.response.surrender_focus();
            owned = canvases[i].has_text_selection(&ctx);
        });
        owned
    };
    let start = pos2(62., 87.);
    let end = pos2(111., 87.);
    for (i, time) in [(1, 0.), (0, 1.), (0, 2.)] {
        step(i, time, vec![]);
        step(
            i,
            time + 0.1,
            vec![Event::PointerMoved(start), button(start, true)],
        );
        step(i, time + 0.2, vec![Event::PointerMoved(end)]);
        assert!(step(i, time + 0.3, vec![button(end, false)]));
        if i == 0 {
            let clear = if time == 1. {
                key(Key::Escape, Modifiers::NONE, true)
            } else {
                Event::PointerButton {
                    pos: pos2(350., 300.),
                    button: PointerButton::Secondary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                }
            };
            step(0, time + 0.4, vec![clear]);
            assert!(!step(0, time + 0.5, vec![]));
            assert!(step(1, time + 0.6, vec![]));
        }
    }
}

#[test]
fn sibling_cards_keep_drag_local_and_graph_paste_clears_native_range() {
    let ctx = egui::Context::default();
    let mut graph = Graph::new();
    let [left, _] = [60., 320.].map(|x| {
        graph.add_node(
            Node::new("card", CanvasPoint::new(x, 80.), ())
                .with_fixed_size(CanvasSize::new(160., 60.)),
        )
    });
    let mut store = GraphStore::new(graph);
    assert!(store.copy_to_clipboard([left]));
    let mut canvas = FlowCanvasState::default();
    let mut profile = *canvas.engine.profile();
    profile.text = TextDragPolicy::SelectText;
    canvas.engine.set_profile(profile);
    let mut step = |time, events| {
        let mut labels = [Rect::NOTHING; 2];
        let out = run_frame(&ctx, raw_frame(time, events), |ui| {
            let mut draw = |ui: &mut egui::Ui, _: &GraphStore, n: &mut NodeRenderContext<'_>| {
                let i = usize::from(n.id() != left);
                labels[i] = n.selectable_text(ui, ["Origin", "Other"][i]).rect;
            };
            canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut draw));
        });
        (labels, copied_text(&out).map(str::to_owned))
    };
    let [a, b] = step(0., vec![]).0;
    let start = a.left_center() + vec2(1., 0.);
    step(0.1, vec![Event::PointerMoved(start), button(start, true)]);
    step(0.2, vec![Event::PointerMoved(a.right_center())]);
    step(0.3, vec![Event::PointerMoved(b.center())]);
    step(0.4, vec![button(b.center(), false)]);
    assert_eq!(step(0.5, vec![Event::Copy]).1.as_deref(), Some("Origin"));
    step(0.6, vec![Event::Paste(String::new())]);
    assert_eq!(store.graph().nodes.len(), 3);
    assert!(!canvas.has_text_selection(&ctx));
    assert!(
        !ctx.plugin::<egui::text_selection::LabelSelectionState>()
            .lock()
            .has_selection()
    );
}

#[test]
fn external_drag_cannot_resume_in_a_replacement_document_after_leaving() {
    let ctx = egui::Context::default();
    let mut canvas = FlowCanvasState::default();
    let mut first = GraphStore::new(Graph::new());
    let mut second = GraphStore::new(Graph::new());
    let inside = pos2(280., 160.);
    let outside = pos2(700., 160.);
    let payload = jellyflow_egui::ExternalDragPayload::new("item", "Item");
    step_canvas(&ctx, &mut canvas, &mut first, 0., vec![]);
    canvas.begin_external_drag(payload.clone());
    step_canvas(
        &ctx,
        &mut canvas,
        &mut first,
        0.1,
        vec![button(inside, true)],
    );
    assert!(canvas.engine.presentation(&first).drop_preview.is_some());
    step_canvas(
        &ctx,
        &mut canvas,
        &mut first,
        0.2,
        vec![Event::PointerMoved(outside)],
    );
    assert!(canvas.engine.presentation(&first).drop_preview.is_none());
    step_canvas(
        &ctx,
        &mut canvas,
        &mut second,
        0.3,
        vec![Event::PointerMoved(inside)],
    );
    assert!(canvas.engine.presentation(&second).drop_preview.is_none());
    let blocked = step_canvas(
        &ctx,
        &mut canvas,
        &mut second,
        0.4,
        vec![button(inside, false)],
    );
    assert!(blocked.external_drop().is_none());
    assert!(
        !blocked
            .events
            .iter()
            .any(|e| matches!(e, CanvasEvent::DropRequested { .. }))
    );
    assert!(canvas.active_external_drag().is_none());
    canvas.begin_external_drag(payload.clone());
    let next = step_canvas(
        &ctx,
        &mut canvas,
        &mut second,
        0.5,
        vec![button(inside, true), button(inside, false)],
    );
    assert_eq!(next.external_drop().unwrap().payload, payload);
}
