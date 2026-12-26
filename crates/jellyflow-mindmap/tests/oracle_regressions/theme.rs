use super::*;
use jellyflow_layout::{
    LayoutAlgorithm, LayoutBudget, LayoutDirection, LayoutRequest, LayoutScope, RadialOptions,
    layout,
};

#[test]
fn radial_edit_and_fold_match_the_requested_solver() {
    let before = graph([
        card(1, 0, Auto),
        card(2, 1, Auto),
        card(3, 1, Auto),
        card(4, 1, Auto),
        card(5, 2, Auto),
    ]);
    let mut store = GraphStore::new(before.clone());
    let mut policy = MindmapPolicy::default().with_layout(MindmapLayout::Radial(
        MindmapRadialOptions::default().with_direction(LayoutDirection::TopToBottom),
    ));
    policy.spacing.nodesep = 67.;
    policy.spacing.ranksep = 146.;
    policy.spacing.edgesep = 51.;
    let mut options = RadialOptions::default().with_direction(LayoutDirection::TopToBottom);
    options.node_gap = 67.;
    options.rank_gap = 146.;
    options.component_gap = 51.;
    assert_eq!(policy.layout.branch_layout_mode(), Mode::Radial);
    let mut scratch = LayoutScratch::default();
    let geometry = LayoutGeometry::default();
    let mut new_node = spec(6);
    new_node.sizing = NodeSizing::fixed(new_node.size_hint.width, new_node.size_hint.height);
    let command = Cmd::InsertChild {
        parent: id(1),
        new_node,
        side: None,
    };
    let plan = plan_mindmap_command(&store, &policy, &geometry, &mut scratch, &command).unwrap();
    let result = apply_mindmap_command(
        &mut store,
        &policy,
        &geometry,
        &mut scratch,
        &command,
        |_| card(6, 0, Auto),
    )
    .unwrap();
    assert!(matches!(result, ApplyOutcome::Applied(_)));
    let request = LayoutRequest::new(LayoutAlgorithm::Radial(options))
        .with_scope(LayoutScope::Branches(vec![id(1)]))
        .with_edge_routes(false);
    let radial = layout(&store, &request).unwrap();
    assert_eq!(plan.preview_positions.len(), 6);
    for node in radial.nodes {
        assert_eq!(plan.preview_positions[&node.node], node.pos);
        assert_eq!(store.node(node.node).unwrap().pos, node.pos);
    }
    let mut view = CanvasView::default();
    view.sync_graph(&store);
    view.set_view_collapsed(&store, id(2), Some(true));
    let compact = compact_view_for_fold(&store, &view, &policy, id(1), &mut scratch).unwrap();
    let visible = LayoutGeometry::default().with_visible_nodes([1, 2, 3, 4, 6].map(id));
    let folded = layout(&store, &request.with_geometry(visible)).unwrap();
    assert_eq!(compact.len(), 5);
    for node in folded.nodes {
        assert_eq!(compact[&node.node], node.pos);
    }
    undo(&mut store, &before);
}

