use jellyflow::GraphSource as _;
use jellyflow::{
    ApplyOutcome, CanvasEngine, CanvasEvent, CanvasInput, CanvasPoint, CanvasProfile, CanvasRect,
    CanvasSize, ChangeBatch, Edge, EdgeAnchor, EdgeEndpointPosition, EdgePathRef, EdgePosition,
    EdgeRoute, FramePlan, Graph, GraphChange, GraphStore, HandlePosition, HitTarget, InputContext,
    InteractionPresentation, KeySample, LogicalKey, MeasuredPort, ModifiersState, Node, NodeLod,
    NodeMeasurement, PathCommand, Port, PortDirection, PortMeasurement, ToolMode, ViewPoint,
    ViewRect, ViewSize, resolve_edge_path, resolve_edge_path_ex,
};

use super::support::{
    RecordingTarget, VIEWPORT, applied, card, drag_move, frame, input_context, key, pointer,
    release, select_nodes, start_drag,
};

use jellyflow::{
    AdornmentPlacement, CursorHint, EdgeLabel, EdgeLabelPlacement as Placement, FocusEffect,
    FrameHits, HullOptions, TextDragPolicy, compute_rounded_hull, knockout_polyline_spans,
    visible_segment_intervals_outside_rects,
};

#[test]
fn opposite_arcs_separate_by_at_least_the_requested_spacing() {
    for (length, spacing) in [(50., 22.), (100., 46.), (1., 22.)] {
        let mut graph: Graph = Graph::new();
        let a = graph.add_node(card(1, 100., 100.));
        let b = graph.add_node(card(2, 180. + length, 100.));
        for (from, to) in [(a, b), (b, a)] {
            graph.add_edge(
                Edge::between_nodes(from, to)
                    .with_label("arc")
                    .with_route(EdgeRoute::arc(0.22)),
            );
        }
        let mut profile = CanvasProfile::default();
        profile.scene.parallel_edge_spacing = spacing;
        let mut engine = CanvasEngine::new(profile);
        let plan = frame(&mut engine, &graph, VIEWPORT);
        assert_eq!(plan.edge_labels().len(), 2);
        let routes: Vec<_> = plan
            .edge_labels()
            .iter()
            .map(|label| engine.view().edge_route(label.edge).unwrap())
            .collect();
        let distance = (routes[0].geometry_midpoint.y - routes[1].geometry_midpoint.y).abs();
        let effective = spacing.min(length * 1.5);
        assert!(distance >= effective);
        assert!((distance - (effective + 0.22 * length)).abs() < 0.001);
    }
}

#[test]
fn arc_handles_degenerate_and_extreme_chords_and_route_switches() {
    let arc = EdgeRoute::arc(EdgeRoute::DEFAULT_ARC_CURVATURE);
    assert!(arc.supports_bend_handle());
    let custom_mid = CanvasPoint::new(150., -90.);
    let bent_arc = arc.with_center(Some(custom_mid));
    assert_eq!(bent_arc.center(), Some(custom_mid));
    assert_eq!(
        serde_json::from_str::<EdgeRoute>(r#"{"kind":"arc"}"#).unwrap(),
        arc
    );
    let endpoints = |x, y| EdgePosition {
        source: EdgeEndpointPosition {
            point: CanvasPoint::new(x, 0.),
            position: HandlePosition::Right,
        },
        target: EdgeEndpointPosition {
            point: CanvasPoint::new(y, 0.),
            position: HandlePosition::Left,
        },
    };
    for k in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 4.01, -4.01] {
        assert!(!EdgeRoute::arc(k).is_valid());
        assert!(resolve_edge_path(EdgeRoute::arc(k), endpoints(0., 50.)).is_none());
    }
    for k in [-4., 4.] {
        let path = resolve_edge_path(EdgeRoute::arc(k), endpoints(-1e30, 1e30)).unwrap();
        assert!(path.is_finite());
        assert_eq!(path.label.point.y, k * 1e30);
    }
    assert!(resolve_edge_path(EdgeRoute::arc(4.), endpoints(-f32::MAX, f32::MAX)).is_none());
    for length in [0., 1e-5] {
        let path = resolve_edge_path_ex(arc, endpoints(0., length), &[], 22.).unwrap();
        assert!(matches!(path.commands[1], PathCommand::LineTo(_)));
        assert_eq!(path.label.point.y, 0.);
    }
    let bend = CanvasPoint::new(20., 30.);
    assert_eq!(
        resolve_edge_path_ex(arc, endpoints(0., 50.), &[bend], 0.)
            .unwrap()
            .commands[1],
        PathCommand::LineTo(bend)
    );
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(1, 0., 0.));
    let b = graph.add_node(card(2, 200., 0.));
    let edge = graph.add_edge(
        Edge::between_nodes(a, b)
            .with_route(EdgeRoute::polyline())
            .with_waypoints(vec![bend]),
    );
    let mut store = GraphStore::new(graph);
    assert!(store.set_edge_route(edge, arc, None).unwrap());
    assert!(store.graph().edges[&edge].waypoints.is_empty());
    assert!(store.undo());
    assert_eq!(store.graph().edges[&edge].waypoints, [bend]);
}

