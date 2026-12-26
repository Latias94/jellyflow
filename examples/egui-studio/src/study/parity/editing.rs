use super::*;

#[test]
fn same_frame_cut_undo_paste_uses_the_restored_document() {
    for paste in [
        vec![key(Key::V, Modifiers::COMMAND)],
        vec![Event::Paste(String::new())],
        vec![key(Key::V, Modifiers::COMMAND), Event::Paste(String::new())],
    ] {
        let mut studio = Studio::new();
        studio
            .scene
            .canvas
            .select_node(&studio.scene.store, Some(LEFT));
        studio.step(vec![]).response.request_focus();
        let original = studio.scene.store.graph().clone();
        let mut events = vec![
            key(Key::X, Modifiers::COMMAND),
            Event::Cut,
            key(Key::Z, Modifiers::COMMAND),
        ];
        events.extend(paste);
        studio.step(events);
        assert!(studio.scene.store.graph().nodes.contains_key(&LEFT));
        assert_eq!(
            studio.scene.store.graph().nodes.len(),
            original.nodes.len() + 1
        );
        studio.step(vec![key(Key::Z, Modifiers::COMMAND)]);
        assert_eq!(studio.scene.store.graph(), &original);
    }
}

#[test]
fn undo_before_cut_in_one_frame_cuts_the_restored_title() {
    let mut studio = Studio::new();
    let before = studio.scene.store.graph().clone();
    studio
        .scene
        .store
        .update_node_data(LEFT, |card| card.title = "Changed".into())
        .unwrap();
    studio
        .scene
        .canvas
        .select_node(&studio.scene.store, Some(LEFT));
    studio.step(vec![]).response.request_focus();
    studio.step(vec![key(Key::Z, Modifiers::COMMAND), Event::Cut]);
    assert!(!studio.scene.store.graph().nodes.contains_key(&LEFT));
    studio.step(vec![key(Key::Z, Modifiers::COMMAND)]);
    assert_eq!(studio.scene.store.graph(), &before);
}

#[test]
fn same_frame_canvas_shortcuts_and_history_follow_input_order() {
    for (shortcut, modifiers) in [
        (Key::Delete, Modifiers::NONE),
        (Key::Backspace, Modifiers::NONE),
        (Key::D, Modifiers::COMMAND),
        (Key::X, Modifiers::COMMAND),
    ] {
        let mut studio = Studio::new();
        studio
            .scene
            .canvas
            .select_node(&studio.scene.store, Some(LEFT));
        studio.step(vec![]).response.request_focus();
        let before = studio.scene.store.graph().clone();
        studio.step(vec![
            key(shortcut, modifiers),
            key(Key::Z, Modifiers::COMMAND),
        ]);
        assert_eq!(studio.scene.store.graph(), &before, "{shortcut:?}");
        assert_eq!(studio.scene.redo.len(), 1);
        studio.step(vec![key(Key::Y, Modifiers::COMMAND)]);
        assert_ne!(studio.scene.store.graph(), &before);
    }
}

