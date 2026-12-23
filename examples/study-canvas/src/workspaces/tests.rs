use super::*;
use jellyflow_mindmap::{reveal_node_compacted_with_options, sync_fold_compaction_with_options};
pub(crate) fn assert_drag_before_return(
    store: &mut impl jellyflow::GraphCommandTarget,
    profile: CanvasProfile,
    node: NodeId,
    mut sidebar_open: bool,
) {
    use jellyflow::{
        CanvasEngine, CanvasInput, InputContext, KeySample, LogicalKey, PointerButton,
        PointerSample, RevealTarget, ViewPoint, ViewSize,
    };
    let size = ViewSize::new(540., 420.);
    let mut engine = CanvasEngine::new(profile);
    engine.sync(store);
    let before = engine.viewport();
    let revisions = store.revisions();
    let pos = store.node(node).unwrap().pos;
    let plan = engine
        .plan_reveal(
            store,
            RevealTarget::Node(node),
            size,
            RevealOptions::default(),
        )
        .unwrap();
    engine.apply_reveal(store, &plan, None);
    let mut stops = RevealReturnStack::default();
    stops.push(plan.restore, ());
    assert_ne!(engine.viewport(), before);
    let frame = engine.begin_frame(store, size);
    engine.finish_frame(store, frame, []);
    let center = engine
        .view()
        .node_rect(store, node)
        .unwrap()
        .center()
        .unwrap();
    let start = engine.viewport().screen_point_for_canvas(center).unwrap();
    let sample = |offset, time| {
        PointerSample::new(
            ViewPoint::new(start.x - offset, start.y),
            PointerButton::Left,
            Default::default(),
            size,
            time,
            1,
        )
    };
    let mut context = InputContext::default();
    context.has_keyboard_focus = true;
    engine.dispatch(store, CanvasInput::PointerDown(sample(0., 0.)), context);
    engine.dispatch(store, CanvasInput::PointerMove(sample(52., 0.1)), context);
    assert!(engine.has_active_gesture());
    assert!(engine.presentation(store).dragging_nodes.contains(&node));
    let editor_open = sidebar_open;
    let mut escape = |engine: &CanvasEngine| match escape_target(
        engine.has_active_gesture(),
        false,
        || false,
        sidebar_open,
    ) {
        EscapeTarget::Canvas => false,
        EscapeTarget::Sidebar => {
            sidebar_open = false;
            false
        }
        EscapeTarget::Workspace => true,
    };
    assert!(!escape(&engine));
    assert_eq!(stops.len(), 1);
    engine.dispatch(
        store,
        CanvasInput::Key(KeySample::new(LogicalKey::Escape, Default::default())),
        context,
    );
    assert!(!engine.has_active_gesture());
    let up = engine.dispatch(store, CanvasInput::PointerUp(sample(52., 0.2)), context);
    assert!(up.apply_outcomes.is_empty());
    assert_eq!(store.node(node).unwrap().pos, pos);
    assert_eq!(store.revisions(), revisions);
    if editor_open {
        // The drag consumed the first Escape. Only the next one closes the sidebar.
        assert!(!escape(&engine));
        assert_eq!(stops.len(), 1);
    }
    assert!(escape(&engine));
    pop_reveal_return_compacted(
        &mut stops,
        store,
        &mut engine,
        &tree::policy(),
        &mut LayoutScratch::default(),
        CompactionOptions::new(false),
        None,
    )
    .unwrap()
    .unwrap();
    assert!(stops.is_empty());
    assert_eq!(engine.viewport(), before);
}