fn absolute(text: &str, point: CanvasPoint) -> EdgeLabel {
    EdgeLabel::new(text).with_placement(Placement::CanvasPoint(point))
}

#[test]
fn extra_label_revision_axes_and_exact_translation_history() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(1, 100., 100.));
    let b = graph.add_node(card(2, 500., 100.));
    let edge = graph.add_edge(Edge::between_nodes(a, b));
    let mut store = GraphStore::new(graph);
    let set = |labels| ChangeBatch::new(vec![GraphChange::SetEdgeExtraLabels { edge, labels }]);
    let before = store.revisions();
    let initial = set(vec![EdgeLabel::new("first")]);
    let receipt = applied(store.apply_change_batch(&initial));
    assert_eq!(receipt.delta.dirty_edges, [edge]);
    let added = store.revisions();
    assert_eq!(added.geometry, before.geometry + 1);
    assert_eq!(added.content, before.content + 1);
    assert_eq!(store.apply_change_batch(&initial), ApplyOutcome::Noop);
    assert_eq!(store.revisions(), added);
    let original = CanvasPoint::new(0.1, 0.2);
    applied(store.apply_change_batch(&set(vec![absolute("first", original)])));
    let placed = store.revisions();
    assert_eq!(placed.geometry, added.geometry + 1);
    assert_eq!(placed.content, added.content);
    let delta = CanvasPoint::new(1e8, -1e8);
    let pending = ChangeBatch::new(vec![GraphChange::TranslateEdgeExtraLabels { edge, delta }])
        .with_expected_geometry_rev(placed.geometry);
    applied(store.apply_change_batch(&set(vec![absolute("edited", original)])));
    let edited = store.revisions();
    assert_eq!(edited.content, placed.content + 1);
    assert_eq!(edited.geometry, placed.geometry);
    assert_eq!(edited.topology, before.topology);
    applied(store.apply_change_batch(&pending));
    assert_eq!(store.revisions().content, edited.content);
    assert_eq!(store.revisions().geometry, edited.geometry + 1);
    assert_eq!(
        store.graph().edges[&edge].extra_labels,
        [absolute("edited", original + delta)]
    );
    assert!(store.undo());
    assert_eq!(
        store.graph().edges[&edge].extra_labels,
        [absolute("edited", original)]
    );
    assert!(store.redo());
    assert_eq!(
        store.graph().edges[&edge].extra_labels,
        [absolute("edited", original + delta)]
    );
    let rev = store.revisions();
    assert!(matches!(
        store.apply_change_batch(&set(vec![absolute(
            "invalid",
            CanvasPoint::new(f32::NAN, 0.)
        )])),
        ApplyOutcome::Rejected(_)
    ));
    assert_eq!(store.revisions(), rev);
    applied(store.apply_change_batch(&set(vec![])));
    assert_eq!(store.revisions().geometry, rev.geometry + 1);
    assert_eq!(store.revisions().content, rev.content + 1);
    assert_eq!(store.revisions().topology, before.topology);
}

