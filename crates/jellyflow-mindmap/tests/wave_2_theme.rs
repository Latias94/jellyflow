use jellyflow::*;
use jellyflow_mindmap::*;

fn topic(x: f32, y: f32) -> Node {
    Node::new("topic", CanvasPoint::new(x, y), ()).with_fixed_size(CanvasSize::new(80., 40.))
}

fn trunk_colors(
    store: &GraphStore,
    theme: &MindmapTheme,
    focus: Option<NodeId>,
) -> FxHashMap<NodeId, ThemeColor> {
    let mut profile = CanvasProfile::mindmap();
    theme.apply_to_profile(&mut profile);
    let mut engine = CanvasEngine::new(profile);
    engine.set_focus_root(store, focus);
    let mount = engine.begin_frame(store, ViewSize::new(1000., 700.));
    let frame = engine.finish_frame(store, mount, []);
    let mut cache = BranchPaletteCache::default();
    let mut ink = EdgeInkPlan::new();
    // Use a distinct fallback so a conflict cannot masquerade as a theme override.
    ink.resolve_frame_into(
        &frame,
        &EdgeInkPalette::new(theme.palette.card_surface, theme.palette.text_primary),
        Default::default(),
        |color, _| color,
        |_| true,
        |target| theme.to_edge_style_with_index(target, 2., |id| cache.index(store, id)),
    );
    frame
        .edge_plan
        .shared_trunks
        .iter()
        .enumerate()
        .map(|(i, trunk)| {
            let style = theme.to_edge_style(EdgeStyleTarget::from_trunk(trunk), 2.);
            assert_eq!(
                style.color,
                trunk.is_root_trunk().then_some(theme.palette.neutral_trunk)
            );
            (trunk.group.parent, ink.shared_trunk(i).unwrap().start_color)
        })
        .collect()
}

#[test]
fn only_document_root_forces_neutral_ink_even_after_hoisting() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(topic(10., 200.));
    let a = graph.add_node(topic(220., 40.).with_branch_parent(root, 0));
    let mut theme = MindmapTheme::organic_trunk_rainbow();
    let neutral = theme.palette.neutral_trunk;
    assert_eq!(
        trunk_colors(&GraphStore::new(graph.clone()), &theme, None)[&root],
        neutral
    );
    let b = graph.add_node(topic(220., 300.).with_branch_parent(root, 1));
    let c = graph.add_node(topic(450., 240.).with_branch_parent(b, 0));
    graph.add_node(topic(450., 360.).with_branch_parent(b, 1));
    graph.add_node(topic(670., 240.).with_branch_parent(c, 0));
    let summary =
        graph.add_node(topic(450., 130.).with_branch_summary(BranchSummary::new(root, [a, b])));
    graph.add_node(topic(670., 130.).with_branch_parent(summary, 0));
    let store = GraphStore::new(graph);
    let colors = trunk_colors(&store, &theme, None);
    let second = theme.palette.branch_colors[1];
    assert_ne!(second, neutral);
    assert_eq!(colors[&root], neutral);
    assert_eq!(colors[&b], second);
    assert_eq!(colors[&c], second);
    assert_eq!(colors[&summary], theme.palette.branch_colors[0]);
    assert_eq!(trunk_colors(&store, &theme, Some(b))[&b], second);
    theme.skeleton.branch.color_mode = BranchColorMode::ByDepth;
    let colors = trunk_colors(&store, &theme, None);
    assert_eq!(colors[&b], theme.palette.branch_colors[1]);
    assert_eq!(colors[&c], theme.palette.branch_colors[2]);
    theme.skeleton.branch.color_mode = BranchColorMode::Monochrome;
    assert_eq!(trunk_colors(&store, &theme, None)[&b], neutral);
}

#[test]
fn fallback_stroke_respects_baseline_zoom_and_structural_ownership() {
    let mut theme = MindmapTheme::organic_underline_light();
    theme.skeleton.branch.attachment =
        BranchAttachment::bottom_underline_ratio(1, 0.75).with_inset_px(3.);
    let style = theme.resolve_summary_style(1, Some(1)).node;
    let rect = ViewRect::new(ViewPoint::new(10., 20.), ViewSize::new(100., 40.));
    let stroke =
        |zoom, attachment| theme.resolve_fallback_underline(&style, false, rect, zoom, attachment);
    let line: ResolvedUnderline = stroke(4., None).unwrap();
    assert_eq!(line.start, ViewPoint::new(10., 38.));
    assert_eq!(line.end, ViewPoint::new(110., 38.));
    assert_eq!(
        line.width_px,
        style.fallback_underline_width_px(false).unwrap() * 2.
    );
    assert_eq!(line.color, style.accent);
    assert_eq!(line.cap, StrokeCap::Round);
    assert_eq!(
        stroke(1., Some(BranchAttachment::SideCenter))
            .unwrap()
            .start
            .y,
        rect.bottom()
    );
    let huge = stroke(f32::MAX, None).unwrap();
    assert_eq!(
        (huge.width_px, huge.start.y),
        (MAX_STROKE_WIDTH_PX, rect.top())
    );
    assert_eq!(stroke(0.001, None).unwrap().width_px, 1.);
    for zoom in [0., -1., f32::NAN, f32::INFINITY] {
        assert!(stroke(zoom, None).is_none());
    }
    assert!(
        theme
            .resolve_fallback_underline(&style, false, ViewRect::default(), 1., None)
            .is_none()
    );
    assert!(
        theme
            .resolve_fallback_underline(&style, true, rect, 1., None)
            .is_none()
    );
    assert!(
        theme
            .resolve_fallback_underline(&theme.resolve_node_style(0, None), false, rect, 1., None)
            .is_none()
    );
}

