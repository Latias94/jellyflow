use super::*;
use jellyflow_layout::RadialOptions;

#[test]
fn layout_and_reflow_types_round_trip_without_independent_knobs() {
    assert_eq!(MindmapPolicy::default().layout, MindmapLayout::Bilateral);
    assert_eq!(MindmapPolicy::default().reflow, ReflowPolicy::KeepRoot);
    for mode in [
        Mode::Bilateral,
        Mode::Right,
        Mode::Left,
        Mode::TopDown,
        Mode::BottomUp,
        Mode::IndentOutline,
        Mode::Radial,
    ] {
        let layout = MindmapLayout::from_branch_mode(mode);
        assert_eq!(layout.branch_layout_mode(), mode);
        assert_eq!(layout.is_radial(), mode.is_radial());
        assert_eq!(
            layout.radial_options(),
            mode.is_radial().then(RadialOptions::default)
        );
        assert_eq!(
            serde_json::from_slice::<MindmapLayout>(&serde_json::to_vec(&layout).unwrap()).unwrap(),
            layout
        );
        let policy = MindmapPolicy::default().with_layout(layout);
        let mut profile = CanvasProfile::mindmap();
        policy.sync_profile(&mut profile);
        assert_eq!(profile.drop.orientation, mode);
    }
    for reflow in [
        ReflowPolicy::KeepRoot,
        ReflowPolicy::KeepEditedNode,
        ReflowPolicy::LocalSlackFirst,
    ] {
        assert_eq!(MindmapPolicy::default().with_reflow(reflow).reflow, reflow);
        assert_eq!(
            serde_json::from_slice::<ReflowPolicy>(&serde_json::to_vec(&reflow).unwrap()).unwrap(),
            reflow
        );
    }
}

#[test]
fn all_six_themes_by_five_layouts_preserve_geometry_and_style_invariants() {
    let themes = [
        MindmapTheme::organic_underline_light(),
        MindmapTheme::organic_underline_dark(),
        MindmapTheme::balanced_rainbow_light(),
        MindmapTheme::radial_bloom_dark(),
        MindmapTheme::org_chart_light(),
        MindmapTheme::study_cards_light(),
    ];
    let layouts = [
        MindmapLayout::Bilateral,
        MindmapLayout::Right,
        MindmapLayout::TopDown,
        MindmapLayout::IndentOutline,
        MindmapLayout::Radial(RadialOptions::default()),
    ];
    let parents = [0, 1, 1, 1, 2, 2, 3, 3, 4, 4, 5, 7, 9];
    let mut cells = 0;
    let mut scratch = LayoutScratch::default();
    for preset in themes {
        for layout in layouts {
            let mut theme = preset.clone();
            theme.skeleton = theme.skeleton.with_layout(layout);
            let mode = layout.branch_layout_mode();
            let policy = MindmapPolicy::default().with_layout(theme.layout());
            let mut profile = CanvasProfile::mindmap_derived();
            profile.drop.orientation = Mode::BottomUp;
            policy.sync_profile(&mut profile);
            assert_eq!(profile.drop.orientation, policy.layout.branch_layout_mode());
            let store = GraphStore::new(graph(parents.into_iter().enumerate().map(
                |(index, parent)| {
                    card(index as u64 + 1, parent, Auto)
                        .with_fixed_size(CanvasSize::new(
                            100. + (index % 4) as f32 * 37.,
                            50. + (index % 3) as f32 * 23.,
                        ))
                        .with_origin((0.5, 0.5))
                },
            )));
            let plan = plan_mindmap_command(
                &store,
                &policy,
                &LayoutGeometry::default(),
                &mut scratch,
                &tidy(),
            )
            .unwrap_or_else(|error| panic!("{} / {layout:?}: {error}", theme.skeleton.name));
            assert_eq!(plan.preview_positions.len(), parents.len());
            let mut cache = BranchPaletteCache::default();
            let mut rectangles: Vec<(NodeId, CanvasRect)> = Vec::new();
            for (&node, &position) in &plan.preview_positions {
                assert!(position.is_finite(), "{} / {layout:?}", theme.skeleton.name);
                let mut card = store.graph().nodes[&node].clone();
                card.pos = position;
                let rect = card.rect_with_fallback(None, policy.default_card_size);
                assert!(rect.is_finite());
                for &(other, other_rect) in &rectangles {
                    assert!(
                        rect.right() <= other_rect.left()
                            || other_rect.right() <= rect.left()
                            || rect.bottom() <= other_rect.top()
                            || other_rect.bottom() <= rect.top(),
                        "{} / {layout:?}: {node:?} overlaps {other:?}",
                        theme.skeleton.name
                    );
                }
                rectangles.push((node, rect));
                let (style, _) =
                    theme.resolve_node_style_in_layout(&store, &mut cache, node, Some(mode));
                if !mode.supports_underline() {
                    assert!(!style.underlined);
                    assert!(style.underline_width_px.is_none());
                }
            }
            assert_local_layout_precedence(&theme);
            cells += 1;
        }
    }
    assert_eq!(cells, 30);
}

fn assert_local_layout_precedence(theme: &MindmapTheme) {
    let local = graph([
        card(1, 0, Auto),
        card(2, 1, Right).with_branch_layout(Mode::TopDown),
        card(3, 2, Right),
        card(4, 1, Right).with_branch_layout(Mode::Right),
        card(5, 4, Right),
    ]);
    let mut cache = BranchPaletteCache::default();
    for mode in [Mode::Right, Mode::Bilateral] {
        let (vertical, _) =
            theme.resolve_node_style_in_layout(&local, &mut cache, id(3), Some(mode));
        assert!(!vertical.underlined);
        assert!(vertical.underline_width_px.is_none());
    }
    let (horizontal, _) =
        theme.resolve_node_style_in_layout(&local, &mut cache, id(5), Some(Mode::Right));
    let (radial, _) =
        theme.resolve_node_style_in_layout(&local, &mut cache, id(5), Some(Mode::Radial));
    assert!(!radial.underlined);
    assert!(radial.underline_width_px.is_none());
    assert_eq!(
        horizontal.underlined,
        theme.resolve_node_style(2, Some(1)).underlined
            || theme
                .skeleton
                .branch
                .attachment
                .applies_underline_at(2, true)
    );
}