#[test]
fn shared_drag_nudge_and_copy_preserve_independent_slots_and_concurrent_edits() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(1, 100., 100.));
    let b = graph.add_node(card(2, 500., 100.));
    let fixed = CanvasPoint::new(375., 205.);
    let along = EdgeLabel::new("quarter").with_placement(Placement::along_path(0.25));
    let edge = graph.add_edge(
        Edge::between_nodes(a, b)
            .with_label("auto")
            .with_route(EdgeRoute::Straight)
            .with_extra_label(along.clone())
            .with_extra_label(absolute("old", fixed)),
    );
    let mut target = RecordingTarget::new(GraphStore::new(graph));
    let mut engine = CanvasEngine::new(CanvasProfile::workflow());
    select_nodes(&mut engine, &target, [a, b]);
    let idle = frame(&mut engine, &target, VIEWPORT);
    assert_eq!(idle.edge_labels().len(), 3);
    start_drag(&mut engine, &mut target, ViewPoint::new(140., 120.));
    let end = ViewPoint::new(200., 210.);
    drag_move(&mut engine, &mut target, end);
    let delta = engine.presentation(&target).drag_delta;
    let moved = frame(&mut engine, &target, VIEWPORT);
    for item in moved.edge_labels() {
        let original = idle
            .edge_labels()
            .iter()
            .find(|label| label.label_index == item.label_index)
            .unwrap();
        assert_eq!(item.canvas_pos, original.canvas_pos + delta);
    }
    assert_eq!(moved.edge_labels().len(), 3);
    applied(target.store.apply_change_batch(&ChangeBatch::new(vec![
        GraphChange::SetEdgeExtraLabels {
            edge,
            labels: vec![along.clone(), absolute("edited", fixed)],
        },
    ])));
    target.edge_scans.set(0);
    applied(
        release(&mut engine, &mut target, end)
            .last_apply_outcome()
            .cloned()
            .unwrap(),
    );
    assert_eq!(target.edge_scans.get(), 1);
    assert_eq!(
        target.store.graph().edges[&edge].extra_labels[1],
        absolute("edited", fixed + delta)
    );
    let before = target.node(a).unwrap().pos;
    let mut bindings = engine.profile().bindings;
    bindings.arrow_key_mode = jellyflow::ArrowKeyMode::NudgeSelection;
    engine.set_input_bindings(bindings);
    target.edge_scans.set(0);
    applied(
        key(
            &mut engine,
            &mut target,
            LogicalKey::ArrowRight,
            ModifiersState::default(),
        )
        .last_apply_outcome()
        .cloned()
        .unwrap(),
    );
    assert_eq!(target.edge_scans.get(), 1);
    let nudge = target.node(a).unwrap().pos - before;
    assert!(nudge.x > 0.);
    let point = fixed + delta + nudge;
    assert_eq!(
        target.store.graph().edges[&edge].extra_labels,
        [along.clone(), absolute("edited", point)]
    );
    let mut clipboard = target.store.copy_subgraph([a, b]);
    let (_, pasted) = target.store.paste_subgraph(&mut clipboard, delta).unwrap();
    assert_eq!(
        target.store.graph().edges[&pasted[0]].extra_labels,
        [along, absolute("edited", point + delta)]
    );
}

