use jellyflow::*;
fn r(x: f32, y: f32, w: f32, h: f32) -> ViewRect {
    ViewRect::new(ViewPoint::new(x, y), ViewSize::new(w, h))
}
const SIZE: ViewSize = ViewSize::new(800., 600.);
fn frame(engine: &mut CanvasEngine, store: &GraphStore) -> FramePlan {
    let mount = engine.begin_frame(store, SIZE);
    engine.finish_frame(store, mount, [])
}
fn card(x: f32, y: f32) -> Node {
    Node::new("card", CanvasPoint::new(x, y), ()).with_fixed_size(CanvasSize::new(120., 60.))
}
#[test]
fn disjoint_input_bands_and_maximal_areas_are_distinct() {
    let safe = r(0., 0., 100., 100.);
    let panel = r(40., 40., 20., 20.);
    let (mut next, mut out) = (Vec::new(), Vec::new());
    subtract_disjoint_rects_into(safe, &[panel], &mut next, &mut out);
    assert_eq!(
        out.iter()
            .map(|r| r.size.width * r.size.height)
            .sum::<f32>(),
        9600.
    );
    for (i, a) in out.iter().enumerate() {
        assert!(out[..i].iter().all(|&b| !a.intersects(b)));
        assert!(a.size.width < 80.);
    }
    maximal_free_rects_into(safe, &[panel], 0., &mut next, &mut out);
    assert_eq!(out.len(), 4);
    assert!(out.contains(&r(0., 0., 100., 40.)));
    let toolbar = r(10., 10., 80., 20.);
    assert!(
        out.iter()
            .any(|&area| area.intersect(toolbar) == Some(toolbar))
    );
    maximal_free_rects_into(
        safe,
        &[panel, panel, r(0., 70., 50., 30.)],
        2.,
        &mut next,
        &mut out,
    );
    for (i, a) in out.iter().enumerate() {
        assert!(!a.intersects(r(38., 38., 24., 24.)));
        assert!(!a.intersects(r(0., 68., 52., 32.)));
        assert!(
            out.iter()
                .enumerate()
                .all(|(j, &b)| i == j || a.intersect(b) != Some(*a))
        );
    }
}
#[test]
fn engine_popovers_avoid_multiple_panels_insets_and_minimap() {
    let mut g: Graph = Graph::new();
    let id = g.add_node(card(355., 180.));
    let mut profile = CanvasProfile::default();
    profile.camera.safe_insets = ViewInsets::all(30.);
    let mut e = CanvasEngine::new(profile);
    e.sync(&g);
    let panels = [
        r(230., 30., 170., 540.),
        r(400., 100., 130., 400.),
        r(530., 200., 240., 170.),
    ];
    e.set_occluders(&panels[..2]);
    e.set_minimap_override(Some(Some(panels[2])), None);
    let size = ViewSize::new(125., 60.);
    let p = ViewPoint::new(410., 230.);
    for rect in [
        e.place_popover_for_node(&g, id, SIZE, size, PopoverPlacement::Bottom, 4., 4.)
            .unwrap(),
        e.place_popover_at_point(SIZE, p, size, PopoverPlacement::Right, 4., 4.)
            .unwrap(),
        ViewRect::new(e.clamp_overlay_pos(SIZE, p, size, 4.), size),
        ViewRect::new(e.clamp_overlay_pos(SIZE, panels[2].origin, size, 4.), size),
    ] {
        assert_eq!(rect.intersect(e.safe_viewport_rect(SIZE)), Some(rect));
        assert_eq!(rect.size, size);
        assert!(panels.iter().all(|&p| !rect.intersects(p)), "{rect:?}");
    }
}
#[test]
fn floating_flips_slides_respects_threshold_and_docks() {
    use OverlayObstacleKind::*;
    let safe = r(0., 0., 400., 300.);
    let size = ViewSize::new(100., 24.);
    let anchor = r(110., 120., 180., 54.);
    let mut q = OverlayPlacementRequest::new(r(110., 4., 180., 54.), size, safe, &[]);
    assert_eq!(
        place_overlay_avoiding_obstacles(&q).floating_rect(),
        Some(r(150., 66., 100., 24.))
    );
    q.anchor = anchor;
    let walls = [
        OverlayObstacle::new(r(0., 80., 132., 40.), Node),
        OverlayObstacle::new(r(232., 80., 168., 40.), GroupHeader),
    ];
    q.obstacles = &walls;
    assert_eq!(
        place_overlay_avoiding_obstacles(&q).rect(),
        r(132., 88., 100., 24.)
    );
    q.obstacles = &[];
    q.previous = Some(r(155., 88., 100., 24.));
    q.hysteresis_margin = 10.;
    assert_eq!(
        place_overlay_avoiding_obstacles(&q).floating_rect(),
        q.previous
    );
    q.hysteresis_margin = 9.;
    assert_eq!(
        place_overlay_avoiding_obstacles(&q).rect(),
        r(150., 88., 100., 24.)
    );
    q.hysteresis_margin = 10000.;
    let covering = r(150., 110., 100., 24.);
    q.previous = Some(covering);
    assert!(
        !place_overlay_avoiding_obstacles(&q)
            .rect()
            .intersects(anchor)
    );
    let wire = [OverlayObstacle::new(r(0., 92., 400., 8.), StructuralBranch)];
    q.obstacles = &wire;
    assert!(
        !place_overlay_avoiding_obstacles(&q)
            .rect()
            .intersects(wire[0].rect)
    );
    let full = [OverlayObstacle::new(safe, Hud)];
    q.obstacles = &full;
    let outcome = place_overlay_avoiding_obstacles(&q);
    assert!(matches!(
        outcome,
        OverlayPlacementOutcome::DockSuggested { .. }
    ));
    assert_eq!(outcome.floating_rect(), None);
    assert_eq!(outcome.rect().intersect(safe), Some(outcome.rect()));
}
#[test]
fn header_anchor_scale_labels_and_sequential_chrome() {
    let hull = compute_rounded_hull(
        &[CanvasRect::new(
            CanvasPoint::new(50., 70.),
            CanvasSize::new(100., 60.),
        )],
        10.,
        8.,
    )
    .unwrap();
    assert_eq!(hull.top_left_anchor(), CanvasPoint::new(48., 60.));
    assert_eq!(hull.top_right_anchor(), CanvasPoint::new(152., 60.));
    assert_eq!(semantic_zoom_size(12., 1.5, 10., 20.), 18.);
    assert_eq!(semantic_zoom_size(12., f32::NAN, 10., 20.), 10.);
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(60., 160.));
    let b = g.add_node(card(580., 160.));
    g.add_edge(Edge::between_nodes(a, b).with_label("label"));
    g.add_node(Node::container_frame(
        "group",
        CanvasRect::new(CanvasPoint::new(100., 300.), CanvasSize::new(250., 120.)),
        (),
    ));
    let s = GraphStore::new(g);
    let mut profile = CanvasProfile::default();
    profile.gestures.container_drag_header_height = Some(20.);
    profile.camera.safe_insets = ViewInsets::all(40.);
    let mut e = CanvasEngine::new(profile);
    e.set_viewport(ViewportTransform::new(CanvasPoint::default(), 1.25).unwrap());
    let mut f = frame(&mut e, &s);
    assert!(f.label_obstacles().any(|v| v == r(125., 375., 312.5, 25.)));
    let safe = f.effective_safe_view_rect().unwrap();
    let mut hits = FrameHits::default();
    let header = r(340., 160., 200., 32.);
    hits.push_adornment_with_role(a, 1, header, AdornmentRole::GroupHeader);
    let mut pass = paint::EdgeLabelPass::default();
    let mut scratch = paint::EdgeLabelPassScratch::default();
    for (p, pinned) in [
        (header.center().unwrap(), false),
        (header.center().unwrap(), true),
        (ViewPoint::new(20., 20.), false),
    ] {
        let candidates =
            pass.prepare_candidates(&f, &s, &CanvasChromeStyle::default(), &mut scratch);
        candidates[0] = EdgeLabelCandidate::new(p, ViewSize::new(80., 18.)).with_pinned(pinned);
        let label = pass.resolve_layout_with_hits(&f, &hits, &mut scratch)[0].unwrap();
        assert_eq!(label.intersects(header), pinned);
        assert_eq!(label.intersect(safe), Some(label));
    }
    let anchor = r(380., 195., 120., 60.);
    f.selection_screen_bounds = Some(anchor);
    f.hovered_node_rect = Some((a, anchor));
    let mut scratch = PlacementScratch::default();
    let size = ViewSize::new(120., 24.);
    let bar = f
        .place_selection_overlay_avoiding(safe, size, 4., None, &hits, &[], &mut scratch)
        .unwrap()
        .floating_rect()
        .unwrap();
    assert!(!bar.intersects(header) && !bar.intersects(anchor));
    let hover = f
        .place_node_hover_chrome_avoiding(safe, size, 4., None, &hits, &[bar], &mut scratch)
        .unwrap()
        .2
        .floating_rect()
        .unwrap();
    assert!(!hover.intersects(bar) && !hover.intersects(header) && !hover.intersects(anchor));
    assert!(
        f.place_selection_overlay_avoiding(safe, size, 4., Some(bar), &hits, &[safe], &mut scratch)
            .unwrap()
            .floating_rect()
            .is_none()
    );
}
#[test]
fn indicator_suppression_is_slot_local_and_removes_canonical_hit() {
    let mut g: Graph = Graph::new();
    g.add_node(card(1500., 200.));
    g.add_node(card(-1000., 200.));
    let s = GraphStore::new(g);
    let mut profile = CanvasProfile::default();
    profile.scene.offscreen_indicators = OffscreenIndicatorPolicy::standard();
    let mut e = CanvasEngine::new(profile);
    let mut f = frame(&mut e, &s);
    assert_eq!(f.offscreen_indicators().len(), 2);
    let first = f.offscreen_indicators()[0];
    let second = f.offscreen_indicators()[1];
    let mut hits = FrameHits::default();
    assert_eq!(hits.indicator_override(first.representative), None);
    let visible = r(200., 200., 80., 30.);
    hits.push_offscreen_indicator(second.representative, visible);
    assert!(!f.publish_indicator_bounds(&mut hits, &first, &[first.screen_rect]));
    assert_eq!(
        hits.indicator_override(first.representative),
        Some(IndicatorOverride::Suppressed)
    );
    assert_eq!(
        hits.indicator_override(second.representative),
        Some(IndicatorOverride::Visible(visible))
    );
    assert!(e.publish_frame_hits(&mut f, hits));
    let pick = |r: ViewRect| f.hit_plan.pick(e.view(), &s, r.center().unwrap());
    assert_eq!(pick(first.screen_rect), HitTarget::Background);
    assert_eq!(pick(second.screen_rect), HitTarget::Background);
    assert_eq!(
        pick(visible),
        HitTarget::OffscreenIndicator(second.representative)
    );
}

