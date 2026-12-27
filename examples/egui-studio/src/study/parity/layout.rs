use super::*;
#[test]
fn height_growth_keeps_auto_wings_and_unrelated_root() {
    let mut scene = Studio::new().scene;
    let mut graph = scene.store.graph().clone();
    for id in [LEFT, RIGHT] {
        let node = graph.nodes.get_mut(&id).unwrap();
        node.branch_side = BranchSide::Auto;
        node.sizing = NodeSizing::fixed_width(140.);
    }
    let third = NodeId::from_u64(5);
    let mut card = StudyCard::excerpt(5).with_branch_parent(ROOT, 20);
    card.id = third;
    graph.add_node(card);
    scene.store = StudyStore::new(graph);
    assert!(apply_mindmap_layout(&mut scene.store, None, scene.layout_mode).unwrap());
    let wings = |store: &StudyStore| {
        [LEFT, RIGHT, third].map(|id| {
            let node = &store.graph().nodes[&id];
            assert!(!node.branch_side_locked);
            assert_ne!(node.branch_side, BranchSide::Auto);
            assert_eq!(
                node.branch_side == BranchSide::Left,
                node.pos.x < store.graph().nodes[&ROOT].pos.x
            );
            node.branch_side
        })
    };
    let initial = wings(&scene.store);
    let original = scene.store.graph().nodes[&LEFT].pos;
    let mut geometry = LayoutGeometry::default();
    for height in [700., 1400.] {
        geometry
            .node_sizes
            .insert(LEFT, CanvasSize::new(140., height));
        let outcome = apply_mindmap_command(
            &mut scene.store,
            &scene.layout_mode.policy(),
            &geometry,
            &mut LayoutScratch::default(),
            &MindmapCommand::ReflowOnSizeChange {
                changed_nodes: vec![LEFT],
                anchor: None,
            },
            |_| unreachable!(),
        )
        .unwrap();
        assert!(matches!(outcome, ApplyOutcome::Applied(_)));
        assert_ne!(scene.store.graph().nodes[&LEFT].pos, original);
        assert_eq!(wings(&scene.store), initial);
        assert_eq!(
            scene.store.graph().nodes[&OTHER].pos,
            CanvasPoint::new(0., 0.)
        );
    }
}

#[test]
fn fold_compacts_the_visible_tree_without_document_changes() {
    let mut scene = StudyScene::new(false);
    scene.canvas.engine.sync(&scene.store);
    let before = scene.store.graph().clone();
    let root = before
        .nodes
        .values()
        .find(|n| n.data.title == "Spatial Knowledge Engine")
        .unwrap()
        .id;
    let top = before
        .nodes
        .values()
        .find(|n| n.data.title == "FlexTree & Semantic LOD")
        .unwrap()
        .id;
    let bottom = before
        .nodes
        .values()
        .find(|n| n.data.title == "Fold, Hoist & Cross-Links")
        .unwrap()
        .id;
    scene.toggle_fold(top);
    let view = scene.canvas.engine.view();
    assert!(view.view_layout_overrides().contains_key(&root));
    assert!(view.view_resting_pos(bottom).unwrap().y < before.nodes[&bottom].pos.y);
    scene.toggle_fold(top);
    assert!(
        scene
            .canvas
            .engine
            .view()
            .view_layout_overrides()
            .is_empty()
    );
    assert_eq!(scene.store.graph(), &before);
    assert!(!scene.store.can_undo());
}