// Deterministic metrics keep layout tests independent of the installed system font.
fn measure(s: &str) -> CanvasSize {
    CanvasSize::new(s.len() as f32 * 7.5 + 24., 26.)
}
fn overlaps(a: CanvasRect, b: CanvasRect) -> bool {
    a.left() < b.right() && a.right() > b.left() && a.top() < b.bottom() && a.bottom() > b.top()
}
#[test]
fn reference_graphs_validate_and_fit_at_full_lod() {
    for kind in WorkspaceKind::all().into_iter().skip(1) {
        assert_eq!(
            kind.profile().text,
            jellyflow::TextDragPolicy::SelectWhenSelected
        );
        let scene = kind.build(measure);
        let g = scene.graph;
        assert!(g.validate().is_ok(), "{kind:?} {:?}", g.validate());
        let mut engine = jellyflow::CanvasEngine::new(kind.profile());
        assert!(engine.fit_view(&g, jellyflow::ViewSize::new(1228., 720.), 36., None));
        assert!(
            engine.viewport().zoom > kind.profile().scene.compact_zoom.unwrap() + 0.04,
            "{kind:?}"
        );
        assert!(!engine.wake_demand().needs_tick());
        for a in g.nodes.values().filter(|n| !n.is_container) {
            for b in g.nodes.values().filter(|n| !n.is_container && n.id > a.id) {
                assert!(
                    !overlaps(bounds(a), bounds(b)),
                    "{} overlaps {}",
                    a.data.title,
                    b.data.title
                );
            }
        }
    }
}
#[test]
fn routed_labels_clear_cards_and_each_other_at_initial_fit() {
    for kind in [KnowledgeGraph, ArgumentFlow, GenealogyTimeline] {
        let scene = kind.build(measure);
        let graph = scene.graph;
        let screen = jellyflow::ViewSize::new(1480., 780.);
        let mut engine = jellyflow::CanvasEngine::new(kind.profile());
        if !scene.derived_routes.is_empty() {
            engine.set_derived_edge_routes(&graph, scene.derived_routes);
        }
        engine.fit_view(&graph, screen, 36., None);
        let mount = engine.begin_frame(&graph, screen);
        let frame = engine.finish_frame(&graph, mount, []);
        assert_eq!(frame.lod, jellyflow::NodeLod::Full);
        let mut pills = vec![];
        for item in frame.edge_labels() {
            let Some(label) = &graph.edges[&item.edge].label else {
                continue;
            };
            let s = measure(label);
            let center = item.canvas_pos;
            let pill = rect(
                center.x - s.width / 2.,
                center.y - s.height / 2.,
                s.width,
                s.height,
            );
            for card in graph.nodes.values().filter(|n| !n.is_container) {
                assert!(
                    !overlaps(bounds(card), pill),
                    "{label} {pill:?} obscures {}",
                    card.data.title
                );
            }
            for &(other, prev) in &pills {
                assert!(!overlaps(pill, prev), "{label} overlaps {other}");
            }
            pills.push((label, pill));
        }
        assert_eq!(
            pills.len(),
            graph.edges.values().filter(|e| e.label.is_some()).count()
        );
    }
}

#[test]
fn research_escape_cancels_drag_before_sidebar_and_reveal() {
    let graph = tree::build().graph;
    let leaf = graph
        .nodes
        .values()
        .find(|n| n.data.face == Face::Letters)
        .unwrap()
        .id;
    let mut store = Store::new(graph);
    assert_drag_before_return(&mut store, ExtractionTree.profile(), leaf, true);
    assert!(!store.can_undo());
}