#[test]
fn edge_action_clears_bend_label_and_preserves_hover_through_unclickable_gap() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(60., 200.));
    let b = g.add_node(card(620., 390.));
    let edge = g.add_edge(
        Edge::between_nodes(a, b)
            .with_route(EdgeRoute::workflow_bezier())
            .with_label("wire")
            .with_label_placement(EdgeLabelPlacement::along_path(0.25)),
    );
    let mut s = GraphStore::new(g);
    let mut e = CanvasEngine::new(CanvasProfile::workflow());
    let mut sel = Selection::default();
    sel.edges.insert(edge);
    e.set_selection(&s, sel);
    let p = frame(&mut e, &s).bend_handles()[0].screen_pos;
    let hover = |e: &mut CanvasEngine, s: &mut GraphStore, pos| {
        let sample = PointerSample::new(pos, PointerButton::Left, Default::default(), SIZE, 1., 1);
        e.dispatch(s, CanvasInput::PointerMove(sample), Default::default());
    };
    hover(&mut e, &mut s, p);
    let mut f = frame(&mut e, &s);
    assert_eq!(f.hovered_edge_midpoint, Some((edge, p)));
    let tangent = f.hovered_edge_tangent.unwrap();
    let geometry = e.view().edge_route(edge).unwrap().geometry_tangent;
    assert_eq!(tangent, ViewPoint::new(geometry.x, geometry.y));
    let label_tangent = f.edge_labels()[0].tangent;
    assert!(
        (tangent.y - label_tangent.y).abs() > 0.05,
        "{tangent:?} vs {label_tangent:?}"
    );
    let label = r(p.x - 60., p.y - 39., 120., 63.);
    let mut hits = FrameHits::default();
    hits.push_label(edge, 0, Some(label));
    let safe = e.safe_viewport_rect(SIZE);
    let button = f
        .place_edge_hover_action_avoiding(
            safe,
            ViewSize::new(28., 28.),
            None,
            &hits,
            &[],
            &mut PlacementScratch::default(),
        )
        .unwrap()
        .2
        .floating_rect()
        .unwrap();
    assert!(!button.intersects(label));
    assert!(!button.intersects(r(p.x - 9., p.y - 9., 18., 18.)));
    assert!(button.top() > p.y);
    hits.push_edge_overlay(OverlayId::new(17), button, edge);
    assert!(e.publish_frame_hits(&mut f, hits));
    let center = button.center().unwrap();
    let gap_y = button.top() - 1.;
    let gap = ViewPoint::new(
        p.x + (center.x - p.x) * (gap_y - p.y) / (center.y - p.y),
        gap_y,
    );
    assert_eq!(f.hit_plan.pick(e.view(), &s, gap), HitTarget::Background);
    assert_eq!(
        f.hit_plan.hover_edge_owner(
            e.view(),
            &s,
            ViewPoint::new(gap.x + 10., gap.y),
            HitTarget::Background
        ),
        None
    );
    let other = EdgeId::from_u64(456);
    assert_eq!(
        f.hit_plan
            .hover_edge_owner(e.view(), &s, gap, HitTarget::Edge(other)),
        None
    );
    assert_eq!(
        f.hit_plan
            .hover_edge_owner(e.view(), &s, gap, HitTarget::EdgeLabel(other, 0)),
        None
    );
    e.set_occluders(&[r(5., 5., 20., 20.)]);
    hover(&mut e, &mut s, gap);
    assert_eq!(e.presentation(&s).hovered_edge, Some(edge));
    hover(&mut e, &mut s, button.center().unwrap());
    assert_eq!(e.presentation(&s).hovered_edge, Some(edge));
    e.set_occluders(&[r(p.x - 1., p.y - 1., 2., 2.)]);
    let clipped = frame(&mut e, &s);
    assert_eq!(clipped.hovered_edge_midpoint, None);
    assert_eq!(clipped.hovered_edge_tangent, None);
}