#[test]
fn all_presets_drive_layout_surface_and_branch_styles() {
    let mut studio = Studio::new();
    assert_eq!(studio.scene.theme, MindmapTheme::structured_study());
    for (preset, theme) in [
        (Preset::Organic, MindmapTheme::organic_underline_light()),
        (Preset::Balanced, MindmapTheme::balanced_rainbow()),
        (Preset::OrgChart, MindmapTheme::org_chart_clean()),
        (Preset::Midnight, MindmapTheme::organic_underline_dark()),
        (Preset::Radial, MindmapTheme::radial_bloom_dark()),
        (Preset::Study, MindmapTheme::structured_study()),
    ] {
        studio.scene.set_preset(preset);
        studio.step(vec![]);
        let scene = &mut studio.scene;
        let policy = scene.layout_mode.policy();
        assert_eq!(policy.layout, theme.layout());
        assert_eq!(
            scene.canvas.engine.view().structural_connectors(),
            theme.structural_connector_mode()
        );
        let surface = theme.palette.surface;
        assert_eq!(scene.dark, surface.dark);
        assert_eq!(
            scene.canvas.appearance.theme.surface.background,
            color(surface.background)
        );
        assert_eq!(
            scene.canvas.appearance.theme.surface.grid,
            color(surface.grid_color)
        );
        use jellyflow::{BackgroundPattern, SummaryBracketShape};
        use jellyflow_mindmap::ThemeGridKind;
        let expected = match surface.grid_kind {
            ThemeGridKind::None => BackgroundPattern::None,
            ThemeGridKind::Dots => BackgroundPattern::Dots {
                spacing: 28.,
                radius: 1.,
                major_every: 0,
                major_radius: 1.5,
            },
            ThemeGridKind::Lines => BackgroundPattern::Lines {
                spacing: 28.,
                width: 1.,
                major_every: 0,
                major_width: 1.5,
            },
            ThemeGridKind::Cross => BackgroundPattern::Cross {
                spacing: 28.,
                width: 1.,
                arm_length: 3.,
                major_every: 0,
            },
            other => panic!("unexpected grid {other:?}"),
        };
        assert_eq!(scene.canvas.appearance.background.pattern, expected);
        assert_eq!(
            scene.canvas.appearance.edge_emphasis,
            jellyflow::EdgeEmphasisMode::Default
        );
        assert_eq!(
            scene.canvas.engine.profile().scene.summary_bracket_shape,
            match preset {
                Preset::Study => SummaryBracketShape::SquareBracket,
                Preset::OrgChart => SummaryBracketShape::StraightBar,
                _ => SummaryBracketShape::CurlyBrace,
            }
        );
        for (id, index) in [(ROOT, None), (LEFT, Some(0)), (RIGHT, Some(1))] {
            let depth = u16::from(index.is_some());
            assert_eq!(
                styles::node_style(
                    &scene.palette,
                    &scene.theme,
                    &scene.store,
                    id,
                    policy.layout.branch_layout_mode()
                ),
                theme.resolve_node_style(depth, index)
            );
        }
        let engine = &mut scene.canvas.engine;
        let mount = engine.begin_frame(&scene.store, ViewSize::new(1050., 700.));
        let plan = engine.finish_frame(&scene.store, mount, []);
        let item = plan
            .edge_plan
            .resting_edges
            .iter()
            .chain(&plan.edge_plan.elevated_edges)
            .find(|e| e.view_edge == jellyflow::ViewEdgeId::Structural(RIGHT))
            .unwrap();
        let edge = styles::edge_style(
            &scene.palette,
            &scene.theme,
            &scene.store,
            EdgeStyleTarget::from_edge_item(item, &plan.presentation),
        );
        let expected = theme.resolve_edge_style(1, 1);
        assert_eq!(edge.color, Some(color(expected.start_color)));
        assert_eq!(edge.width, Some(expected.start_width_px));
        assert_eq!(
            edge.end_width,
            expected.is_tapered.then_some(expected.end_width_px)
        );
        let route = scene.canvas.engine.view().structural_route(RIGHT).unwrap();
        if preset == Preset::Organic || preset == Preset::Midnight {
            let Some(jellyflow::PathCommand::LineTo(end)) = route.path.commands.last() else {
                panic!("missing underline");
            };
            assert_eq!(end.x - route.endpoints.target.point.x, 140.);
            assert_eq!(end.y, route.endpoints.target.point.y);
        }
    }
}