#[test]
fn revealing_a_folded_leaf_and_returning_preserves_zoom_selection_and_history() {
    let graph = tree::build().graph;
    let leaf = graph
        .nodes
        .values()
        .find(|n| n.data.face == Face::Letters)
        .unwrap()
        .id;
    let branch = graph.nodes[&leaf].branch_parent.unwrap();
    let mut engine = jellyflow::CanvasEngine::new(ExtractionTree.profile());
    let store = Store::new(graph);
    let size = ViewSize::new(480., 400.);
    let frame = engine.begin_frame(&store, size);
    engine.finish_frame(
        &store,
        frame,
        [NodeMeasurement::new(
            leaf,
            CanvasSize::new(340., 260.),
            PortMeasurement::Unreported,
        )],
    );
    engine.set_view_collapsed(&store, branch, Some(true));
    engine.select_node(&store, Some(branch));
    let before = engine.viewport();
    let (plan, _) = reveal_node_compacted_with_options(
        &store,
        &mut engine,
        &tree::policy(),
        &mut LayoutScratch::default(),
        leaf,
        RevealOptions::default().with_restore_selection(true),
        tree::compaction(false),
        None,
    )
    .unwrap()
    .unwrap();
    let mut history = RevealReturnStack::new();
    history.push(plan.restore, Some(branch));
    let safe = engine
        .safe_viewport_rect(size)
        .to_canvas_rect(engine.viewport())
        .unwrap();
    assert!(safe.contains_rect(engine.view().node_rect(&store, leaf).unwrap()));
    assert!(!engine.view().is_collapsed(branch));
    assert_eq!(engine.viewport().zoom, before.zoom);
    assert!(engine.view().selection().nodes.contains(&branch));
    engine.select_node(&store, Some(leaf));
    assert_eq!(
        pop_reveal_return_compacted(
            &mut history,
            &store,
            &mut engine,
            &tree::policy(),
            &mut LayoutScratch::default(),
            tree::compaction(false),
            None,
        )
        .unwrap()
        .map(|(_, review)| review),
        Some(Some(branch))
    );
    assert!(engine.view().selection().nodes.contains(&branch));
    assert_eq!(engine.viewport(), before);
    assert!(engine.view().is_collapsed(branch));
    assert!(!store.can_undo());
    assert!(!engine.wake_demand().needs_tick());
}