#[test]
fn wires_push_the_selection_bar_away_from_a_sibling_gap() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(30., 146.));
    let b = g.add_node(card(630., 146.));
    g.add_edge(Edge::between_nodes(a, b).with_route(EdgeRoute::Straight));
    g.add_node(card(200., 150.).with_z_index(-1));
    let s = GraphStore::new(g);
    let mut e = CanvasEngine::default();
    let mut f = frame(&mut e, &s);
    let anchor = r(320., 200., 160., 60.);
    f.selection_screen_bounds = Some(anchor);
    let mut scratch = PlacementScratch::default();
    let rect = f
        .place_selection_overlay_avoiding(
            e.safe_viewport_rect(SIZE),
            ViewSize::new(140., 32.),
            4.,
            None,
            &FrameHits::default(),
            &[],
            &mut scratch,
        )
        .unwrap()
        .floating_rect()
        .unwrap();
    assert!(!rect.intersects(r(150., 170., 480., 12.)));
    assert!(!rect.intersects(r(200., 150., 120., 60.)));
    assert!(scratch.edge_corridors().segments_scanned() > 0);
    let scans = scratch.edge_corridors().chunks_scanned();
    scratch.set_clearances(0., 0.);
    let unweighted = f
        .place_selection_overlay_avoiding(
            e.safe_viewport_rect(SIZE),
            ViewSize::new(140., 32.),
            4.,
            None,
            &FrameHits::default(),
            &[],
            &mut scratch,
        )
        .unwrap()
        .floating_rect()
        .unwrap();
    assert!(unweighted.intersects(r(150., 170., 480., 12.)));
    assert!(scratch.edge_corridors().chunks_scanned() > scans);
}