#[test]
fn extra_only_proxy_route_is_live_and_visible_even_when_the_wire_is_offscreen() {
    let mut graph: Graph = Graph::new();
    let left = graph.add_node(card(1, 1100., 120.).with_collapsed(true));
    let right = graph.add_node(card(2, 1600., 120.).with_collapsed(true));
    let a = graph.add_node(card(3, 1100., 300.).with_branch_parent(left, 0));
    let b = graph.add_node(card(4, 1600., 300.).with_branch_parent(right, 0));
    let point = CanvasPoint::new(250., 300.);
    let edge = graph.add_edge(Edge::reference(a, b).with_extra_label(absolute("only", point)));
    let mut engine = CanvasEngine::default();
    let plan = frame(&mut engine, &graph, VIEWPORT);
    let facts = graph.edge(edge).unwrap();
    assert_eq!(facts.label_at(0), None);
    assert_eq!(
        facts.label_at(1),
        Some(("only", Placement::CanvasPoint(point)))
    );
    assert_eq!(plan.edge_labels().len(), 1);
    assert_eq!(plan.edge_labels()[0].label_index, 1);
    let delta = CanvasPoint::new(90., 20.);
    let route = engine
        .view()
        .resolve_edge_if_moved(&graph, &facts, &[a, b].into_iter().collect(), delta)
        .unwrap();
    assert!(route.proxied);
    assert_eq!(route.label_anchors[1].point, point + delta);
    assert_eq!(route.geometry_midpoint, route.path.label.point);
    let mut live = InteractionPresentation::default();
    live.dragging_nodes.extend([a, b]);
    live.drag_delta = delta;
    let mut view = engine.view().clone();
    let paint = view.build_edge_paint_plan(&graph, VIEWPORT, &live);
    assert!(matches!(
        paint.resting_edges[0].path,
        EdgePathRef::Dynamic(_)
    ));
}

#[test]
fn splice_reserves_all_annotations_for_the_first_half() {
    let mut graph: Graph = Graph::new();
    let [a, b, mid] = [1, 2, 3].map(|i| graph.add_node(card(i, i as f32 * 200., 100.)));
    let edge = graph.add_edge(
        Edge::between_nodes(a, b)
            .with_label("root")
            .with_label_progress(0.3)
            .with_extra_label(EdgeLabel::new("other")),
    );
    let mut store = GraphStore::new(graph.clone());
    applied(
        store.apply_change_batch(&ChangeBatch::new(vec![GraphChange::SpliceNodeOntoEdge {
            edge,
            node: mid,
            in_anchor: EdgeAnchor::default(),
            out_anchor: EdgeAnchor::default(),
            allow_replace_existing: false,
        }])),
    );
    assert_eq!(store.graph().edges.len(), 2);
    for e in store.graph().edges.values() {
        if e.source == a {
            assert_eq!(e.label, graph.edges[&edge].label);
            assert_eq!(e.extra_labels, graph.edges[&edge].extra_labels);
            assert_eq!(e.label_placement, Placement::along_path(0.3));
        } else {
            assert_eq!(e.label, None);
            assert!(e.extra_labels.is_empty());
            assert_eq!(e.label_placement, Placement::Auto);
        }
    }
    assert!(store.undo());
    assert_eq!(store.graph(), &graph);
}

fn screen_rect(x: f32, y: f32, w: f32, h: f32) -> ViewRect {
    ViewRect::new(ViewPoint::new(x, y), ViewSize::new(w, h))
}

#[test]
fn clipping_unions_occlusions_and_preserves_distances_across_vertices() {
    let p = |x| ViewPoint::new(x, 0.);
    let rects = [
        screen_rect(2., -1., 2., 2.),
        screen_rect(2.5, -1., 0.5, 2.),
        screen_rect(3., -1., 2., 2.),
        screen_rect(5., -1., 1., 2.),
        screen_rect(8., -1., 1., 2.),
        screen_rect(f32::NAN, 0., 1., 1.),
        ViewRect::default(),
    ];
    let mut intervals = vec![];
    visible_segment_intervals_outside_rects(p(0.), p(10.), &rects, &mut intervals);
    assert_eq!(intervals, [(0., 0.2), (0.6, 0.8), (0.9, 1.)]);
    visible_segment_intervals_outside_rects(p(2.), p(6.), &rects, &mut intervals);
    assert!(intervals.is_empty());
    visible_segment_intervals_outside_rects(p(3.), p(3.), &rects, &mut intervals);
    assert!(intervals.is_empty());
    visible_segment_intervals_outside_rects(p(1.), p(1.), &rects, &mut intervals);
    assert_eq!(intervals, [(0., 1.)]);
    visible_segment_intervals_outside_rects(
        p(0.),
        ViewPoint::new(2., 2.),
        &[screen_rect(1., 0., 1., 1.)],
        &mut intervals,
    );
    assert_eq!(intervals, [(0., 1.)]);
    let strips = knockout_polyline_spans(
        &[p(0.), p(4.), p(7.), p(10.)],
        &[40., 44., 47., 50.],
        &rects,
    );
    assert_eq!(
        strips,
        [
            (vec![p(0.), p(2.)], vec![40., 42.]),
            (vec![p(6.), p(7.), p(8.)], vec![46., 47., 48.]),
            (vec![p(9.), p(10.)], vec![49., 50.]),
        ]
    );
}

