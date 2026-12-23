use jellyflow::{
    BranchSide, CanvasEngine, CanvasEvent, CanvasInput, CanvasSize, DropCommitOutcome, DropIntent,
    Edge, EdgeRoute, ExternalDragInput, Graph, GraphChange, GraphStore, LogicalKey, ModifiersState,
    PointerButton, PointerSample, ResizeHandle, Selection, ViewPoint,
};

use super::support::{
    VIEWPORT, card, drag_move, input_context, key, pointer, press, select_nodes, start_drag,
};

#[test]
fn edit_selection_requests_the_only_visible_selected_node() {
    let mut graph = Graph::<(), (), ()>::new();
    let a = graph.add_node(card(1, 20.0, 30.0));
    let b = graph.add_node(card(2, 220.0, 30.0));
    let mut child = card(3, 400.0, 30.0);
    child.hidden = true;
    let hidden = graph.add_node(child);
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    let edit = |engine: &mut CanvasEngine, store: &mut GraphStore| {
        key(engine, store, LogicalKey::F2, ModifiersState::default())
    };
    select_nodes(&mut engine, &store, [hidden]);
    assert!(edit(&mut engine, &mut store).events.is_empty());
    select_nodes(&mut engine, &store, [hidden, a]);
    let effects = edit(&mut engine, &mut store);
    assert_eq!(effects.events, [CanvasEvent::EditRequested(a)]);
    assert!(effects.last_apply_outcome().cloned().is_none() && !effects.needs_tick);
    assert_eq!(engine.editing_node(), None);
    select_nodes(&mut engine, &store, [hidden, a, b]);
    assert!(edit(&mut engine, &mut store).events.is_empty());
}

#[test]
fn drag_roots_separates_carried_subtree_and_collapses_selected_descendants() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(card(1, 100.0, 100.0));
    let child = graph.add_node(card(2, 220.0, 100.0).with_branch_parent(root, 0));
    let leaf = graph.add_node(card(3, 340.0, 100.0).with_branch_parent(child, 0));
    let target = graph.add_node(card(4, 100.0, 300.0));
    let mut locked = card(5, 500.0, 100.0);
    locked.draggable = Some(false);
    let locked = graph.add_node(locked);
    let mut store = GraphStore::new(graph);

    let mut profile = jellyflow::CanvasProfile::mindmap();
    profile.drop.merge_mode = jellyflow::DropMergeMode::AltOnly;
    profile.drop.single_node_reparent_only = true;
    profile.drop.single_node_merge_only = true;
    let mut engine = CanvasEngine::new(profile);

    // Selecting only root carries [root, child, leaf], but drag_roots stays {root}.
    select_nodes(&mut engine, &store, [root]);
    start_drag(&mut engine, &mut store, ViewPoint::new(140.0, 120.0));
    drag_move(&mut engine, &mut store, ViewPoint::new(140.0, 320.0));
    let pres = engine.presentation(&store);
    assert_eq!(pres.drag_roots.iter().copied().collect::<Vec<_>>(), [root]);
    assert_eq!(
        pres.dragging_nodes.iter().copied().collect::<Vec<_>>(),
        [root, child, leaf]
    );
    let alt = ModifiersState::new(false, true, false, false, false);
    let mod_effects = engine.dispatch(
        &mut store,
        CanvasInput::ModifiersChanged(alt),
        input_context(),
    );
    assert!(mod_effects.redraw);
    assert_eq!(
        engine.presentation(&store).drop_preview.unwrap().intent,
        DropIntent::MergeInto { target }
    );
    let up = engine.dispatch_with_drop_handler(
        &mut store,
        CanvasInput::PointerUp(PointerSample::new(
            ViewPoint::new(140.0, 320.0),
            PointerButton::Left,
            alt,
            VIEWPORT,
            0.0,
            1,
        )),
        input_context(),
        |source, _, request| {
            assert_eq!(request.preview.intent, DropIntent::MergeInto { target });
            assert_eq!(request.drag_roots, [root]);
            assert_eq!(request.dragging_nodes, [root, child, leaf]);
            assert!(request.external_payload_id.is_none());
            let mut batch = request.default_batch;
            batch.changes.push(GraphChange::SetNodesMuted {
                nodes: vec![target],
                muted: true,
            });
            DropCommitOutcome::from_apply(source.apply_change_batch(&batch), true)
        },
    );
    assert!(up.events.iter().any(|event| matches!(
        event,
        CanvasEvent::DropCommitted {
            drag_roots,
            dragging_nodes,
            ..
        } if drag_roots == &[root] && dragging_nodes == &[root, child, leaf]
    )));
    for _ in 0..20 {
        engine.dispatch(
            &mut store,
            CanvasInput::Tick { dt_secs: 0.05 },
            input_context(),
        );
    }
    assert!(!engine.needs_tick());
    assert!(store.undo());

    // Selecting both root and its branch child collapses drag_roots to {root} when carrying subtrees.
    select_nodes(&mut engine, &store, [root, child]);
    start_drag(&mut engine, &mut store, ViewPoint::new(140.0, 120.0));
    drag_move(&mut engine, &mut store, ViewPoint::new(140.0, 320.0));
    let pres = engine.presentation(&store);
    assert_eq!(pres.drag_roots.iter().copied().collect::<Vec<_>>(), [root]);
    assert_eq!(
        pres.dragging_nodes.iter().copied().collect::<Vec<_>>(),
        [root, child, leaf]
    );
    assert!(matches!(
        pres.drop_preview.unwrap().intent,
        DropIntent::AsChild { parent, .. } if parent == target
    ));
    engine.dispatch(&mut store, CanvasInput::PointerCancel, input_context());

    // Mixing a locked card excludes the locked card from drag_roots while blocking single-node drops.
    select_nodes(&mut engine, &store, [root, locked]);
    start_drag(&mut engine, &mut store, ViewPoint::new(140.0, 120.0));
    drag_move(&mut engine, &mut store, ViewPoint::new(140.0, 320.0));
    let pres = engine.presentation(&store);
    assert_eq!(pres.drag_roots.iter().copied().collect::<Vec<_>>(), [root]);
    assert!(!pres.dragging_nodes.contains(&locked));
    assert!(matches!(
        pres.drop_preview.unwrap().intent,
        DropIntent::Canvas { .. }
    ));
    engine.dispatch(&mut store, CanvasInput::PointerCancel, input_context());

    // With alt_disables_drag_carry = false, starting a drag while holding Alt still carries subtree.
    profile.gestures.alt_disables_drag_carry = false;
    engine.set_profile(profile);
    select_nodes(&mut engine, &store, [root]);
    engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(PointerSample::new(
            ViewPoint::new(140.0, 120.0),
            PointerButton::Left,
            alt,
            VIEWPORT,
            0.0,
            1,
        )),
        input_context(),
    );
    engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(PointerSample::new(
            ViewPoint::new(140.0, 320.0),
            PointerButton::Left,
            alt,
            VIEWPORT,
            0.1,
            0,
        )),
        input_context(),
    );
    let pres = engine.presentation(&store);
    assert_eq!(pres.drag_roots.iter().copied().collect::<Vec<_>>(), [root]);
    assert_eq!(
        pres.dragging_nodes.iter().copied().collect::<Vec<_>>(),
        [root, child, leaf]
    );
    assert_eq!(
        pres.drop_preview.unwrap().intent,
        DropIntent::MergeInto { target }
    );
}