#[test]
fn memory_is_document_and_owner_scoped_and_discards_invalidated_hover() {
    let one = DocumentKey::new(GraphId::from_u64(1), Some(1));
    let two = DocumentKey::new(GraphId::from_u64(1), Some(2));
    let a = NodeId::from_u64(1);
    let b = NodeId::from_u64(2);
    let hover = OverlayKind::NodeHover(a);
    let selection = OverlayKind::selection(&[a]);
    let anchor = r(180., 6., 160., 90.);
    let safe = r(0., 0., 500., 300.);
    let mut frame = FramePlan::default();
    frame.selection_screen_bounds = Some(anchor);
    frame.hovered_node_rect = Some((a, anchor));
    let mut scratch = PlacementScratch::default();
    let hits = FrameHits::default();
    let size = ViewSize::new(110., 28.);
    let outcome = frame
        .place_selection_overlay_avoiding(safe, size, 4., None, &hits, &[], &mut scratch)
        .unwrap();
    let mut pending = OverlayPlacementMemory::new(one);
    let bar = pending.record(selection, outcome).unwrap();
    assert!(bar.top() > anchor.bottom());
    let node = frame
        .place_node_hover_chrome_avoiding(
            safe,
            size,
            4.,
            None,
            &hits,
            pending.placed(),
            &mut scratch,
        )
        .unwrap()
        .2;
    let rect = pending.record(hover, node).unwrap();
    assert!(!bar.intersects(rect));
    assert_eq!(pending.previous(one, hover), Some(rect));
    assert_eq!(pending.previous(two, hover), None);
    assert_eq!(pending.for_focus(Some(a)).previous(one, hover), None);
    assert_eq!(pending.previous(one, OverlayKind::NodeHover(b)), None);
    frame.hovered_node_rect = None;
    let published = pending.published(&frame);
    assert_eq!(published.placed(), &[bar]);
    assert_eq!(published.outcome(one, hover), None);
    let mut moved = anchor;
    moved.origin.x += 2.;
    frame.selection_screen_bounds = Some(moved);
    let placed = |blocked: &[ViewRect], scratch: &mut PlacementScratch| {
        frame
            .place_selection_overlay_avoiding(
                safe,
                size,
                4.,
                published.previous(one, selection),
                &hits,
                blocked,
                scratch,
            )
            .unwrap()
    };
    assert_eq!(placed(&[], &mut scratch).floating_rect(), Some(bar));
    assert!(!placed(&[bar], &mut scratch).rect().intersects(bar));
    let mut next = OverlayPlacementMemory::new(one);
    assert_eq!(next.record(selection, placed(&[safe], &mut scratch)), None);
    assert!(next.placed().is_empty());
    assert!(matches!(
        next.outcome(one, selection),
        Some(OverlayPlacementOutcome::DockSuggested { .. })
    ));
}