#[test]
fn study_mindmap_parity() {
    let mut studio = Studio::new();
    let initial = studio.scene.store.graph().clone();
    studio.press(pos2(170., 290.));
    let slot = pos2(810., 244.);
    studio.step(vec![Event::PointerMoved(slot)]);
    let engine = &studio.scene.canvas.engine;
    let preview = engine
        .presentation(&studio.scene.store)
        .drop_preview
        .unwrap();
    assert!(
        matches!(
            preview.intent,
            DropIntent::InsertSibling {
                parent: Some(ROOT),
                side: Some(BranchSide::Right),
                after_node: Some(RIGHT),
                ..
            }
        ),
        "{preview:?}"
    );
    assert!(engine.view().drag_preview_overrides().contains_key(&RIGHT));
    assert_eq!(studio.scene.store.graph(), &initial);
    let response = studio.step(vec![button(slot, false)]);
    assert!(response.drop_committed(), "{:?}", response.events);
    let graph = studio.scene.store.graph();
    assert_eq!(graph.nodes[&LEFT].branch_parent, Some(ROOT));
    assert_eq!(graph.nodes[&LEFT].branch_side, BranchSide::Right);
    assert!(graph.nodes[&LEFT].pos.x > graph.nodes[&ROOT].pos.x);
    assert!(graph.nodes[&LEFT].sibling_order < graph.nodes[&RIGHT].sibling_order);
    assert_eq!(graph.nodes[&OTHER].pos, CanvasPoint::new(0., 0.));
    studio.undo_exactly_once(&initial);

    for cut in [false, true] {
        let mut studio = Studio::new();
        let before = studio.scene.store.graph().clone();
        let response = if cut {
            studio.scene.canvas.set_tool_mode(ToolMode::Cut);
            studio.press(pos2(660., 210.));
            let end = pos2(660., 370.);
            studio.step(vec![Event::PointerMoved(end)]);
            studio.step(vec![button(end, false)])
        } else {
            let mid = pos2(660., 290.);
            studio.press(mid);
            studio.step(vec![button(mid, false)]);
            assert!(
                studio
                    .scene
                    .canvas
                    .engine
                    .view()
                    .selection()
                    .structural_branches
                    .contains(&RIGHT)
            );
            studio.step(vec![key(Key::Delete, Modifiers::NONE)])
        };
        assert!(
            response
                .events
                .iter()
                .any(|e| matches!(e, CanvasEvent::BranchesDetached { nodes } if nodes == &[RIGHT])),
            "{:?}",
            response.events
        );
        studio.step(vec![]);
        assert_eq!(studio.scene.store.graph().nodes[&RIGHT].branch_parent, None);
        assert!(
            studio
                .scene
                .canvas
                .engine
                .view()
                .structural_route(RIGHT)
                .is_none()
        );
        studio.undo_exactly_once(&before);
    }

    let mut studio = Studio::new();
    let before = studio.scene.store.graph().clone();
    let at = pos2(531., 290.);
    studio
        .scene
        .canvas
        .begin_external_drag(ExternalDragPayload::new(EXCERPT, "Excerpt"));
    studio.press(at);
    let response = studio.step(vec![button(at, false)]);
    assert!(response.drop_handled() && response.external_drop().is_none());
    assert_eq!(
        response
            .events
            .iter()
            .filter(|event| matches!(event,
        CanvasEvent::DropCommitted { external_payload_id: Some(id), .. } if id == EXCERPT))
            .count(),
        1
    );
    studio.step(vec![]);
    assert_eq!(
        studio.scene.store.graph().nodes.len(),
        before.nodes.len() + 1
    );
    let inserted = *studio
        .scene
        .canvas
        .engine
        .view()
        .selection()
        .nodes
        .first()
        .unwrap();
    assert_eq!(
        studio.scene.store.graph().nodes[&inserted].branch_parent,
        Some(ROOT)
    );
    studio.undo_exactly_once(&before);

    let scene = &mut studio.scene;
    scene.canvas.select_node(&scene.store, Some(ROOT));
    let mut collected = Vec::new();
    for _ in 0..10 {
        scene.spawn_quick_card();
        let id = *scene
            .canvas
            .engine
            .view()
            .selection()
            .nodes
            .first()
            .unwrap();
        assert_eq!(scene.canvas.engine.view().ancestors(id), [ROOT]);
        assert_eq!(
            scene.store.graph().nodes[&OTHER].pos,
            CanvasPoint::new(0., 0.)
        );
        collected.push(id);
    }
    let mut children = vec![];
    scene
        .store
        .for_each_branch_child(Some(ROOT), &mut |id| children.push(id));
    assert_eq!(&children[2..], collected);
    scene.apply_layout(StudyLayoutMode::Shoal);
    let graph = scene.store.graph();
    assert!(graph.edges.is_empty());
    for id in children {
        assert_eq!(graph.nodes[&id].branch_parent, Some(ROOT));
        assert!(graph.nodes[&id].pos.x > graph.nodes[&ROOT].pos.x);
    }
}