#[test]
fn indexed_hits_publish_once_per_frame_and_keep_slot_identity_after_removal() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(1, 100., 100.));
    let b = graph.add_node(card(2, 500., 100.));
    let edge = graph.add_edge(
        Edge::between_nodes(a, b)
            .with_extra_label(absolute("one", CanvasPoint::new(250., 300.)))
            .with_extra_label(absolute("two", CanvasPoint::new(400., 300.))),
    );
    let store = GraphStore::new(graph.clone());
    let mut engine = CanvasEngine::default();
    let mut stale = frame(&mut engine, &store, VIEWPORT);
    let mount = engine.begin_frame(&store, VIEWPORT);
    assert!(!engine.publish_frame_hits(&mut stale, FrameHits::default()));
    let mut current = engine.finish_frame(&store, mount, []);
    let rect = screen_rect(140., 110., 50., 20.);
    let mut hits = FrameHits::default();
    hits.push_label(edge, 1, Some(screen_rect(190., 210., 40., 20.)));
    hits.push_label(edge, 2, Some(rect));
    hits.push_label(edge, 1, None);
    hits.push_adornment(a, 7, rect);
    assert!(engine.publish_frame_hits(&mut current, hits));
    assert!(!engine.publish_frame_hits(&mut stale, FrameHits::default()));
    assert_eq!(engine.hit_plan(), Some(&current.hit_plan));
    assert_eq!(current.hit_plan.edge_label_bounds_at(edge, 2), Some(rect));
    assert_eq!(current.hit_plan.edge_label_bounds(edge), None);
    let pick = |frame: &FramePlan, pos| frame.hit_plan.pick(engine.view(), &store, pos);
    let wing = ViewPoint::new(150., 120.);
    assert_eq!(pick(&current, wing), HitTarget::Edge(edge));
    assert_eq!(
        pick(&current, ViewPoint::new(250., 300.)),
        HitTarget::Background
    );
    current
        .hit_plan
        .register_edge_label_bounds_at(edge, 2, ViewRect::default());
    assert_eq!(pick(&current, wing), HitTarget::NodeAdornment(a, 7));
    assert_eq!(
        pick(&current, ViewPoint::new(400., 300.)),
        HitTarget::Edge(edge)
    );
    current.hit_plan.suppress_edge_label_hit_at(edge, 2);
    assert_eq!(
        pick(&current, ViewPoint::new(400., 300.)),
        HitTarget::Background
    );
    let other = GraphStore::new(graph);
    assert_eq!(store.revisions(), other.revisions());
    engine.sync(&other);
    assert!(!engine.publish_frame_hits(&mut current, FrameHits::default()));
    assert!(engine.edge_label_bounds_at(edge, 2).is_none());
}