#[test]
fn derived_mindmap_reuses_one_trunk_across_layers_and_many_slide_candidates() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(card(20., 240.));
    let mut selection = Selection::default();
    for i in 0..7 {
        let child = graph.add_node(
            card(630., 30. + 80. * i as f32)
                .with_branch_parent(root, i)
                .with_branch_side(BranchSide::Right),
        );
        if i == 3 {
            selection.structural_branches.insert(child);
        }
    }
    let s = GraphStore::new(graph);
    let mut e = CanvasEngine::new(
        CanvasProfile::mindmap_derived()
            .with_derived_structural_connectors(EdgeRoute::organic_trunk()),
    );
    e.set_selection(&s, selection);
    let mut f = frame(&mut e, &s);
    let plan = &f.edge_plan;
    assert_eq!(plan.resting_edges.len(), 6);
    assert_eq!(plan.elevated_edges.len(), 1);
    assert_eq!(plan.shared_trunks.len(), 1);
    let trunk = &plan.shared_trunks[0];
    assert_eq!(trunk.member_count, 7);
    assert_eq!(plan.trunk_commands(trunk).unwrap().len(), 2);
    let branches = plan
        .resting_edges
        .iter()
        .chain(&plan.elevated_edges)
        .map(|item| plan.paint_segments(item, e.view()).unwrap().len())
        .sum::<usize>();
    let body = r(150., 292., 460., 60.);
    f.selection_screen_bounds = Some(body);
    let mut hits = FrameHits::default();
    for i in 0..12 {
        hits.push_passive_adornment(
            r(170. + i as f32 * 36., 260., 4., 24.),
            AdornmentRole::GroupHeader,
        );
    }
    let mut scratch = PlacementScratch::default();
    let place = |scratch: &mut PlacementScratch| {
        f.place_selection_overlay_avoiding(
            e.safe_viewport_rect(SIZE),
            ViewSize::new(26., 24.),
            0.,
            None,
            &hits,
            &[],
            scratch,
        )
        .unwrap()
        .floating_rect()
        .unwrap()
    };
    let rect = place(&mut scratch);
    assert!(!rect.intersects(body));
    assert!(
        f.label_obstacles_with_hits(&hits)
            .all(|r| !rect.intersects(r))
    );
    assert_eq!(scratch.edge_corridors().segment_count(), branches + 1);
    let chunks = scratch.edge_corridors().chunks_scanned();
    assert!(chunks > 21);
    assert!(scratch.edge_corridors().segments_scanned() > 0);
    assert_eq!(place(&mut scratch), rect);
    assert_eq!(scratch.edge_corridors().chunks_scanned(), 2 * chunks);
    assert_eq!(scratch.edge_corridors().segment_count(), branches + 1);
}