#[test]
fn shoal_derives_solved_pill_centers_clear_of_cards_and_other_pills() {
    let scene = argument::build(measure);
    let g = scene.graph;
    let derived: std::collections::BTreeMap<_, _> = scene
        .derived_routes
        .into_iter()
        .map(|route| (route.edge, route))
        .collect();
    let mut placed = vec![];
    assert_eq!(g.nodes.values().filter(|n| n.is_container).count(), 2);
    for edge in g.edges.values() {
        let label = edge.label.as_deref().unwrap();
        assert!(matches!(edge.route, EdgeRoute::SmoothStep { .. }));
        assert_eq!(edge.label_placement, EdgeLabelPlacement::Auto);
        let s = measure(label);
        let pos = derived
            .get(&edge.id)
            .and_then(|route| route.label_center)
            .unwrap_or_else(|| panic!("missing derived label center for {label}"));
        let r = rect(
            pos.x - s.width / 2.,
            pos.y - s.height / 2.,
            s.width,
            s.height,
        );
        assert!(
            g.nodes
                .values()
                .filter(|n| !n.is_container)
                .all(|n| !overlaps(bounds(n), r)),
            "{label} intersects card"
        );
        assert!(
            placed.iter().all(|&prev| !overlaps(prev, r)),
            "{label} intersects label"
        );
        placed.push(r);
    }
    assert_eq!(placed.len(), 9);
}
#[test]
fn parallel_claims_are_distinct_bidirectional_arcs() {
    let g = graph::build().graph;
    let link = |s: &str| {
        g.edges
            .values()
            .find(|e| e.label.as_deref() == Some(s))
            .unwrap()
    };
    let (a, b) = (link("contradicts"), link("supports"));
    assert_eq!((a.source, a.target), (b.source, b.target));
    assert_ne!(a.data.color, b.data.color);
    assert!(matches!(a.route, EdgeRoute::Arc { .. }) && matches!(b.route, EdgeRoute::Arc { .. }));
    let mut engine = jellyflow::CanvasEngine::new(KnowledgeGraph.profile());
    for screen in [ViewSize::new(920., 620.), ViewSize::new(1840., 1240.)] {
        engine.fit_view(&g, screen, 24., None);
        let mount = engine.begin_frame(&g, screen);
        let frame = engine.finish_frame(&g, mount, []);
        let midpoint = |id| {
            let item = frame
                .edge_plan
                .resting_edges
                .iter()
                .find(|e| e.authored_edge() == Some(id))
                .unwrap();
            frame
                .edge_plan
                .path(item, engine.view())
                .unwrap()
                .to_owned()
                .sample(jellyflow::EdgePathAnchor::Center)
                .unwrap()
                .point
        };
        assert!((midpoint(a.id) - midpoint(b.id)).length() >= 46.);
    }
    assert_eq!(
        jellyflow::CanvasEngine::new(KnowledgeGraph.profile())
            .view()
            .parallel_edge_spacing(),
        46.
    );
    assert!(
        g.edges
            .values()
            .all(|e| e.source_marker == EdgeMarkerKind::ArrowClosed
                && e.target_marker == EdgeMarkerKind::ArrowClosed)
    );
}
#[test]
fn citation_labels_follow_cross_lane_arcs() {
    let g = timeline::build().graph;
    let mut engine = CanvasEngine::new(GenealogyTimeline.profile());
    engine.fit_view(&g, SCREEN, 24., None);
    let mount = engine.begin_frame(&g, SCREEN);
    let frame = engine.finish_frame(&g, mount, []);
    for item in &frame.edge_plan.resting_edges {
        let path = frame
            .edge_plan
            .path(item, engine.view())
            .unwrap()
            .to_owned();
        for step in 1..64 {
            let point = path
                .sample(jellyflow::EdgePathAnchor::Progress(step as f32 / 64.))
                .unwrap()
                .point;
            for card in g
                .nodes
                .values()
                .filter(|n| !n.is_container && n.id != item.source && n.id != item.target)
            {
                assert!(
                    !bounds(card).contains_point(point),
                    "{} -> {} crosses {}",
                    g.nodes[&item.source].data.title,
                    g.nodes[&item.target].data.title,
                    card.data.title
                );
            }
        }
    }
    let mut labels = 0;
    for edge in g.edges.values().filter(|e| e.label.is_some()) {
        assert_ne!(
            g.nodes[&edge.source].container,
            g.nodes[&edge.target].container
        );
        assert!(
            matches!(edge.label_placement,EdgeLabelPlacement::AlongPath{progress,normal_offset,..} if (0.1..0.9).contains(&progress)&&normal_offset!=0.)
        );
        assert!(matches!(edge.route, EdgeRoute::Arc { .. }));
        let endpoint = jellyflow::resolve_anchor_position(
            bounds(&g.nodes[&edge.target]),
            edge.target_anchor,
            bounds(&g.nodes[&edge.source]),
            None,
            jellyflow::HandlePosition::Left,
        )
        .unwrap();
        let route = frame
            .edge_plan
            .resting_edges
            .iter()
            .find(|item| item.authored_edge() == Some(edge.id))
            .unwrap();
        let path = frame
            .edge_plan
            .path(route, engine.view())
            .unwrap()
            .to_owned();
        let tangent = path.target_tangent().unwrap();
        let inward_component = match endpoint.position {
            jellyflow::HandlePosition::Left => tangent.x,
            jellyflow::HandlePosition::Right => -tangent.x,
            jellyflow::HandlePosition::Top => tangent.y,
            jellyflow::HandlePosition::Bottom => -tangent.y,
        };
        let angle = inward_component.clamp(-1.0, 1.0).acos().to_degrees();
        assert!(
            angle < 50.,
            "{} arrives at {angle:.1}°",
            edge.label.as_deref().unwrap()
        );
        labels += 1;
    }
    assert!(labels >= 4);
}