#[test]
fn adornment_release_requires_the_same_visible_resting_owner_and_slot() {
    let at = ViewPoint::new(180., 120.);
    let rect = screen_rect(170., 110., 20., 20.);
    assert_eq!(
        AdornmentPlacement::right_center()
            .resolve_top_left(screen_rect(100., 100., 80., 40.), rect.size),
        rect.origin
    );
    for action in [
        "click", "drift", "escape", "delete", "fold", "focus", "lod", "replace",
    ] {
        let mut graph: Graph = Graph::new();
        let parent = graph.add_node(card(1, 100., 300.));
        let owner = graph.add_node(card(2, 100., 100.).with_branch_parent(parent, 0));
        let mut store = GraphStore::new(graph);
        let mut engine = CanvasEngine::default();
        let mut plan = frame(&mut engine, &store, VIEWPORT);
        let mut hits = FrameHits::default();
        hits.push_adornment(owner, 42, rect);
        assert!(engine.publish_frame_hits(&mut plan, hits));
        start_drag(&mut engine, &mut store, at);
        let mut end = at;
        match action {
            "drift" => {
                end = ViewPoint::new(410., 300.);
                engine.dispatch(
                    &mut store,
                    CanvasInput::PointerMove(pointer(end)),
                    input_context(),
                );
                assert!(engine.presentation(&store).dragging_nodes.is_empty());
            }
            "escape" => {
                key(
                    &mut engine,
                    &mut store,
                    LogicalKey::Escape,
                    ModifiersState::default(),
                );
            }
            "delete" => {
                store.delete([owner], []);
            }
            "fold" => {
                engine.set_view_collapsed(&store, parent, Some(true));
            }
            "focus" => {
                engine.dispatch(&mut store, CanvasInput::FocusLost, input_context());
            }
            "lod" | "replace" => {
                if action == "lod" {
                    engine.set_node_lod_override(owner, Some(NodeLod::Compact));
                }
                let mut next = frame(&mut engine, &store, VIEWPORT);
                let mut hits = FrameHits::default();
                hits.push_adornment(owner, if action == "replace" { 43 } else { 42 }, rect);
                assert!(engine.publish_frame_hits(&mut next, hits));
            }
            _ => {}
        }
        let result = release(&mut engine, &mut store, end);
        let count = result
            .events
            .iter()
            .filter(
                |e| matches!(e,CanvasEvent::NodeAdornmentClicked {node,slot:42} if *node == owner),
            )
            .count();
        assert_eq!(count, usize::from(action == "click"), "{action}");
        assert!(engine.captured_button().is_none());
        assert!(engine.view().selection().nodes.is_empty());
        if let Some(node) = store.node(owner) {
            assert_eq!(node.pos, CanvasPoint::new(100., 100.));
        }
    }
}

#[test]
fn measured_port_beats_adornment_and_measured_label_beats_both() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(1, 100., 100.));
    let b = graph.add_node(card(2, 500., 100.));
    let edge = graph.add_edge(Edge::between_nodes(a, b).with_label("edge"));
    let port = graph.add_port(Port::new(a, "out", PortDirection::Out));
    let mut engine = CanvasEngine::default();
    let mount = engine.begin_frame(&graph, VIEWPORT);
    let measured = MeasuredPort {
        id: port,
        rect_in_node: CanvasRect::new(CanvasPoint::new(68., 16.), CanvasSize::new(8., 8.)),
        side: HandlePosition::Right,
    };
    let mut plan = engine.finish_frame(
        &graph,
        mount,
        [NodeMeasurement::new(
            a,
            CanvasSize::new(80., 40.),
            PortMeasurement::Measured(vec![measured]),
        )],
    );
    let rect = screen_rect(160., 110., 30., 20.);
    for label in [false, true] {
        let mut hits = FrameHits::default();
        hits.push_adornment(a, 0, rect);
        if label {
            hits.push_label(edge, 0, Some(rect));
        }
        assert!(engine.publish_frame_hits(&mut plan, hits));
        let expected = if label {
            HitTarget::Edge(edge)
        } else {
            HitTarget::Port(port)
        };
        assert_eq!(
            plan.hit_plan
                .pick(engine.view(), &graph, ViewPoint::new(176., 120.)),
            expected
        );
    }
}