#[test]
fn inward_rounding_extreme_margins_and_fragmentation() {
    let safe = r(0., 0., 100., 100.);
    let panel = r(40.7, 0., 59.3, 100.);
    let mut e = CanvasEngine::default();
    e.set_occluders(&[panel]);
    let size = ViewSize::new(8.4, 20.);
    let pos = e.clamp_overlay_pos(safe.size, ViewPoint::new(60., 30.), size, 0.);
    assert!((32.29..32.31).contains(&pos.x) && pos.x + size.width <= panel.left());
    let near = e.clamp_overlay_pos(safe.size, ViewPoint::new(31., 30.), size, 3.);
    assert!(near.x + size.width <= panel.left() - 3.);
    let (mut next, mut out) = (vec![], vec![]);
    let area = r(8.4, 8.4, 90., 90.);
    for disjoint in [true, false] {
        if disjoint {
            subtract_disjoint_rects_into(area, &[panel], &mut next, &mut out);
        } else {
            maximal_free_rects_into(area, &[panel], 0., &mut next, &mut out);
        }
        assert_eq!(out.len(), 1);
        assert!(out[0].right() <= panel.left());
    }
    maximal_free_rects_into(safe, &[panel], f32::MAX, &mut next, &mut out);
    assert!(out.is_empty());
    let panels: Vec<_> = (0..300)
        .map(|i| r(i as f32 * 3. + 1., 0., 1., 100.))
        .collect();
    maximal_free_rects_into(r(0., 0., 900., 100.), &panels, 0., &mut next, &mut out);
    assert!((1..=128).contains(&out.len()));
    assert!(out.iter().all(|v| panels.iter().all(|p| !p.intersects(*v))));
}
#[test]
fn constrained_fit_prefers_full_left_region_to_central_slit() {
    let size = ViewSize::new(100., 100.);
    let bounds = CanvasRect::new(CanvasPoint::new(20., 20.), CanvasSize::new(40., 40.));
    let mut graph: Graph = Graph::new();
    graph.add_node(card(20., 20.).with_fixed_size(bounds.size));
    let mut e = CanvasEngine::default();
    e.sync(&graph);
    e.set_zoom_range(ZoomRange::new(1., 4.));
    e.set_occluders(&[r(40., 0., 5., 100.)]);
    let panel = Some(r(55., 0., 45., 100.));
    for content in [false, true] {
        e.set_viewport(ViewportTransform::default());
        if content {
            e.fit_content_avoiding_panel(&graph, size, panel, 0., None);
        } else {
            e.fit_bounds_avoiding_panel(bounds, size, panel, 0., None);
        }
        assert_eq!(
            bounds.to_view_rect(e.viewport()),
            Some(r(0., 30., 40., 40.))
        );
    }
}
#[test]
fn detached_prior_cannot_escape_docking_or_exchange_sides() {
    let safe = r(0., 0., 600., 500.);
    let size = ViewSize::new(100., 24.);
    let mut req = OverlayPlacementRequest::new(r(220., 190., 120., 80.), size, safe, &[]);
    req.hysteresis_margin = 10000.;
    for (x, side) in [(112., HandlePosition::Left), (348., HandlePosition::Right)] {
        req.previous = Some(r(x, 220., 100., 24.));
        let OverlayPlacementOutcome::Floating(p) = place_overlay_avoiding_obstacles(&req) else {
            panic!()
        };
        assert_eq!(p.side, side);
        assert_eq!(Some(p.rect), req.previous);
    }
    for rect in [r(10., 158., 100., 24.), r(230., 10., 100., 24.)] {
        req.previous = Some(rect);
        assert_ne!(place_overlay_avoiding_obstacles(&req).rect(), rect);
    }
    let walls = [
        r(0., 158., 600., 24.),
        r(0., 278., 600., 24.),
        r(112., 190., 100., 80.),
        r(348., 190., 100., 80.),
    ]
    .map(|rect| OverlayObstacle::new(rect, OverlayObstacleKind::Hud));
    req.obstacles = &walls;
    req.previous = Some(r(230., 130., 100., 24.));
    assert!(
        place_overlay_avoiding_obstacles(&req)
            .floating_rect()
            .is_none()
    );
    let mut f = FramePlan::default();
    f.viewport_size = safe.size;
    f.hovered_edge_midpoint = Some((EdgeId::from_u64(1), ViewPoint::new(10., 10.)));
    let (_, _, outcome) = f
        .place_edge_hover_action_avoiding(
            r(400., 320., 180., 110.),
            size,
            Some(r(410., 330., 100., 24.)),
            &FrameHits::default(),
            &[],
            &mut PlacementScratch::default(),
        )
        .unwrap();
    assert_eq!(outcome.floating_rect(), None);
}
fn sample(pos: ViewPoint) -> PointerSample {
    PointerSample::new(pos, PointerButton::Left, Default::default(), SIZE, 1., 1)
}
#[test]
fn native_indicator_suppression_survives_sync_until_republication() {
    for native in [false, true] {
        let mut g: Graph = Graph::new();
        let far = g.add_node(card(1500., 240.));
        let mut s = GraphStore::new(g);
        let mut profile = CanvasProfile::default();
        profile.scene.offscreen_indicators = OffscreenIndicatorPolicy::standard();
        let mut e = CanvasEngine::new(profile);
        let mut f = frame(&mut e, &s);
        let pos = f.offscreen_indicators()[0].screen_rect.center().unwrap();
        if native {
            let mut h = FrameHits::default();
            h.suppress_offscreen_indicator(far);
            assert!(e.publish_frame_hits(&mut f, h));
        }
        s.transaction(|tx| tx.move_nodes([(far, CanvasPoint::new(1510., 240.))]))
            .unwrap();
        e.sync(&s);
        let before = e.viewport();
        let mut fx = e.dispatch(
            &mut s,
            CanvasInput::PointerDown(sample(pos)),
            Default::default(),
        );
        fx.merge(e.dispatch(
            &mut s,
            CanvasInput::PointerUp(sample(pos)),
            Default::default(),
        ));
        assert_eq!(
            fx.events
                .iter()
                .any(|ev| matches!(ev, CanvasEvent::OffscreenIndicatorClicked { .. })),
            !native
        );
        if native {
            assert_eq!(before, e.viewport());
            assert!(!e.is_camera_active());
        }
    }
}