#[test]
fn canvas_keys_respect_wings_and_ime_composition() {
    let mut studio = Studio::new();
    let point = pos2(470., 290.);
    studio.press(point);
    studio.step(vec![button(point, false)]);
    let selected = |s: &Studio| {
        *s.scene
            .canvas
            .engine
            .view()
            .selection()
            .nodes
            .first()
            .unwrap()
    };
    studio.step(vec![key(Key::ArrowLeft, Modifiers::NONE)]);
    assert_eq!(selected(&studio), LEFT);
    studio.step(vec![Event::Ime(egui::ImeEvent::Preedit {
        text: "go".into(),
        active_range_chars: None,
    })]);
    studio.step(vec![key(Key::Enter, Modifiers::NONE)]);
    studio.step(vec![
        Event::Ime(egui::ImeEvent::Commit("語".into())),
        key(Key::Tab, Modifiers::NONE),
    ]);
    assert!(!studio.scene.store.can_undo());
    studio.step(vec![key(Key::Enter, Modifiers::NONE)]);
    let sibling = selected(&studio);
    assert_ne!(sibling, LEFT);
    assert_eq!(
        studio.scene.store.graph().nodes[&sibling].branch_side,
        BranchSide::Left
    );
    studio.step(vec![key(Key::Tab, Modifiers::NONE)]);
    let child = selected(&studio);
    assert_eq!(
        studio.scene.store.graph().nodes[&child].branch_parent,
        Some(sibling)
    );
    studio.step(vec![key(Key::Tab, Modifiers::SHIFT)]);
    assert_eq!(
        studio.scene.store.graph().nodes[&child].branch_parent,
        Some(ROOT)
    );
}

#[test]
fn summary_shortcut_creates_a_bracket_and_undo_restores_the_range() {
    for count in 1..=2 {
        let mut studio = Studio::new();
        let point = pos2(810., 290.);
        studio.press(point);
        studio.step(vec![button(point, false)]);
        let second = NodeId::from_u64(5);
        let mut card = StudyCard::excerpt(5).with_branch_parent(ROOT, 20);
        card.id = second;
        card.branch_side = BranchSide::Right;
        studio.scene.store.add_node(card).unwrap();
        studio.scene.store.clear_history();
        let before = studio.scene.store.graph().clone();
        let targets = [RIGHT, second][..count].to_vec();
        let mut selection = jellyflow::Selection::default();
        selection.nodes.extend(targets.iter().copied());
        studio
            .scene
            .canvas
            .engine
            .set_selection(&studio.scene.store, selection);
        let mods = if count == 1 {
            Modifiers::SHIFT
        } else {
            Modifiers::COMMAND | Modifiers::SHIFT
        };
        studio.step(vec![key(Key::S, mods)]);
        let scene = &mut studio.scene;
        let engine = &mut scene.canvas.engine;
        let id = *engine.view().selection().nodes.first().unwrap();
        let summary = &scene.store.graph().nodes[&id];
        assert_eq!(summary.data.title, "Summary", "{}", scene.status);
        assert_eq!(summary.branch_summary.as_ref().unwrap().targets, targets);
        let mount = engine.begin_frame(&scene.store, ViewSize::new(1050., 700.));
        let plan = engine.finish_frame(&scene.store, mount, []);
        let [bracket]: &[jellyflow::SummaryBracketPaintItem] =
            plan.edge_plan.summary_brackets.as_slice()
        else {
            panic!("expected one summary bracket");
        };
        assert_eq!((bracket.parent, bracket.summary_node), (ROOT, id));
        let theme = MindmapTheme::organic_underline_dark();
        let stroke = styles::edge_style(
            &scene.palette,
            &theme,
            &scene.store,
            EdgeStyleTarget::SummaryBracket {
                summary_node: id,
                parent: ROOT,
                branch_depth: bracket.branch_depth,
                root_branch: bracket.root_branch,
                selected: false,
                hovered: false,
                emphasis: NodeEmphasis::Normal,
            },
        );
        let expected = theme.resolve_summary_style(1, Some(1));
        assert_eq!(stroke.color, Some(color(expected.stroke_color)));
        assert_eq!(stroke.width, Some(expected.stroke_width_px));
        assert!(
            plan.edge_plan
                .bracket_path(bracket)
                .unwrap()
                .commands
                .iter()
                .any(|c| matches!(c, jellyflow::PathCommand::CubicTo { .. }))
        );
        studio.undo_exactly_once(&before);
    }
}