#[test]
fn fillets_cover_member_corners_and_close_the_path() {
    let members = [
        CanvasPoint::new(100., 100.),
        CanvasPoint::new(250., 310.),
        CanvasPoint::new(320., 150.),
    ]
    .map(|p| CanvasRect::new(p, CanvasSize::new(80., 40.)));
    for (padding, radius) in [(0., 10.), (12., 8.), (20., 20.), (12., 500.)] {
        let hull = compute_rounded_hull(&members, padding, radius).unwrap();
        let PathCommand::MoveTo(start) = hull.path()[0] else {
            panic!()
        };
        assert_eq!(hull.path().last(), Some(&PathCommand::LineTo(start)));
        for rect in members {
            for x in [rect.left(), rect.right()] {
                for y in [rect.top(), rect.bottom()] {
                    assert!(
                        hull.contains_point(CanvasPoint::new(x, y)),
                        "{padding}, {radius}, {x}, {y}"
                    );
                }
            }
        }
        if padding > 0. {
            assert!(!hull.contains_point(hull.bounds().origin));
        }
    }
    assert!(compute_rounded_hull(&[], 2., 2.).is_none());
    assert!(compute_rounded_hull(&members, -1., 2.).is_none());
    assert!(compute_rounded_hull(&members, 2., f32::INFINITY).is_none());
}

#[test]
fn hull_hit_testing_uses_live_members_but_detachment_uses_the_resting_outline() {
    let mut graph: Graph = Graph::new();
    let bounds = CanvasRect::new(CanvasPoint::new(50., 50.), CanvasSize::new(700., 500.));
    let mut lower = Node::container_frame("lower", bounds, ());
    lower.z_index = -10;
    let lower = graph.add_node(lower);
    let mut owner = Node::container_frame("owner", bounds, ());
    owner.z_index = -1;
    let owner = graph.add_node(owner);
    let a = graph.add_node(card(1, 80., 100.).with_container(owner));
    graph.add_node(card(2, 300., 300.).with_container(owner));
    let outsider = graph.add_node(card(3, 510., 120.));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::new(CanvasProfile::workflow());
    engine.sync(&store);
    assert!(engine.set_container_hull(owner, Some(HullOptions::new(40., 20.))));
    let plan = frame(&mut engine, &store, VIEWPORT);
    let outside = ViewPoint::new(360., 90.);
    assert_eq!(
        plan.hit_plan.pick(engine.view(), &store, outside),
        HitTarget::Node(lower)
    );
    assert_eq!(
        engine.view().pick_backdrop_node(&store, outside),
        Some(lower)
    );
    assert_eq!(
        plan.hit_plan
            .pick(engine.view(), &store, ViewPoint::new(45., 125.)),
        HitTarget::Node(owner)
    );
    assert!(
        !engine
            .view()
            .nodes_contained_in(&store, owner)
            .contains(&outsider)
    );
    start_drag(&mut engine, &mut store, ViewPoint::new(550., 140.));
    drag_move(&mut engine, &mut store, ViewPoint::new(610., 210.));
    assert_eq!(
        frame(&mut engine, &store, VIEWPORT).container_hull(owner),
        plan.container_hull(owner)
    );
    engine.dispatch(&mut store, CanvasInput::PointerCancel, input_context());
    start_drag(&mut engine, &mut store, ViewPoint::new(120., 120.));
    let end = ViewPoint::new(860., 410.);
    drag_move(&mut engine, &mut store, end);
    let live = frame(&mut engine, &store, VIEWPORT);
    let center = CanvasPoint::new(end.x, end.y);
    assert!(live.container_hull(owner).unwrap().contains_point(center));
    assert!(
        !engine
            .view()
            .container_hull(owner)
            .unwrap()
            .contains_point(center)
    );
    applied(
        release(&mut engine, &mut store, end)
            .last_apply_outcome()
            .cloned()
            .unwrap(),
    );
    assert_eq!(store.node(a).unwrap().container, None);
    assert_eq!(engine.view().node_rect(&store, owner), Some(bounds));
}