use jellyflow::{
    CanvasEngine, CanvasInput, InputContext, NodeMeasurement, PointerButton, PointerSample,
    PortMeasurement,
};
const SCREEN: ViewSize = ViewSize::new(1480., 816.);
fn pointer(at: ViewPoint, time: f64) -> PointerSample {
    PointerSample::new(at, PointerButton::Left, Default::default(), SCREEN, time, 1)
}
#[test]
fn exterior_plus_click_preserves_canonical_size_and_position() {
    let mut store = Store::new(tree::build().graph);
    let parent = store
        .graph()
        .nodes
        .values()
        .find(|n| n.data.face == Face::Topic)
        .unwrap();
    let (id, pos, size) = (parent.id, parent.pos, bounds(parent).size);
    let mut engine = CanvasEngine::new(ExtractionTree.profile());
    engine.set_view_collapsed(&store, id, Some(true));
    engine.fit_view(&store, SCREEN, 24., None);
    let mount = engine.begin_frame(&store, SCREEN);
    let mut frame = engine.finish_frame(
        &store,
        mount,
        [NodeMeasurement::new(id, size, PortMeasurement::Unreported)],
    );
    let item = frame
        .foreground_nodes
        .iter()
        .find(|item| item.id == id)
        .unwrap();
    assert!(item.collapsed);
    for lod in [jellyflow::NodeLod::Compact, jellyflow::NodeLod::Overview] {
        let mut preview = *item;
        preview.lod = lod;
        assert!(
            render_adornments(
                ExtractionTree,
                false,
                &parent.data,
                &preview,
                frame.viewport.zoom,
                None
            )
            .is_empty()
        );
    }
    let mut moving = *item;
    moving.moving = true;
    moving.animating_size = true;
    assert!(!moving.accepts_canonical_measurement());
    assert_eq!(
        render_adornments(
            ExtractionTree,
            false,
            &parent.data,
            &moving,
            frame.viewport.zoom,
            None
        )
        .len(),
        1
    );
    for kind in [
        KnowledgeGraph,
        ArgumentFlow,
        SynthesisMatrix,
        GenealogyTimeline,
    ] {
        assert!(!kind.profile().bindings.branch_shortcuts);
        assert!(
            render_adornments(kind, false, &parent.data, item, frame.viewport.zoom, None)
                .is_empty()
        );
    }
    let badges = render_adornments(
        ExtractionTree,
        true,
        &store.graph().nodes[&id].data,
        item,
        frame.viewport.zoom,
        None,
    );
    let [badge] = badges.as_slice() else {
        panic!("expected one fold control")
    };
    assert!(badge.interactive && badge.layer == NodeLayer::Foreground);
    assert_eq!(badge.placement, AdornmentPlacement::right_center());
    let badge_size = ViewSize::new(26., 26.);
    let origin = badge
        .placement
        .resolve_top_left(item.screen_rect(), badge_size);
    let at = ViewPoint::new(origin.x + 20., origin.y + 13.);
    assert!(!item.screen_rect().contains_point(at));
    let mut hits = jellyflow::FrameHits::default();
    hits.push_adornment(id, badge.slot, ViewRect::new(origin, badge_size));
    assert!(engine.publish_frame_hits(&mut frame, hits));
    let before = engine.view().measured_node_sizes();
    engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(at, 0.)),
        InputContext::default(),
    );
    assert!(engine.presentation(&store).dragging_nodes.is_empty());
    let result = engine.dispatch(
        &mut store,
        CanvasInput::PointerUp(pointer(at, 0.1)),
        InputContext::default(),
    );
    assert!(result.events.iter().any(
        |e| matches!(e,CanvasEvent::NodeAdornmentClicked{node,slot:FOLD_SLOT,..} if *node==id)
    ));
    assert_eq!(store.graph().nodes[&id].pos, pos);
    assert_eq!(engine.view().measured_node_sizes(), before);
    assert_eq!(engine.view().node_size(id), Some(size));
    assert!(!store.can_undo());
}
#[test]
fn excerpt_reflows_in_both_directions_from_resting_measurements() {
    let mut store = Store::new(tree::build().graph);
    let leaf = store
        .graph()
        .nodes
        .values()
        .find(|n| n.data.face == Face::Letters)
        .unwrap()
        .id;
    assert_eq!(
        store.graph().nodes[&leaf].sizing,
        jellyflow::NodeSizing::fixed_width(340.)
    );
    let sibling = store
        .graph()
        .nodes
        .values()
        .find(|n| n.data.title.starts_with("p. 115"))
        .unwrap()
        .id;
    let mut engine = CanvasEngine::new(ExtractionTree.profile());
    let mut gaps = vec![];
    for height in [130., 260., 130.] {
        store
            .update_node_data(leaf, |card| {
                card.body = "A takeaway. ".repeat((height / 10.) as usize)
            })
            .unwrap();
        engine.fit_view(&store, SCREEN, 24., None);
        let mount = engine.begin_frame(&store, SCREEN);
        engine.finish_frame(
            &store,
            mount,
            [NodeMeasurement::new(
                leaf,
                CanvasSize::new(340., height),
                PortMeasurement::Unreported,
            )],
        );
        assert_eq!(engine.view().node_size(leaf).unwrap().height, height);
        sync_fold_compaction_with_options(
            &store,
            &mut engine,
            &tree::policy(),
            &mut LayoutScratch::default(),
            tree::compaction(false),
        )
        .unwrap();
        let map = engine
            .view()
            .view_layout_overrides()
            .values()
            .next()
            .unwrap();
        let gap = map[&sibling].y - map[&leaf].y;
        assert!(gap >= height);
        gaps.push(gap);
    }
    assert!(gaps[1] > gaps[0]);
    assert_eq!(gaps[0], gaps[2]);
}
#[test]
fn live_cluster_chamfer_misses_and_follows_dragged_member() {
    let mut store = Store::new(graph::build().graph);
    let g = store.graph();
    let owner = graph::cluster_c(g).unwrap();
    assert_eq!(
        g.nodes
            .values()
            .filter(|n| n.is_container
                && g.nodes
                    .values()
                    .filter(|m| m.container == Some(n.id))
                    .count()
                    >= 3)
            .count(),
        4
    );
    let mut engine = CanvasEngine::new(KnowledgeGraph.profile());
    engine.sync(&store);
    engine.set_container_hull(owner, Some(jellyflow::HullOptions::new(26., 20.)));
    let mount = engine.begin_frame(&store, SCREEN);
    let frame = engine.finish_frame(&store, mount, []);
    let hull = frame.container_hull(owner).unwrap();
    let outside = CanvasPoint::new(525., 420.);
    assert!(hull.bounds().contains_point(outside) && !hull.contains_point(outside));
    let at = engine.viewport().screen_point_for_canvas(outside).unwrap();
    assert_ne!(
        frame.hit_plan.pick(engine.view(), &store, at),
        jellyflow::HitTarget::Node(owner)
    );
    let start = ViewPoint::new(100., 460.);
    engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(start, 0.)),
        InputContext::default(),
    );
    engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(pointer(ViewPoint::new(150., 365.), 0.1)),
        InputContext::default(),
    );
    let mount = engine.begin_frame(&store, SCREEN);
    let live = engine.finish_frame(&store, mount, []);
    assert_ne!(live.container_hull(owner), Some(hull));
    assert_eq!(engine.view().container_hull(owner), Some(hull));
}
#[test]
fn supporting_lane_precedes_risks_with_distinct_relation_slots() {
    let mut g = argument::build(measure).graph;
    let lane = |c| {
        bounds(
            g.nodes
                .values()
                .find(|n| n.is_container && n.data.color == c)
                .unwrap(),
        )
    };
    assert!(lane(TEAL).bottom() <= lane(ROSE).top());
    let edge = *g.edges.keys().next().unwrap();
    g.edges.get_mut(&edge).unwrap().extra_labels.push(
        jellyflow::EdgeLabel::new("source").with_placement(EdgeLabelPlacement::along_path(0.18)),
    );
    let mut engine = CanvasEngine::new(ArgumentFlow.profile());
    engine.fit_view(&g, SCREEN, 16., None);
    let mount = engine.begin_frame(&g, SCREEN);
    let frame = engine.finish_frame(&g, mount, []);
    let ids: std::collections::BTreeSet<_> = frame
        .edge_labels()
        .iter()
        .map(|item| relation_id(item.edge, item.label_index))
        .collect();
    assert_eq!(ids.len(), 10);
    assert!(ids.contains(&relation_id(edge, 0)) && ids.contains(&relation_id(edge, 1)));
    assert!(engine.viewport().zoom >= 0.80, "{:?}", engine.viewport());
}
#[test]
fn six_synthesis_cells_form_two_vertical_dot_chains() {
    let scene = matrix::build();
    let g = scene.graph;
    let matrix = scene
        .matrix
        .expect("matrix workspace must expose MatrixGeometry");
    assert_eq!(matrix.rows.len(), 3);
    assert_eq!(matrix.cols.len(), 2);
    assert_eq!(matrix.row_dividers.len(), 2);
    assert_eq!(matrix.col_dividers.len(), 1);
    assert!(matrix.cols.iter().all(|col| col.header_rect.is_some()));
    let mut sockets = Vec::new();
    for edge in g.edges.values() {
        for endpoint in [
            (edge.source, edge.source_anchor),
            (edge.target, edge.target_anchor),
        ] {
            assert!(
                !sockets.contains(&endpoint),
                "Overlapping markers at {endpoint:?}"
            );
            sockets.push(endpoint);
        }
    }
    let panel = g
        .nodes
        .values()
        .find(|n| n.is_container && n.data.color == TEAL)
        .unwrap();
    let mut cells: Vec<_> = g
        .nodes
        .values()
        .filter(|n| n.container == Some(panel.id))
        .collect();
    cells.sort_by_key(|n| (n.pos.x as i32, n.pos.y as i32));
    assert_eq!(cells.len(), 6);
    for (col_idx, column) in cells.as_chunks::<3>().0.iter().enumerate() {
        for (row_idx, cell) in column.iter().enumerate() {
            let center = bounds(cell).center().unwrap();
            assert_eq!(matrix.cell_at_point(center), Some((row_idx, col_idx)));
        }
    }
    for i in 0..3 {
        assert_eq!(cells[i].pos.y, cells[i + 3].pos.y);
        assert!(cells[i].pos.x < cells[i + 3].pos.x);
    }
    for column in cells.as_chunks::<3>().0 {
        for pair in column.windows(2) {
            assert_eq!(pair[0].pos.x, pair[1].pos.x);
            assert!(g.edges.values().any(|e| e.source == pair[0].id
                && e.target == pair[1].id
                && e.source_marker == EdgeMarkerKind::Circle
                && e.target_marker == EdgeMarkerKind::Circle));
        }
    }
}

