use jellyflow::{
    ApplyOutcome, CanvasEngine, CanvasInput, CanvasPoint, CanvasProfile, CanvasRect, CanvasSize,
    CanvasView, EdgeAnchor, Graph, GraphStore, InputContext, LogicalKey, ModifiersState, Node,
    PointerButton, PointerSample, SelectionMode, ViewPoint,
};

use super::support::{VIEWPORT, key, pointer, two_node_store};

#[test]
fn engine_handles_drag_snap_connect_marquee_and_delete() {
    let (mut store, n1, p1, n2, p2) = two_node_store();
    let mut profile = CanvasProfile::workflow();
    profile.gestures.alignment_snap_px = Some(8.0);
    let mut engine = CanvasEngine::new(profile);
    pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerDown,
        (400.0, 80.0),
    );
    let move_out = pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerMove,
        (400.0, 43.0),
    );
    assert!(move_out.redraw);
    let pres = engine.presentation(&store);
    assert!(pres.dragging_nodes.contains(&n2));
    assert!((pres.drag_delta.y - (-40.0)).abs() < 0.01);
    assert!(!pres.alignment_guides.is_empty());

    let released = pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerUp,
        (400.0, 43.0),
    );
    assert!(matches!(
        released.last_apply_outcome().cloned(),
        Some(ApplyOutcome::Applied(_))
    ));
    assert_eq!(store.graph().nodes[&n2].pos.y, 0.0);

    pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerDown,
        (200.0, 50.0),
    );
    pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerMove,
        (320.0, 50.0),
    );
    let connection = pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerUp,
        (320.0, 50.0),
    );
    let Some(ApplyOutcome::Applied(receipt)) = connection.last_apply_outcome().cloned() else {
        panic!("expected a connected edge");
    };
    let edge_id = receipt.delta.added_edges[0];
    let edge = &store.graph().edges[&edge_id];
    assert_eq!(
        (edge.source, edge.source_anchor, edge.target_anchor),
        (n1, EdgeAnchor::Port(p1), EdgeAnchor::Port(p2))
    );

    pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerDown,
        (-20.0, -20.0),
    );
    pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerMove,
        (600.0, 200.0),
    );
    pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerUp,
        (600.0, 200.0),
    );
    assert_eq!(engine.view().selection().nodes.len(), 2);
    assert!(engine.view().selection().edges.contains(&edge_id));

    let deleted = key(&mut engine, &mut store, LogicalKey::Delete);
    assert!(matches!(
        deleted.last_apply_outcome().cloned(),
        Some(ApplyOutcome::Applied(_))
    ));
    assert!(store.graph().nodes.is_empty());
    assert!(engine.view().selection().is_empty());
}

#[test]
fn backdrop_click_uses_release_position_and_only_raises_selected_group() {
    let mut graph: Graph = Graph::new();
    let size = CanvasSize::new(100.0, 100.0);
    let left = graph.add_node(Node::container_frame(
        "left",
        CanvasRect::new(CanvasPoint::default(), size),
        (),
    ));
    let right = graph.add_node(Node::container_frame(
        "right",
        CanvasRect::new(CanvasPoint::new(100.0, 0.0), size),
        (),
    ));
    let mut store = GraphStore::new(graph);
    let mut profile = CanvasProfile::workflow();
    profile.gestures.container_drag_border_px = 0.0;
    profile.scene.handle_hit_radius_px = 1.0;
    profile.scene.resize_handle_style = jellyflow::ResizeHandleStyle::EightHandles;
    let mut engine = CanvasEngine::new(profile);
    pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerDown,
        (40.0, 12.0),
    );
    pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerUp,
        (40.0, 12.0),
    );
    engine.select_node(&store, Some(right));

    for (selected, draw_order) in [(false, [right, left]), (true, [left, right])] {
        let toggle = |x| {
            PointerSample::new(
                ViewPoint::new(x, 50.0),
                PointerButton::Left,
                ModifiersState::new(false, false, false, false, true),
                VIEWPORT,
                f64::NAN,
                1,
            )
        };
        engine.dispatch(
            &mut store,
            CanvasInput::PointerDown(toggle(98.0)),
            InputContext::default(),
        );
        let click = engine.dispatch(
            &mut store,
            CanvasInput::PointerUp(toggle(102.0)),
            InputContext::default(),
        );
        assert!(click.redraw);
        assert!(!engine.view().selection().nodes.contains(&left));
        assert_eq!(engine.view().selection().nodes.contains(&right), selected);
        assert_eq!(engine.view().draw_order(), draw_order);
    }
}

#[test]
fn node_focus_traverses_reading_order_and_cardinal_neighbors() {
    let mut graph = Graph::<(), (), ()>::new();
    let group = graph.add_node(Node::container_frame(
        "group",
        CanvasRect::new(CanvasPoint::default(), CanvasSize::new(600.0, 400.0)),
        (),
    ));
    let [up, left, center, right, down] = [
        (100.0, 0.0),
        (0.0, 101.0),
        (100.0, 105.0),
        (200.0, 101.0),
        (100.0, 200.0),
    ]
    .map(|(x, y)| graph.add_node(Node::new("focus", CanvasPoint::new(x, y), ())));
    let mut hidden = Node::new("hidden", CanvasPoint::new(102.0, 103.0), ());
    hidden.hidden = true;
    graph.add_node(hidden);
    let mut inert = Node::new("inert", CanvasPoint::new(99.0, 106.0), ());
    inert.selectable = Some(false);
    graph.add_node(inert);
    let store = GraphStore::new(graph);
    let policy = store.policy();
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    for (reverse, order) in [
        (false, [up, left, center, right, down, up]),
        (true, [down, right, center, left, up, down]),
    ] {
        view.selection_mut().clear();
        for expected in order {
            assert_eq!(
                view.focus_next_node(&store, &policy, reverse),
                Some(expected)
            );
            view.selection_mut()
                .select_node(expected, SelectionMode::Replace);
        }
    }
    view.selection_mut()
        .select_node(center, SelectionMode::Replace);
    for (dx, dy, expected) in [
        (1.0, 0.0, right),
        (-1.0, 0.0, left),
        (0.0, -1.0, up),
        (0.0, 1.0, down),
    ] {
        assert_eq!(
            view.focus_directional_node(&store, &policy, dx, dy),
            Some(expected)
        );
    }
    assert_eq!(
        view.focus_directional_node(&store, &policy, f32::NAN, 1.0),
        None
    );

    let mut graph = store.graph().clone();
    for node in graph.nodes.values_mut() {
        node.hidden |= node.id != group;
    }
    let groups = GraphStore::new(graph);
    assert_eq!(view.focus_next_node(&groups, &policy, false), Some(group));
}
