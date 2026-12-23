use gpui::{
    AppContext as _, Entity, Focusable as _, Keystroke, Modifiers, MouseButton, Styled as _,
    TestAppContext, VisualTestContext, div, point, px,
};
use jellyflow::{
    CanvasEvent, CanvasInput, CanvasPoint, Edge, EdgeAnchor, ExternalDragInput, Graph, GraphChange,
    GraphStore, Node, NodeId, NodeSizing,
};
use jellyflow_gpui::{
    DropPreviewOverlay, ExternalDragPayload, FlowCanvas, FlowCanvasEvent, drop_preview_renderer,
    node_renderer,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::support::{mount_canvas, mount_with_side_pane, secondary_keystroke};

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
            .with_drop_handler(|target, _view, request| {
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
        .with_drop_handler(move |store, _view, request| {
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