#[test]
fn skeleton_applies_all_profile_settings() {
    use SummaryBracketShape::*;
    let mut profile = CanvasProfile::mindmap();
    for (skeleton, shape) in [
        (MindmapSkeleton::study_cards(), SquareBracket),
        (MindmapSkeleton::org_chart(), StraightBar),
        (MindmapSkeleton::organic_underline(), CurlyBrace),
        (MindmapSkeleton::balanced_pills(), CurlyBrace),
        (MindmapSkeleton::radial_orbit(), CurlyBrace),
    ] {
        let theme = MindmapTheme::compose(skeleton, Default::default());
        theme.apply_to_profile(&mut profile);
        assert_eq!(
            profile.scene.structural_connectors,
            theme.structural_connector_mode()
        );
        assert_eq!(
            profile.drop.orientation,
            theme.layout().branch_layout_mode()
        );
        MindmapPolicy::default().sync_profile(&mut profile);
        assert_eq!(profile.scene.summary_bracket_shape, shape);
    }
}

#[test]
fn view_style_matches_document_style_and_invalidates_inherited_overrides() {
    use BranchLayoutMode::*;
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(topic(0., 100.));
    let first = graph.add_node(topic(200., 0.).with_branch_parent(root, 0));
    let branch = graph.add_node(
        topic(200., 200.)
            .with_branch_parent(root, 1)
            .with_branch_layout(TopDown),
    );
    let child = graph.add_node(
        topic(300., 300.)
            .with_branch_parent(branch, 0)
            .with_branch_layout(Radial),
    );
    let parent = graph.add_node(
        topic(400., 300.)
            .with_branch_parent(child, 0)
            .with_branch_layout(Left),
    );
    let leaf = graph.add_node(topic(500., 300.).with_branch_parent(parent, 0));
    let summary = graph
        .add_node(topic(400., 100.).with_branch_summary(BranchSummary::new(root, [first, branch])));
    graph.add_node(topic(600., 100.).with_branch_parent(summary, 0));
    let frame = graph.add_node(Node::container_frame(
        "frame",
        CanvasRect::new(CanvasPoint::new(0., 400.), CanvasSize::new(200., 150.)),
        (),
    ));
    graph.add_node(topic(20., 420.).with_container(frame));
    let mut store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    let mut fast = BranchPaletteCache::default();
    let mut reference = BranchPaletteCache::default();
    let themes = [
        MindmapTheme::organic_underline_light(),
        MindmapTheme::organic_underline_dark(),
        MindmapTheme::balanced_rainbow(),
        MindmapTheme::structured_study(),
        MindmapTheme::org_chart_clean(),
        MindmapTheme::radial_bloom_dark(),
        MindmapTheme::organic_trunk_rainbow(),
    ];
    let active_layouts = [
        None,
        Some(Right),
        Some(Left),
        Some(Bilateral),
        Some(TopDown),
        Some(BottomUp),
        Some(IndentOutline),
        Some(Radial),
    ];
    let topology = store.revisions().topology;
    for attachment in [
        BranchAttachment::SideCenter,
        BranchAttachment::bottom_underline(1),
    ] {
        store
            .set_branch_connector(
                branch,
                Some(BranchConnectorStyle::new().with_attachment(attachment)),
            )
            .unwrap();
        assert_eq!(store.revisions().topology, topology);
        view.sync_graph(&store);
        view.set_focus_root(&store, Some(branch));
        assert!(view.is_spatially_synced_with(&store));
        for theme in &themes {
            for layout in active_layouts {
                for &id in store.graph().nodes.keys() {
                    assert_eq!(
                        theme.resolve_node_style_from_view(&store, &view, &mut fast, id, layout),
                        theme.resolve_node_style_in_layout(&store, &mut reference, id, layout),
                        "{} {layout:?} {id:?}",
                        theme.skeleton.name
                    );
                }
            }
        }
        let (style, root_branch) =
            themes[3].resolve_node_style_from_view(&store, &view, &mut fast, leaf, None);
        assert_eq!(root_branch, Some(branch));
        assert_eq!(style.underlined, attachment != BranchAttachment::SideCenter);
    }
    store.set_branch_layout(parent, Some(TopDown)).unwrap();
    let expected = themes[3].resolve_node_style_in_layout(&store, &mut reference, leaf, None);
    assert!(!expected.0.underlined);
    assert!(!view.is_spatially_synced_with(&store));
    assert_eq!(
        themes[3].resolve_node_style_from_view(&store, &view, &mut fast, leaf, None),
        expected
    );
    view.sync_graph(&store);
    assert_eq!(
        themes[3].resolve_node_style_from_view(&store, &view, &mut fast, leaf, None),
        expected
    );
}