#[test]
fn presets_round_trip_and_resolve_hierarchical_styles() {
    for theme in [
        MindmapTheme::organic_underline_light(),
        MindmapTheme::organic_underline_dark(),
        MindmapTheme::balanced_rainbow(),
        MindmapTheme::structured_study(),
        MindmapTheme::org_chart_clean(),
        MindmapTheme::radial_bloom_dark(),
    ] {
        let encoded = serde_json::to_vec(&theme).unwrap();
        assert_eq!(
            serde_json::from_slice::<MindmapTheme>(&encoded).unwrap(),
            theme
        );
        let stroke = theme.skeleton.branch;
        assert_eq!(
            theme.structural_connector_mode(),
            StructuralConnectorMode::derived_with_attachment(stroke.route, stroke.attachment)
        );
        assert_eq!(
            theme.resolve_node_style(0, None).fill,
            theme.palette.root_fill
        );
        let edge = theme.resolve_edge_style(1, 1);
        let node = theme.resolve_node_style(1, Some(1));
        let summary = theme.resolve_summary_style(1, Some(1));
        assert_eq!(edge.start_width_px, stroke.root_width_px);
        assert_eq!(edge.target_color.unwrap_or(edge.start_color), node.accent);
        assert_eq!(summary.stroke_color, node.accent);
        assert_eq!(summary.node, node);
        assert_eq!(
            theme.resolve_edge_style(u16::MAX, 1).start_width_px,
            stroke.min_width_px
        );
    }
    let organic = MindmapTheme::organic_underline_light();
    let node = organic.resolve_node_style(1, Some(0));
    assert!(node.underlined);
    assert_eq!((node.fill.a, node.border_width_px), (0, 0.));
    assert_eq!(organic.layout(), MindmapLayout::Bilateral);
    assert_eq!(
        organic.skeleton.branch.attachment,
        BranchAttachment::bottom_underline(1)
    );
    assert_eq!(organic.resolve_edge_style(1, 0).end_width_px, 5.5 * 0.68);
    let balanced = MindmapTheme::balanced_rainbow();
    assert!(!balanced.resolve_node_style(1, Some(0)).underlined);
    assert!(balanced.resolve_node_style(2, Some(0)).underlined);
    let bloom = MindmapTheme::radial_bloom_dark();
    assert_eq!(bloom.skeleton.layout.branch_layout_mode(), Mode::Radial);
    assert!(matches!(bloom.layout(), MindmapLayout::Radial(_)));
    assert_eq!(
        bloom.skeleton.branch.attachment,
        BranchAttachment::Floating(FloatingStrategy::RectIntersection)
    );
    assert_eq!(
        bloom.resolve_node_style(2, Some(1)).shape,
        NodeShape::Borderless
    );
}

#[test]
fn colors_and_custom_sizes_have_safe_fallbacks() {
    let color = ThemeColor::from_hex(0x123456);
    assert_eq!(color, ThemeColor::rgb(0x12, 0x34, 0x56));
    assert_eq!(color.to_hex(), 0x123456);
    assert_eq!(
        color.with_alpha(42).lighten(1.),
        ThemeColor::rgba(255, 255, 255, 42)
    );
    assert_eq!(color.darken(2.).to_f32_rgba(), [0., 0., 0., 1.]);
    assert_eq!(color.mix(color.with_alpha(0), 0.5).a, 128);
    let mut theme = MindmapTheme::balanced_rainbow();
    theme.palette.branch_colors.clear();
    theme.skeleton.levels.clear();
    let fallback = theme.palette.neutral_trunk;
    assert_eq!(theme.resolve_branch_color(usize::MAX), fallback);
    assert_eq!(
        theme.resolve_node_style(u16::MAX, Some(usize::MAX)).accent,
        fallback
    );
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1., f32::MAX] {
        theme.skeleton.branch = theme.skeleton.branch.with_widths(bad, bad, bad, bad);
        theme.skeleton.levels = vec![
            LevelNodeStyle::new(NodeShape::RoundedRect { radius_px: bad }, bad, 0)
                .with_padding(bad, bad),
        ];
        let edge = theme.resolve_edge_style(u16::MAX, usize::MAX);
        assert!(
            edge.start_width_px.is_finite()
                && edge.start_width_px >= edge.end_width_px
                && edge.end_width_px > 0.
        );
        let summary = theme.resolve_summary_style(u16::MAX, None);
        let node = summary.node;
        for size in [
            node.radius_px,
            node.font_size_px,
            node.padding_x_px,
            node.padding_y_px,
            summary.stroke_width_px,
        ] {
            assert!(size.is_finite() && (0.0..=1024.).contains(&size));
        }
    }
}

#[test]
fn root_branch_colors_use_document_order_across_folds_and_hoists() {
    let mut hidden = card(5, 1, Left);
    hidden.hidden = true;
    hidden.sibling_order = 0;
    let g = graph([
        card(1, 0, Auto),
        card(2, 1, Left),
        card(3, 1, Right),
        card(4, 3, Auto),
        hidden,
        card(6, 0, Auto).with_branch_summary(BranchSummary::new(id(1), [id(3)])),
    ]);
    let store = GraphStore::new(g.clone());
    let theme = MindmapTheme::balanced_rainbow();
    let check = |source: &dyn GraphSource| {
        assert_eq!(document_root_branch_index(source, id(1)), None);
        assert_eq!(document_root_branch_index(source, id(4)), None);
        assert_eq!(document_root_branch_index(source, id(6)), Some(2));
        let index = document_root_branch_index(source, id(3)).unwrap();
        assert_eq!(index, 2);
        assert_eq!(
            theme.resolve_branch_color(index),
            theme.palette.branch_colors[2]
        );
    };
    check(&g);
    let mut view = CanvasView::default();
    view.sync_graph(&store);
    check(&store);
    view.set_view_collapsed(&store, id(1), Some(true));
    assert!(!view.is_node_effectively_visible(id(3)));
    check(&store);
    view.clear_view_fold_overrides(&store);
    view.set_focus_root(&store, Some(id(3)));
    assert!(!view.is_node_effectively_visible(id(2)));
    check(&store);
}