#[test]
fn flat_card_uses_the_resolved_screen_baseline_and_dimmed_ink() {
    use jellyflow::{BranchAttachment, ViewPoint, ViewRect};
    let theme = MindmapTheme::organic_underline_light();
    let node = theme.resolve_summary_style(1, Some(1)).node;
    let line = theme
        .resolve_fallback_underline(
            &node,
            false,
            ViewRect::new(ViewPoint::new(10., 20.), ViewSize::new(100., 40.)),
            4.,
            Some(BranchAttachment::bottom_underline_ratio(1, 0.75).with_inset_px(3.)),
        )
        .unwrap();
    let mut output = Context::default().run_ui(RawInput::default(), |ui| {
        styles::paint_flat_card(
            ui.painter(),
            Rect::from_min_size(pos2(10., 20.), vec2(100., 40.)),
            NodeLod::Full,
            Color32::RED,
            false,
            Some(line),
            0.5,
        );
    });
    output.textures_delta.clear();
    assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
        egui::Shape::LineSegment { points, stroke }
            if *points == [pos2(10., 38.), pos2(110., 38.)]
                && stroke.width == line.width_px
                && stroke.color == color(line.color).gamma_multiply(0.5))));
}

#[test]
fn flat_overview_paints_an_accent_bar_and_selection() {
    let ctx = Context::default();
    let accent = Color32::from_rgb(24, 160, 94);
    for highlighted in [false, true] {
        let mut output = ctx.run_ui(RawInput::default(), |ui| {
            styles::paint_flat_card(
                ui.painter(),
                Rect::from_min_size(pos2(30., 50.), vec2(40., 10.)),
                NodeLod::Overview,
                accent,
                highlighted,
                None,
                1.,
            );
        });
        output.textures_delta.clear();
        let shapes: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| {
                if let egui::Shape::Rect(rect) = &shape.shape
                    && rect.rect.left() == 30.
                    && rect.fill != Color32::TRANSPARENT
                {
                    Some(rect)
                } else {
                    None
                }
            })
            .collect();
        assert!(
            shapes
                .iter()
                .any(|shape| shape.rect.width() == 40. && shape.rect.height() > 0.)
        );
        assert_eq!(
            shapes.iter().any(|shape| shape.rect.width() == 2.5),
            highlighted
        );
    }
}

#[test]
fn fork_presets_switch_connectors_and_respect_the_sibling_axis() {
    for preset in [Preset::Study, Preset::OrgChart] {
        let mut studio = Studio::new();
        let point = pos2(810., 290.);
        studio.press(point);
        studio.step(vec![button(point, false)]);
        let child = studio
            .scene
            .store
            .add_node(StudyCard::excerpt(5).with_branch_parent(RIGHT, 0))
            .unwrap();
        studio.scene.set_preset(preset);
        studio.step(vec![]);
        studio.step(vec![key(Key::B, Modifiers::COMMAND | Modifiers::SHIFT)]);
        let scene = &studio.scene;
        assert_eq!(scene.status, "Curved underline");
        let style = styles::node_style(
            &scene.palette,
            &scene.theme,
            &scene.store,
            child,
            scene.policy().layout.branch_layout_mode(),
        );
        let connector = scene.store.graph().nodes[&RIGHT].branch_connector.unwrap();
        assert!(matches!(
            connector.attachment,
            Some(jellyflow::BranchAttachment::BottomUnderline { .. })
        ));
        if preset == Preset::OrgChart {
            // The vertical flow keeps top and bottom available for branch anchors.
            assert!(matches!(style.shape, NodeShape::RoundedRect { .. }));
            assert!(!style.underlined);
            continue;
        }
        assert_eq!(style.shape, NodeShape::Underline);
        assert_eq!(style.fill.a, 0);
        assert!(style.underlined);
    }
}