#[test]
fn selected_text_cursor_and_press_share_ownership_without_losing_an_active_drag() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(1, 100., 100.));
    let b = graph.add_node(card(2, 500., 100.));
    let mut store = GraphStore::new(graph);
    let mut profile = CanvasProfile::workflow();
    profile.text = TextDragPolicy::SelectWhenSelected;
    let mut engine = CanvasEngine::new(profile);
    let mut text = InputContext::default();
    text.over_selectable_text = true;
    text.has_text_selection = true;
    let body = pointer(ViewPoint::new(140., 120.));
    assert_ne!(
        engine
            .dispatch(&mut store, CanvasInput::PointerMove(body), text)
            .cursor,
        Some(CursorHint::Text)
    );
    assert!(
        engine
            .dispatch(&mut store, CanvasInput::PointerDown(body), text)
            .consumed
    );
    let moved = pointer(ViewPoint::new(210., 210.));
    let drag = engine.dispatch(&mut store, CanvasInput::PointerMove(moved), text);
    assert!(drag.consumed);
    assert_ne!(drag.cursor, Some(CursorHint::Text));
    assert!(engine.presentation(&store).dragging_nodes.contains(&a));
    engine.dispatch(&mut store, CanvasInput::PointerCancel, text);
    engine.select_node(&store, None);
    engine.dispatch(&mut store, CanvasInput::PointerDown(body), text);
    engine.dispatch(&mut store, CanvasInput::PointerUp(body), text);
    assert!(engine.view().selection().nodes.contains(&a));
    assert_eq!(
        engine
            .dispatch(&mut store, CanvasInput::PointerMove(body), text)
            .cursor,
        Some(CursorHint::Text)
    );
    let yielded = engine.dispatch(&mut store, CanvasInput::PointerDown(body), text);
    assert_eq!(yielded.focus, FocusEffect::RequestCanvas);
    assert!(!yielded.consumed && !yielded.suppress_text_selection && !yielded.clear_text_selection);
    assert!(engine.captured_button().is_none());
    let mut child = text;
    child.over_interactive_child = true;
    let effects = engine.dispatch(&mut store, CanvasInput::PointerDown(body), child);
    assert!(!effects.consumed);
    assert_ne!(effects.focus, FocusEffect::RequestCanvas);
    engine.dispatch(&mut store, CanvasInput::PointerMove(body), text);
    assert_ne!(
        engine.set_tool_mode(ToolMode::Hand).cursor,
        Some(CursorHint::Text)
    );
    assert_eq!(
        engine.set_tool_mode(ToolMode::Select).cursor,
        Some(CursorHint::Text)
    );
    let mut space = KeySample::new(LogicalKey::Space, ModifiersState::default());
    assert_ne!(
        engine
            .dispatch(&mut store, CanvasInput::Key(space), input_context())
            .cursor,
        Some(CursorHint::Text)
    );
    space.pressed = false;
    assert_eq!(
        engine
            .dispatch(&mut store, CanvasInput::Key(space), input_context())
            .cursor,
        Some(CursorHint::Text)
    );
    for toggle in [false, true] {
        select_nodes(&mut engine, &store, [a, b]);
        let mut modified = body;
        modified.modifiers.secondary = toggle;
        modified.modifiers.shift = !toggle;
        let effects = engine.dispatch(
            &mut store,
            CanvasInput::ModifiersChanged(modified.modifiers),
            text,
        );
        assert_ne!(effects.cursor, Some(CursorHint::Text));
        assert!(
            engine
                .dispatch(&mut store, CanvasInput::PointerDown(modified), text)
                .consumed
        );
        engine.dispatch(&mut store, CanvasInput::PointerUp(modified), text);
        assert_eq!(engine.view().selection().nodes.contains(&a), !toggle);
        assert!(engine.view().selection().nodes.contains(&b));
    }
    engine.select_node(&store, Some(a));
    start_drag(&mut engine, &mut store, ViewPoint::new(140., 105.));
    drag_move(&mut engine, &mut store, moved.view_pos);
    release(&mut engine, &mut store, moved.view_pos);
    assert_ne!(store.node(a).unwrap().pos, CanvasPoint::new(100., 100.));
}