#[test]
fn palette_construction_and_cached_indices_match_individual_queries() {
    assert_eq!(ColorPalette::default(), ColorPalette::nordic_light());
    let surface = CanvasSurfaceStyle::new(ThemeColor::rgb(1, 2, 3), true);
    let colors = vec![ThemeColor::rgb(4, 5, 6)];
    let palette = ColorPalette::new("custom", surface, colors.clone());
    assert_eq!(palette.name, "custom");
    assert_eq!(palette.surface, surface);
    assert_eq!(palette.branch_colors, colors);
    let mut graph = graph([
        card(1, 0, Auto),
        card(2, 1, Left),
        card(3, 1, Right),
        card(4, 1, Left),
        card(5, 4, Auto),
        card(6, 0, Auto).with_branch_summary(BranchSummary::new(id(1), [id(4), id(2)])),
        card(7, 0, Auto),
        card(8, 7, Right),
    ]);
    graph.nodes.get_mut(&id(2)).unwrap().sibling_order = -20;
    graph.nodes.get_mut(&id(3)).unwrap().sibling_order = -20;
    graph.nodes.get_mut(&id(3)).unwrap().hidden = true;
    let store = GraphStore::new(graph.clone());
    let expected = document_root_branch_indices(&graph);
    assert_eq!(expected, document_root_branch_indices(&store));
    assert_eq!(expected, document_root_branch_indices(&Meter::new(&store)));
    for i in 1..=8 {
        assert_eq!(
            expected.get(&id(i)).copied(),
            document_root_branch_index(&store, id(i))
        );
    }
    let mut meter = Meter::new(&store);
    meter.scans = Some(Cell::new(0));
    assert_eq!(expected, document_root_branch_indices(&meter));
    assert!(meter.scans.unwrap().get() <= 2);
}

#[test]
fn radial_arrows_follow_visible_centers_and_radial_roots_keep_their_positions() {
    let mut other = card(4, 0, Auto);
    other.pos = CanvasPoint::new(2000., 800.);
    let mut store = GraphStore::new(graph([card(1, 0, Auto), card(2, 1, Right), other]));
    let policy = MindmapPolicy::default().with_layout(MindmapLayout::Radial(Default::default()));
    let mut scratch = LayoutScratch::default();
    let roots = [pos(&store, 1), pos(&store, 4)];
    apply_mindmap_command(
        &mut store,
        &policy,
        &LayoutGeometry::default(),
        &mut scratch,
        &tidy(),
        |_| unreachable!(),
    )
    .unwrap();
    assert_eq!([pos(&store, 1), pos(&store, 4)], roots);
    assert!(pos(&store, 2).x < pos(&store, 1).x);
    let mut view = CanvasView::default();
    view.sync_graph(&store);
    let nav = |current, dir| navigate_branch(&store, &view, &policy, id(current), dir);
    assert_eq!(nav(1, ArrowDirection::Left), Some(id(2)));
    assert_eq!(nav(1, ArrowDirection::Right), Some(id(4)));
    assert_eq!(nav(2, ArrowDirection::Right), Some(id(1)));
    view.set_view_collapsed(&store, id(1), Some(true));
    assert_eq!(
        navigate_branch(&store, &view, &policy, id(1), ArrowDirection::Left),
        None
    );
    let mut r = request(
        &[2],
        DropIntent::Canvas {
            pos: CanvasPoint::default(),
        },
    );
    r.drag_delta = CanvasPoint::new(25., 80.);
    let expected = pos(&store, 2) + r.drag_delta;
    apply_mindmap_command(
        &mut store,
        &policy,
        &LayoutGeometry::default(),
        &mut scratch,
        &Cmd::Drop(r),
        |_| unreachable!(),
    )
    .unwrap();
    assert_eq!(pos(&store, 2), expected);
}

