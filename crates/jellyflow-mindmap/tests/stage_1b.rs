use jellyflow::*;
use jellyflow_layout::{LayoutGeometry, LayoutScratch};
use jellyflow_mindmap::*;

fn setup() -> (GraphStore, [NodeId; 3]) {
    let mut graph: Graph = Graph::new();
    let card = || Node::new("topic", CanvasPoint::new(180., 300.), ());
    let root = graph.add_node(card());
    let child = |order| {
        card()
            .with_branch_parent(root, order)
            .with_branch_side(BranchSide::Right)
    };
    let first = graph.add_node(child(10));
    let second = graph.add_node(child(20));
    let mut store = GraphStore::new(graph);
    apply_mindmap_command(
        &mut store,
        &MindmapPolicy::default(),
        &LayoutGeometry::default(),
        &mut LayoutScratch::default(),
        &MindmapCommand::TidyAllForest {
            clear_manual_offsets: false,
            rebalance_wings: false,
        },
        |_| unreachable!(),
    )
    .unwrap();
    (store, [root, first, second])
}

#[test]
fn edit_stability_tracks_the_committed_card_in_world_and_view_coordinates() {
    for mode in [
        EditAnchorMode::KeepRootFixed,
        EditAnchorMode::KeepEditedNodeFixed,
    ] {
        let (mut store, [root, edited, sibling]) = setup();
        let mut policy = MindmapPolicy::default();
        policy.edit_anchor_mode = mode;
        let mut geometry = LayoutGeometry::default();
        geometry
            .node_sizes
            .insert(edited, CanvasSize::new(256., 260.));
        let mut engine = CanvasEngine::default();
        engine.sync(&store);
        engine.set_viewport(ViewportTransform::new(CanvasPoint::new(-30., 50.), 1.75).unwrap());
        let position = |store: &GraphStore, id| store.node(id).unwrap().pos;
        let ids = [root, edited, sibling];
        let before = ids.map(|id| position(&store, id));
        let screen = engine
            .viewport()
            .screen_point_for_canvas(before[1])
            .unwrap();
        let (plan, _) = apply_mindmap_command_with_plan(
            &mut store,
            &policy,
            &geometry,
            &mut LayoutScratch::default(),
            &MindmapCommand::ReflowOnSizeChange {
                changed_nodes: vec![edited, sibling],
                anchor: None,
            },
            |_| unreachable!(),
        )
        .unwrap();
        engine.sync(&store);
        let after = ids.map(|id| position(&store, id));
        assert_eq!(plan.anchor_node, Some(edited));
        assert_eq!(plan.anchor_world_delta, after[1] - before[1]);
        assert_eq!(
            plan.displaced_nodes,
            before.iter().zip(&after).filter(|(a, b)| a != b).count()
        );
        assert!(plan.displaced_nodes > 0);
        if mode == EditAnchorMode::KeepRootFixed {
            assert_eq!(before[0], after[0]);
            assert_ne!(plan.anchor_world_delta.y, 0.);
            assert!(
                engine
                    .compensate_world_shift(plan.anchor_world_delta)
                    .redraw
            );
        } else {
            assert_eq!(after[1], before[1]);
            assert_eq!(plan.anchor_world_delta, CanvasPoint::default());
        }
        let projected = engine.viewport().screen_point_for_canvas(after[1]).unwrap();
        assert!((projected.y - screen.y).abs() < 0.01);
        assert!(!engine.needs_tick() && !engine.can_navigate_back());
    }
}

#[test]
fn explicit_anchor_wins_and_insertions_exclude_new_nodes_from_displacement() {
    let (store, [root, first, second]) = setup();
    let mut policy = MindmapPolicy::default();
    policy.edit_anchor_mode = EditAnchorMode::KeepEditedNodeFixed;
    let mut geometry = LayoutGeometry::default();
    geometry
        .node_sizes
        .insert(first, CanvasSize::new(256., 240.));
    let pending = PendingNodeSpec::new(NodeId::from_u64(100), CanvasSize::new(256., 120.));
    for (command, anchor) in [
        (
            MindmapCommand::ReflowOnSizeChange {
                changed_nodes: vec![first],
                anchor: Some(second),
            },
            second,
        ),
        (
            MindmapCommand::InsertSibling {
                anchor: first,
                position: SiblingPosition::After,
                new_node: pending.clone(),
                side: Some(BranchSide::Right),
            },
            first,
        ),
        (
            MindmapCommand::InsertChild {
                parent: root,
                new_node: pending,
                side: Some(BranchSide::Right),
            },
            root,
        ),
        (MindmapCommand::ToggleFold { node: root }, root),
    ] {
        let plan = plan_mindmap_command(
            &store,
            &policy,
            &geometry,
            &mut LayoutScratch::default(),
            &command,
        )
        .unwrap();
        assert_eq!(plan.anchor_node, Some(anchor));
        let before = store.node(anchor).unwrap().pos;
        assert_eq!(
            plan.anchor_world_delta,
            plan.preview_positions[&anchor] - before
        );
        if anchor == second {
            assert_eq!(plan.anchor_world_delta, CanvasPoint::default());
        }
        let moved = [root, first, second]
            .into_iter()
            .filter(|&id| {
                plan.preview_positions
                    .get(&id)
                    .is_some_and(|&pos| pos != store.node(id).unwrap().pos)
            })
            .count();
        assert_eq!(plan.displaced_nodes, moved);
    }
}

#[test]
fn fold_command_commits_and_undoes_as_one_edit() {
    let (mut store, [root, ..]) = setup();
    let before = store.graph().clone();
    let (plan, _) = apply_mindmap_command_with_plan(
        &mut store,
        &MindmapPolicy::default(),
        &LayoutGeometry::default(),
        &mut LayoutScratch::default(),
        &MindmapCommand::ToggleFold { node: root },
        |_| unreachable!(),
    )
    .unwrap();
    assert_eq!(plan.anchor_node, Some(root));
    assert!(store.node(root).unwrap().collapsed);
    assert!(store.undo());
    assert_eq!(store.graph(), &before);
}

#[test]
fn palette_and_skeleton_swap_independently() {
    let theme = MindmapTheme::structured_study();
    let palette = MindmapPalette::midnight_dark();
    let swapped = theme.clone().with_palette(palette.clone());
    assert_eq!(swapped.skeleton, theme.skeleton);
    assert_eq!(swapped.palette, palette);
    let skeleton = MindmapSkeleton::radial_bloom();
    let changed = swapped.with_skeleton(skeleton.clone());
    assert_eq!(changed.skeleton, skeleton);
    assert_eq!(changed.palette, palette);
}