#[test]
fn animated_fold_requests_repaint_and_shoal_clears_tree_overrides() {
    let mut studio = Studio::new();
    studio.scene = StudyScene::new(false);
    for _ in 0..5 {
        studio.step(vec![]);
    }
    let branch = studio
        .scene
        .store
        .graph()
        .nodes
        .values()
        .find(|node| node.data.title == "FlexTree & Semantic LOD")
        .unwrap()
        .id;
    studio.scene.toggle_fold(branch);
    assert!(studio.scene.canvas.engine.wake_demand().needs_tick());
    studio.step(vec![]);
    assert!(studio.ctx.has_requested_repaint());
    studio.scene.apply_layout(StudyLayoutMode::Shoal);
    assert!(
        studio
            .scene
            .canvas
            .engine
            .view()
            .view_layout_overrides()
            .is_empty()
    );
    studio.scene.toggle_fold(branch);
    studio.scene.toggle_fold(branch);
    assert!(
        studio
            .scene
            .canvas
            .engine
            .view()
            .view_layout_overrides()
            .is_empty()
    );
}

#[test]
fn radial_switch_clears_offsets_and_fits_destination_during_animation() {
    let mut studio = Studio::new();
    for preset in [Preset::Radial, Preset::Study] {
        studio.scene.canvas.engine.command(
            &mut studio.scene.store,
            vec![GraphChange::SetBranchOffset {
                node: RIGHT,
                offset: CanvasPoint::new(1100., 800.),
            }],
        );
        studio.scene.set_preset(preset);
        studio.step(vec![]);
        let scene = &studio.scene;
        assert_eq!(
            scene.store.graph().nodes[&RIGHT].branch_offset,
            CanvasPoint::default()
        );
        let bounds = scene
            .canvas
            .engine
            .view()
            .content_bounds(&scene.store, false)
            .unwrap();
        let viewport = scene.canvas.engine.viewport_destination();
        let visible = scene
            .canvas
            .engine
            .safe_viewport_rect(scene.viewport_size)
            .to_canvas_rect(viewport)
            .unwrap();
        assert!(visible.contains_rect(bounds), "{visible:?} {bounds:?}");
    }
}

#[test]
fn switching_presets_remeasures_the_study_document_without_overlapping_notes() {
    let mut studio = Studio::new();
    studio.scene = StudyScene::new(false);
    studio.scene.canvas.reduce_motion = true;
    studio.step(vec![]);
    studio.step(vec![]);
    for preset in Preset::ALL.into_iter().chain([Preset::Study]) {
        studio.scene.set_preset(preset);
        studio.step(vec![]);
        studio.step(vec![]);
        let scene = &studio.scene;
        let mut cards = vec![];
        for node in scene
            .store
            .graph()
            .nodes
            .values()
            .filter(|n| !n.data.is_frame)
        {
            let rect = scene
                .canvas
                .engine
                .view()
                .node_rect(&scene.store, node.id)
                .unwrap();
            for &(name, other) in &cards {
                assert!(
                    !rect.intersects(other),
                    "{preset:?}: {name} {other:?} and {} {rect:?}",
                    node.data.title
                );
            }
            cards.push((&node.data.title, rect));
        }
    }
}

#[test]
fn layout_and_drop_orientation_replay_together_and_failure_keeps_both() {
    let mut studio = Studio::new();
    let s = &mut studio.scene;
    let before = s.store.graph().clone();
    s.apply_layout(StudyLayoutMode::TopDown);
    let after = s.store.graph().clone();
    assert_ne!(before, after);
    for (redo, mode, graph) in [
        (false, StudyLayoutMode::Bilateral, &before),
        (true, StudyLayoutMode::TopDown, &after),
    ] {
        s.history(redo);
        assert_eq!(s.layout_mode, mode);
        assert_eq!(
            s.canvas.engine.profile().drop.orientation,
            mode.policy().layout.branch_layout_mode()
        );
        assert_eq!(s.store.graph(), graph);
    }
    s.store
        .set_policy(GraphPolicy::default().with_read_only(true));
    s.apply_layout(StudyLayoutMode::Right);
    assert_eq!(s.layout_mode, StudyLayoutMode::TopDown);
    assert_eq!(
        s.canvas.engine.profile().drop.orientation,
        BranchLayoutMode::TopDown
    );
    assert!(!s.status.contains("Applied"));
    assert_eq!(s.store.graph(), &after);
}
