use egui::{Event, Key, Modifiers, PointerButton, Sense, pos2, vec2};
use jellyflow::{
    CanvasEvent, CanvasPoint, CanvasSize, Edge, EdgeRoute, Graph, GraphStore, HitTarget, Node,
    ViewPoint,
};
use jellyflow_egui::{FlowCanvasCallbacks, FlowCanvasState, MiniMapPlacement, NodeRenderContext};

use super::support::{
    button, hit, key, raw_frame, run_frame, step_canvas, store_with_graph_clipboard,
};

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
    profile.motion = jellyflow::MotionProfile::instant();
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
        let output = run_frame(&egui, raw, |ui| {
            let mut draw = |_: &mut egui::Ui, _: &GraphStore, ctx: &mut NodeRenderContext<'_>| {
                roles.push((ctx.id(), ctx.is_dragged(), ctx.is_drag_root()));
            };
            let mut cb = FlowCanvasCallbacks::new(&mut draw);
            drop_out = canvas.show(ui, store, &mut cb).external_drop();
        });
        if time == 0.10 {
            let colors = &canvas.appearance.theme.drop;
            assert!(output.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Rect(r) if r.fill==colors.merge_fill && r.stroke.color==colors.merge_stroke)));
        }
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
                crate::support::configure_minimap(&mut canvas, |m| {
                    m.placement = MiniMapPlacement::TopLeft
                });
            } else {
                canvas.set_occluders(&[ViewRect::new(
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