#[test]
fn summary_rejects_gaps_and_mixed_parents_without_history() {
    let mut studio = Studio::new();
    let scene = &mut studio.scene;
    for order in [20, 30] {
        let mut card = StudyCard::excerpt(order).with_branch_parent(ROOT, i64::from(order));
        card.id = NodeId::from_u64(u64::from(order));
        card.branch_side = BranchSide::Right;
        scene.store.add_node(card).unwrap();
    }
    scene.store.clear_history();
    for pair in [[LEFT, RIGHT], [ROOT, RIGHT], [RIGHT, NodeId::from_u64(30)]] {
        let mut selection = jellyflow::Selection::default();
        selection.nodes.extend(pair);
        scene.canvas.engine.set_selection(&scene.store, selection);
        scene.add_summary();
        assert!(!scene.store.can_undo(), "{pair:?}");
    }
}

#[test]
fn connector_shortcut_changes_only_the_selected_subtree_and_undoes_once() {
    let mut studio = Studio::new();
    let point = pos2(810., 290.);
    studio.press(point);
    studio.step(vec![button(point, false)]);
    let child = studio
        .scene
        .store
        .add_node(StudyCard::excerpt(5).with_branch_parent(RIGHT, 0))
        .unwrap();
    studio.scene.set_preset(Preset::Balanced);
    studio.step(vec![]);
    for step in 0..4 {
        studio.scene.store.clear_history();
        let before = studio.scene.store.graph().clone();
        let mut release = key(Key::C, Modifiers::SHIFT);
        if let Event::Key { pressed, .. } = &mut release {
            *pressed = false;
        }
        studio.step(vec![key(Key::C, Modifiers::SHIFT), release]);
        let scene = &studio.scene;
        let nodes = &scene.store.graph().nodes;
        let style = nodes[&RIGHT].branch_connector;
        assert_eq!(nodes[&LEFT].branch_connector, None);
        assert_eq!(nodes[&child].branch_connector, None);
        let view = scene.canvas.engine.view();
        assert_eq!(
            view.structural_route(child)
                .unwrap()
                .trunk_segment
                .is_some(),
            step == 0 || step == 2
        );
        assert!(view.structural_route(LEFT).unwrap().trunk_segment.is_none());
        match step {
            0 => assert_eq!(style.unwrap().route, Some(EdgeRoute::fork_spine())),
            1 => {
                let style = style.unwrap();
                assert_eq!(style.route, Some(EdgeRoute::mindmap_branch()));
                assert_eq!(
                    style.attachment,
                    Some(jellyflow::BranchAttachment::bottom_underline(1))
                );
            }
            2 => assert_eq!(style.unwrap().route, Some(EdgeRoute::organic_trunk())),
            _ => assert_eq!(style, None),
        }
        studio.undo_exactly_once(&before);
        assert!(studio.scene.store.redo());
        studio.scene.canvas.engine.sync(&studio.scene.store);
    }
}

#[test]
fn wrap_creates_a_branch_parent_without_a_container_in_one_undo() {
    let mut studio = Studio::new();
    let s = &mut studio.scene;
    let before = s.store.graph().clone();
    let mut selection = jellyflow::Selection::default();
    selection.nodes.extend([LEFT, RIGHT]);
    s.canvas.engine.set_selection(&s.store, selection);
    s.wrap_selection();
    let parent = *s.canvas.engine.view().selection().nodes.first().unwrap();
    assert!(!before.nodes.contains_key(&parent), "{}", s.status);
    for id in [LEFT, RIGHT] {
        let n = &s.store.graph().nodes[&id];
        assert_eq!(n.branch_parent, Some(parent));
        assert!(n.container.is_none());
    }
    studio.undo_exactly_once(&before);
}