#[test]
fn radial_root_navigation_skips_hidden_siblings_in_the_requested_direction() {
    let root_at = |i, x, y| Node::new("root", CanvasPoint::new(x, y), ()).with_id(id(i));
    let store = GraphStore::new(graph([
        root_at(1, 0., 0.),
        root_at(2, 200., 0.),
        root_at(3, 400., 20.),
        root_at(4, 100., 300.),
    ]));
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    assert!(view.set_view_node_hidden(&store, id(2), true));
    let policy = MindmapPolicy::default().with_layout(MindmapLayout::Radial(Default::default()));
    let nav = |node, dir| navigate_branch(&store, &view, &policy, id(node), dir);
    assert_eq!(nav(1, ArrowDirection::Right), Some(id(3)));
    assert_eq!(nav(3, ArrowDirection::Left), Some(id(1)));
    assert_eq!(nav(1, ArrowDirection::Down), Some(id(4)));
}

#[test]
fn radial_ghost_slots_use_policy_spacing() {
    let store = GraphStore::new(graph([
        card(1, 0, Auto),
        card(2, 1, Auto),
        card(3, 0, Auto),
    ]));
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    let mut policy =
        MindmapPolicy::default().with_layout(MindmapLayout::Radial(Default::default()));
    let preview = DropPreview::new(
        DropIntent::AsChild {
            parent: id(1),
            side: Right,
        },
        Some(id(1)),
        None,
    );
    let mut positions = Vec::new();
    for (node, rank) in [(25., 80.), (100., 280.)] {
        policy.spacing.nodesep = node;
        policy.spacing.ranksep = rank;
        let projected = plan_ghost_slot(
            &store,
            &view,
            &policy,
            &preview,
            &[id(3)],
            &mut LayoutScratch::default(),
        )
        .unwrap();
        assert_eq!(projected[&id(1)], pos(&store, 1));
        positions.push(projected);
    }
    for i in [2, 3] {
        let radius = |index: usize| (positions[index][&id(i)] - positions[index][&id(1)]).length();
        assert!(radius(1) > radius(0) + 150.);
    }
    assert!(
        plan_ghost_slot(
            &store,
            &view,
            &policy.with_budget(LayoutBudget::steps(0)),
            &preview,
            &[id(3)],
            &mut LayoutScratch::default(),
        )
        .is_none()
    );
}

#[test]
fn inherited_underlines_follow_the_incoming_connector_axis() {
    let theme = MindmapTheme::structured_study();
    for mode in [
        Mode::Radial,
        Mode::TopDown,
        Mode::BottomUp,
        Mode::Left,
        Mode::Right,
    ] {
        let mut parent = card(1, 0, Auto).with_branch_layout(mode);
        parent.branch_connector = Some(
            BranchConnectorStyle::new().with_attachment(BranchAttachment::bottom_underline(1)),
        );
        let g = graph([parent, card(2, 1, Right).with_branch_layout(Mode::Right)]);
        let (style, _) =
            theme.resolve_node_style_for_node(&g, &mut BranchPaletteCache::default(), id(2));
        // A local Radial marker inherits the theme's bilateral skeleton.
        assert_eq!(
            style.underlined,
            matches!(mode, Mode::Left | Mode::Right | Mode::Radial)
        );
    }
}

#[test]
fn theme_default_attachment_respects_the_skeleton_direction() {
    let mut theme = MindmapTheme::structured_study();
    theme.skeleton.branch.attachment = BranchAttachment::bottom_underline(1);
    let g = graph([card(1, 0, Auto), card(2, 1, Right)]);
    for mode in [Mode::Radial, Mode::TopDown, Mode::BottomUp, Mode::Right] {
        theme.skeleton.layout = MindmapLayout::from_branch_mode(mode);
        let (style, _) =
            theme.resolve_node_style_for_node(&g, &mut BranchPaletteCache::default(), id(2));
        assert_eq!(style.underlined, mode == Mode::Right);
    }
}