#[test]
fn retreat_finds_gap_at_handle_layer_and_reserves_visual_radius() {
    let mut g: Graph = Graph::new();
    let node = g.add_node(
        card(50., 100.)
            .with_fixed_size(CanvasSize::new(200., 80.))
            .with_resizable(true),
    );
    let s = GraphStore::new(g);
    let mut profile = CanvasProfile::workflow();
    profile.scene.resize_handle_style = ResizeHandleStyle::EightHandles;
    profile.scene.handle_hit_radius_px = 10.;
    profile.connection.show_node_connect_handles = false;
    let mut e = CanvasEngine::new(profile);
    e.select_node(&s, Some(node));
    e.set_occluders(&[r(0., 62., 90., 8.), r(190., 62., 110., 8.)]);
    let safe = r(0., 0., 300., 180.);
    let mount = e.begin_frame(&s, safe.size);
    let f = e.finish_frame(&s, mount, []);
    assert_eq!(f.resize_handles().len(), 8);
    let mut scratch = PlacementScratch::default();
    let place = |scratch: &mut PlacementScratch| {
        f.place_selection_overlay_avoiding(
            safe,
            ViewSize::new(100., 20.),
            0.,
            None,
            &FrameHits::default(),
            &[],
            scratch,
        )
        .unwrap()
        .floating_rect()
    };
    assert_eq!(place(&mut scratch), Some(r(90., 62., 100., 20.)));
    scratch.set_clearances(6., 14.);
    assert_eq!(place(&mut scratch), Some(r(90., 58., 100., 20.)));
}
#[test]
fn active_expanded_editor_and_minimum_label_hit_are_hard_obstacles() {
    let mut g: Graph = Graph::new();
    let rect = r(150., 120., 400., 260.);
    let group = g.add_node(Node::container_frame(
        "group",
        rect.to_canvas_rect(Default::default()).unwrap(),
        (),
    ));
    let child = g.add_node(card(260., 240.).with_container(group));
    let s = GraphStore::new(g);
    let mut e = CanvasEngine::default();
    e.select_node(&s, Some(child));
    let safe = e.safe_viewport_rect(SIZE);
    let size = ViewSize::new(90., 24.);
    let f = frame(&mut e, &s);
    let bar = f.place_selection_overlay(safe, size, 0.).unwrap();
    assert!(bar.intersects(rect));
    let mut hits = FrameHits::default();
    let mut scratch = PlacementScratch::default();
    let place = |frame: &FramePlan, h: &FrameHits, scratch: &mut PlacementScratch| {
        frame
            .place_selection_overlay_avoiding(safe, size, 0., None, h, &[], scratch)
            .unwrap()
            .floating_rect()
    };
    let little = r(bar.left() + 38., bar.top() - 10., 10., 8.);
    let min = ViewSize::new(160., 52.);
    hits.push_label_with_min_hit(EdgeId::from_u64(98), 0, Some(little), min);
    assert!(!little.intersects(bar));
    assert!(
        !place(&f, &hits, &mut scratch)
            .unwrap()
            .intersects(little.expand_to_min_size(min))
    );
    hits.clear();
    hits.push_editor_rect(bar);
    assert!(!place(&f, &hits, &mut scratch).unwrap().intersects(bar));
    e.set_editing_node(Some(group));
    let f = frame(&mut e, &s);
    assert_eq!(f.editing_node, Some(group));
    let overlay = place(&f, &FrameHits::default(), &mut scratch);
    assert!(overlay.is_none_or(|v| !v.intersects(rect)));
}
#[test]
fn wide_adjacent_bridge_and_compact_hover_share_eligibility() {
    let mut graph: Graph = Graph::new();
    let id = graph.add_node(card(100., 200.).with_fixed_size(CanvasSize::new(200., 70.)));
    let mut s = GraphStore::new(graph);
    let mut e = CanvasEngine::default();
    let hover = |e: &mut CanvasEngine, s: &mut GraphStore, y| {
        e.dispatch(
            s,
            CanvasInput::PointerMove(sample(ViewPoint::new(290., y))),
            Default::default(),
        );
    };
    hover(&mut e, &mut s, 210.);
    let mut f = frame(&mut e, &s);
    let (_, body) = f.hovered_node_rect.unwrap();
    let mut hits = FrameHits::default();
    hits.push_overlay(
        OverlayId::new(42),
        r(160., 160., 140., 24.),
        Some((id, body)),
    );
    assert!(e.publish_frame_hits(&mut f, hits));
    for y in [199., 192., 185.] {
        hover(&mut e, &mut s, y);
        assert_eq!(e.presentation(&s).hovered_node, Some(id));
    }
    e.set_node_lod_override(id, Some(NodeLod::Compact));
    hover(&mut e, &mut s, 210.);
    let mut f = frame(&mut e, &s);
    assert_eq!(f.foreground_nodes[0].lod, NodeLod::Compact);
    assert!(f.hovered_node_rect.is_none());
    f.hovered_node_rect = Some((id, body));
    assert!(
        f.place_node_hover_chrome(e.safe_viewport_rect(SIZE), ViewSize::new(90., 24.), 0.)
            .is_none()
    );
}