#[test]
fn stationary_modifiers_changed_refreshes_drag_resize_bend_and_external_drag() {
    let mut graph: Graph = Graph::new();
    let mut a_node = card(1, 100.0, 100.0).with_fixed_size(CanvasSize::new(160.0, 80.0));
    a_node.resizable = Some(true);
    let a = graph.add_node(a_node);
    let b = graph.add_node(card(2, 340.0, 100.0));
    let edge = graph.add_edge(Edge::between_nodes(a, b).with_route(EdgeRoute::Orthogonal {
        center: None,
        offset: 20.0,
        step_position: 0.5,
    }));
    let mut store = GraphStore::new(graph);
    let mut profile = jellyflow::CanvasProfile::mindmap();
    profile.drop.merge_mode = jellyflow::DropMergeMode::AltOnly;
    profile.gestures.grid_snap = Some(CanvasSize::new(20.0, 20.0));
    profile.gestures.alignment_snap_px = None;
    let mut engine = CanvasEngine::new(profile);
    engine.sync(&store);

    let none = ModifiersState::default();
    let alt = ModifiersState::new(false, true, false, false, false);
    let shift = ModifiersState::new(true, false, false, false, false);

    // 1. Card drag: stationary Alt toggles AltOnly merge even over the outer 36% edge;
    //    stationary Shift toggles axis-lock; duplicate modifiers cause zero redraw.
    start_drag(&mut engine, &mut store, ViewPoint::new(140.0, 120.0));
    // Hover over b's left 20% edge (b is at x=340..420, y=100..140 -> x=352, y=120).
    drag_move(&mut engine, &mut store, ViewPoint::new(352.0, 120.0));
    assert_eq!(
        engine.presentation(&store).drop_preview.unwrap().intent,
        DropIntent::AsChild {
            parent: b,
            side: BranchSide::Left
        }
    );
    let to_alt = engine.dispatch(
        &mut store,
        CanvasInput::ModifiersChanged(alt),
        input_context(),
    );
    assert!(to_alt.redraw);
    assert_eq!(
        engine.presentation(&store).drop_preview.unwrap().intent,
        DropIntent::MergeInto { target: b }
    );
    let dup_alt = engine.dispatch(
        &mut store,
        CanvasInput::ModifiersChanged(alt),
        input_context(),
    );
    assert!(!dup_alt.redraw);
    let back_none = engine.dispatch(
        &mut store,
        CanvasInput::ModifiersChanged(none),
        input_context(),
    );
    assert!(back_none.redraw);
    assert_eq!(
        engine.presentation(&store).drop_preview.unwrap().intent,
        DropIntent::AsChild {
            parent: b,
            side: BranchSide::Left
        }
    );
    drag_move(&mut engine, &mut store, ViewPoint::new(200.0, 173.0));
    let before_shift = engine.presentation(&store).drag_delta;
    assert!(before_shift.y.abs() > 1.0);
    let to_shift = engine.dispatch(
        &mut store,
        CanvasInput::ModifiersChanged(shift),
        input_context(),
    );
    assert!(to_shift.redraw);
    assert_eq!(engine.presentation(&store).drag_delta.y, 0.0);
    assert!(!engine.presentation(&store).alignment_guides.is_empty());
    engine.dispatch(&mut store, CanvasInput::PointerCancel, input_context());

    // 2. Node resize: stationary Shift toggles aspect-ratio lock.
    select_nodes(&mut engine, &store, [a]);
    let mount = engine.begin_frame(&store, VIEWPORT);
    let frame = engine.finish_frame(&store, mount, []);
    let br = frame
        .resize_handles()
        .iter()
        .find(|h| h.node == a && h.handle == ResizeHandle::BottomRight)
        .unwrap()
        .screen_pos;
    press(&mut engine, &mut store, br);
    drag_move(
        &mut engine,
        &mut store,
        ViewPoint::new(br.x + 80.0, br.y + 10.0),
    );
    let free_size = engine.presentation(&store).resizing_node.unwrap().size();
    assert!((free_size.width / free_size.height - 2.0).abs() > 0.2);
    let locked = engine.dispatch(
        &mut store,
        CanvasInput::ModifiersChanged(shift),
        input_context(),
    );
    assert!(locked.redraw);
    let locked_size = engine.presentation(&store).resizing_node.unwrap().size();
    assert!((locked_size.width / locked_size.height - 2.0).abs() < 0.05);
    engine.dispatch(&mut store, CanvasInput::PointerCancel, input_context());

    // 3. Edge bend: stationary Alt toggles grid snap bypass.
    let mut edge_sel = Selection::default();
    edge_sel.edges.insert(edge);
    engine.set_selection(&store, edge_sel);
    let mount = engine.begin_frame(&store, VIEWPORT);
    let frame = engine.finish_frame(&store, mount, []);
    let bend_pos = frame
        .bend_handles()
        .iter()
        .find(|h| h.edge == edge)
        .unwrap()
        .screen_pos;
    press(&mut engine, &mut store, bend_pos);
    drag_move(
        &mut engine,
        &mut store,
        ViewPoint::new(bend_pos.x + 13.0, bend_pos.y + 7.0),
    );
    let snapped_center = engine
        .presentation(&store)
        .bending_edge
        .unwrap()
        .route
        .center()
        .unwrap();
    assert_eq!(snapped_center.x % 20.0, 0.0);
    let unsnapped = engine.dispatch(
        &mut store,
        CanvasInput::ModifiersChanged(alt),
        input_context(),
    );
    assert!(unsnapped.redraw);
    let raw_center = engine
        .presentation(&store)
        .bending_edge
        .unwrap()
        .route
        .center()
        .unwrap();
    assert_ne!(raw_center.x % 20.0, 0.0);
    engine.dispatch(&mut store, CanvasInput::PointerCancel, input_context());

    // 4. External drag: stationary Alt flips MergeInto and presentation exposes external_payload_id.
    engine.dispatch(
        &mut store,
        CanvasInput::ExternalDrag(ExternalDragInput::Enter {
            payload_id: "excerpt-1".into(),
            sample: pointer(ViewPoint::new(352.0, 120.0)),
        }),
        input_context(),
    );
    let pres = engine.presentation(&store);
    assert_eq!(pres.external_payload_id.as_deref(), Some("excerpt-1"));
    assert_eq!(
        pres.drop_preview.unwrap().intent,
        DropIntent::AsChild {
            parent: b,
            side: BranchSide::Left
        }
    );
    let ext_alt = engine.dispatch(
        &mut store,
        CanvasInput::ModifiersChanged(alt),
        input_context(),
    );
    assert!(ext_alt.redraw);
    assert_eq!(
        engine.presentation(&store).drop_preview.unwrap().intent,
        DropIntent::MergeInto { target: b }
    );
    let ext_none = engine.dispatch(
        &mut store,
        CanvasInput::ModifiersChanged(none),
        input_context(),
    );
    assert!(ext_none.redraw);
    assert_eq!(
        engine.presentation(&store).drop_preview.unwrap().intent,
        DropIntent::AsChild {
            parent: b,
            side: BranchSide::Left
        }
    );
}