#[test]
fn active_layout_suppresses_underlines_on_cards_and_summaries() {
    let mut summary = card(4, 0, Auto);
    summary.branch_summary = Some(BranchSummary::new(id(1), [id(2), id(3)]));
    let g = graph([
        card(1, 0, Auto),
        card(2, 1, Right),
        card(3, 1, Right),
        summary,
        card(5, 2, Right),
    ]);
    let theme = MindmapTheme::organic_underline_light();
    let mut cache = BranchPaletteCache::default();
    for (node, root_branch) in [(2, 2), (4, 4), (5, 2)] {
        let (original, branch) = theme.resolve_node_style_in_layout(&g, &mut cache, id(node), None);
        assert_eq!(branch, Some(id(root_branch)));
        assert_eq!(original.shape, NodeShape::Underline);
        for layout in [Mode::Radial, Mode::TopDown, Mode::BottomUp] {
            let (style, branch) =
                theme.resolve_node_style_in_layout(&g, &mut cache, id(node), Some(layout));
            assert_eq!(branch, Some(id(root_branch)));
            assert_eq!(style.shape, NodeShape::Borderless);
            assert!(!style.underlined);
            assert_eq!(
                (style.fill, style.border, style.text),
                (original.fill, original.border, original.text)
            );
        }
    }
    let mut card_theme = MindmapTheme::structured_study();
    card_theme.skeleton.branch.attachment = BranchAttachment::bottom_underline(1);
    for layout in [Mode::Radial, Mode::TopDown] {
        let (style, _) =
            card_theme.resolve_node_style_in_layout(&g, &mut cache, id(2), Some(layout));
        assert_eq!(style.shape, NodeShape::Card);
        assert!(!style.underlined);
    }
}

#[test]
fn deleted_rainbow_branch_inherits_last_painted_style_without_live_lookups() {
    use jellyflow::{
        CanvasProfile, EdgeInkStyle, EdgeRoute, EdgeStyleTarget, StructuralConnectorMode,
        TrunkStyleAccumulator, ViewSize,
    };
    let mut g = graph([card(1, 0, Auto), card(2, 1, Right), card(3, 1, Right)]);
    for (n, x, y) in [(1, 10., 120.), (2, 360., 10.), (3, 360., 240.)] {
        g.nodes.get_mut(&id(n)).unwrap().pos = CanvasPoint::new(x, y);
    }
    let mut store = GraphStore::new(g);
    let mut profile = CanvasProfile::default();
    profile.motion.exit_ghost.enabled = true;
    profile.scene.structural_connectors =
        StructuralConnectorMode::derived(EdgeRoute::organic_trunk());
    let mut engine = jellyflow::CanvasEngine::new(profile);
    engine.sync(&store);
    let frame = |engine: &mut jellyflow::CanvasEngine, store: &GraphStore| {
        let m = engine.begin_frame(store, ViewSize::new(900., 600.));
        engine.finish_frame(store, m, [])
    };
    let live = frame(&mut engine, &store);
    let theme = MindmapTheme::balanced_rainbow();
    let mut groups = TrunkStyleAccumulator::new();
    let mut expected = Vec::new();
    for item in &live.edge_plan.resting_edges {
        let index = document_root_branch_index(&store, item.root_branch.unwrap()).unwrap();
        let mut style = theme.to_edge_style_with_index(
            EdgeStyleTarget::from_edge_item(item, &live.presentation),
            2.,
            |_| Some(index),
        );
        if index == 0 {
            style = style.with_opacity(0.);
        }
        groups.record_edge_item(item, style, theme.palette.neutral_trunk, 2.);
        expected.push((item.view_edge, style));
    }
    assert_eq!(expected.len(), 2);
    assert_ne!(expected[0].1.color, expected[1].1.color);
    store.delete([id(2), id(3)], []);
    engine.sync(&store);
    let gone = frame(&mut engine, &store);
    groups.retain_frame_exits(&gone);
    groups.clear();
    assert_eq!(gone.exiting_edges.len(), 2);
    for item in &gone.exiting_edges {
        let overrides =
            theme.to_edge_style_with_index(EdgeStyleTarget::ExitingEdge { item }, 2., |_| panic!());
        assert_eq!(overrides, EdgeInkStyle::new());
        let got = groups.exiting_edge_input(item, overrides, 1., 2.).style;
        let base = expected
            .iter()
            .find(|(key, _)| *key == item.view_edge)
            .unwrap()
            .1;
        assert_eq!(
            (got.color, got.target_color, got.width, got.end_width),
            (base.color, base.target_color, base.width, base.end_width)
        );
        assert_eq!(got.opacity, Some(base.opacity.unwrap_or(1.) * item.opacity));
    }
    for item in &gone.exiting_trunks {
        assert_eq!(
            theme.to_edge_style_with_index(
                EdgeStyleTarget::ExitingTrunk { item },
                2.,
                |_| panic!()
            ),
            EdgeInkStyle::new()
        );
    }
}