#[test]
fn argument_stage_chevrons_register_extra_content_bounds_and_fit_cleanly() {
    let scene = argument::build(measure);
    let g = scene.graph;
    let extra = scene
        .extra_bounds
        .expect("argument workspace must provide live extra_bounds")(&g)
    .expect("argument stage chevrons must have finite bounds");
    let mut engine = CanvasEngine::new(ArgumentFlow.profile());
    engine.sync(&g);
    let plain_bounds = engine.view().content_bounds(&g, false).unwrap();
    assert!(extra.top() < plain_bounds.top());
    assert!(engine.set_extra_content_bounds(Some(extra)));
    let expanded = engine.view().content_bounds(&g, false).unwrap();
    assert!(expanded.contains_rect(extra));
    assert!(expanded.contains_rect(plain_bounds));
    assert!(engine.fit_view(&g, SCREEN, 16., None));
    let safe = engine
        .safe_viewport_rect(SCREEN)
        .to_canvas_rect(engine.viewport())
        .unwrap();
    assert!(safe.contains_rect(extra));
    assert!(engine.viewport().zoom > ArgumentFlow.profile().scene.compact_zoom.unwrap() + 0.04);
}
#[test]
fn scrubber_steps_pan_to_era_and_stop_ticking() {
    let scene = timeline::build();
    let axis = scene.timeline.unwrap();
    let store = Store::new(scene.graph);
    let profile = GenealogyTimeline.profile();
    let mut engine = CanvasEngine::new(profile);
    engine.fit_view(&store, SCREEN, 24., None);
    let mut era = None;
    for right in [true, true, true, true, false] {
        let index = timeline::next(era, right);
        era = Some(index);
        let before = engine.viewport();
        let target = axis.center(index).unwrap();
        engine.center_on_with_insets(
            SCREEN,
            target,
            before.zoom,
            profile.camera.safe_insets,
            Some(jellyflow::ViewportTransition::FAST),
        );
        assert!(engine.wake_demand().needs_tick());
        for _ in 0..24 {
            if !engine.wake_demand().needs_tick() {
                break;
            }
            engine.tick(&store, 1. / 60.);
        }
        assert!(!engine.wake_demand().needs_tick());
        assert_ne!(engine.viewport().pan, before.pan);
        assert!(
            (engine.viewport().screen_point_for_canvas(target).unwrap().x - SCREEN.width / 2.)
                .abs()
                < 0.01
        );
    }
}
