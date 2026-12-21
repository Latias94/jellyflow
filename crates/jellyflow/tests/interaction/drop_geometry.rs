use jellyflow::{
    BranchSide, CanvasPoint, CanvasProfile, CanvasRect, CanvasSize, CanvasView, ChildDropZoneMode,
    DragSubject, DropIntent, DropMergeMode, Graph, GraphStore, ModifiersState, Node,
    evaluate_drop_zone, fit_container_rect,
};
use rustc_hash::FxHashSet;

#[test]
fn external_side_badges_keep_their_screen_geometry_at_each_zoom() {
    let mut graph: Graph = Graph::new();
    let dragged = graph.add_node(Node::new("dragged", CanvasPoint::new(-700.0, 0.0), ()));
    let card = CanvasRect::new(
        CanvasPoint::new(200.0, 100.0),
        CanvasSize::new(180.0, 100.0),
    );
    let parent = graph.add_node(Node::new("parent", card.origin, ()).with_fixed_size(card.size));
    let store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    let profile = CanvasProfile::spatial_hypertext();
    assert!(!profile.gestures.carry_branch_subtree);
    let excluded = FxHashSet::default();
    let center = card.center().unwrap();

    for zoom in [0.25, 2.0] {
        let at = |point, subject| {
            evaluate_drop_zone(
                &store,
                &view,
                point,
                subject,
                &excluded,
                &excluded,
                profile.drop,
                ModifiersState::default(),
                zoom,
            )
        };
        for subject in [DragSubject::Node(dragged), DragSubject::External("excerpt")] {
            assert!(matches!(
                at(center, subject).intent,
                DropIntent::Canvas { .. }
            ));
            for (edge, offset, side) in [
                (card.left(), -1.0, BranchSide::Left),
                (card.right(), 1.0, BranchSide::Right),
            ] {
                let between = CanvasPoint::new(edge + offset * 5.0 / zoom, center.y);
                assert!(matches!(
                    at(between, subject).intent,
                    DropIntent::Canvas { .. }
                ));

                let hit = CanvasPoint::new(edge + offset * 54.0 / zoom, center.y);
                let preview = at(hit, subject);
                assert_eq!(preview.intent, DropIntent::AsChild { parent, side });
                let badge = preview.badge_rect.unwrap();
                assert_eq!(badge.center(), Some(hit));
                assert_eq!(badge.size.width * zoom, 88.0);
                assert_eq!(badge.size.height * zoom, 32.0);
            }
        }
    }
}

#[test]
fn drop_subject_size_is_independent_of_branch_exclusions() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(Node::new("a", CanvasPoint::new(-400.0, 0.0), ()));
    let b = graph.add_node(Node::new("b", CanvasPoint::new(-400.0, 200.0), ()));
    let parent = graph.add_node(
        Node::new("parent", CanvasPoint::default(), ())
            .with_fixed_size(CanvasSize::new(200.0, 100.0)),
    );
    let store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    let excluded = [a, b].into_iter().collect();
    let dragged = [a, b];
    let mut drop = CanvasProfile::spatial_hypertext().drop;
    drop.merge_mode = DropMergeMode::AltOnly;
    drop.child_zone = ChildDropZoneMode::BodyEdgeRatio(0.36);
    drop.enable_sibling_reorder = true;
    let at = |point, subject, alt| {
        evaluate_drop_zone(
            &store,
            &view,
            point,
            subject,
            &excluded,
            &excluded,
            drop,
            ModifiersState::new(false, alt, false, false, false),
            1.0,
        )
    };
    let center = CanvasPoint::new(100.0, 50.0);
    let left = CanvasPoint::new(10.0, 50.0);
    let top = CanvasPoint::new(100.0, 5.0);
    // Holding Alt under AltOnly resolves to MergeInto anywhere on the target card body.
    for point in [center, left, top] {
        assert_eq!(
            at(point, DragSubject::Node(a), true).intent,
            DropIntent::MergeInto { target: parent }
        );
    }
    // Without Alt, normal sibling and child body zones apply.
    assert_eq!(
        at(left, DragSubject::Node(a), false).intent,
        DropIntent::AsChild {
            parent,
            side: BranchSide::Left
        }
    );
    assert!(matches!(
        at(top, DragSubject::Node(a), false).intent,
        DropIntent::InsertSibling { .. }
    ));
    for (point, alt) in [(center, true), (left, false), (top, false)] {
        assert_eq!(
            at(point, DragSubject::Nodes(&dragged), alt).intent,
            DropIntent::Canvas { pos: point }
        );
    }
}

#[test]
fn explicit_container_wins_over_a_higher_overlapping_frame() {
    let mut graph: Graph = Graph::new();
    let bounds = CanvasRect::new(CanvasPoint::default(), CanvasSize::new(300.0, 200.0));
    let owner = graph.add_node(Node::container_frame("owner", bounds, ()));
    let mut overlap = Node::container_frame("overlap", bounds, ());
    overlap.z_index = 5;
    let overlap = graph.add_node(overlap);
    let member =
        graph.add_node(Node::new("member", CanvasPoint::new(40.0, 60.0), ()).with_container(owner));
    let store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    let policy = CanvasProfile::spatial_hypertext().drop;
    let excluded = [member].into_iter().collect();
    let at = |subject, container_exclusions| {
        evaluate_drop_zone(
            &store,
            &view,
            CanvasPoint::new(250.0, 150.0),
            subject,
            &excluded,
            container_exclusions,
            policy,
            ModifiersState::default(),
            1.0,
        )
    };
    assert_eq!(
        at(DragSubject::Node(member), &excluded).intent,
        DropIntent::InsideContainer { container: owner }
    );
    assert_eq!(
        at(DragSubject::External("excerpt"), &excluded).intent,
        DropIntent::InsideContainer { container: overlap }
    );
}

#[test]
fn fitted_inner_rect_can_expand_its_parent_with_asymmetric_padding() {
    let members = CanvasRect::new(CanvasPoint::new(-50.0, -20.0), CanvasSize::new(40.0, 30.0));
    let inner = fit_container_rect(None, members, [16.0, 32.0, 8.0, 8.0]).unwrap();
    assert_eq!(
        inner,
        CanvasRect::new(CanvasPoint::new(-66.0, -52.0), CanvasSize::new(64.0, 70.0))
    );

    let parent = CanvasRect::new(
        CanvasPoint::new(-25.0, -30.0),
        CanvasSize::new(100.0, 100.0),
    );
    let fitted = fit_container_rect(Some(parent), inner, [8.0; 4]).unwrap();
    assert_eq!(
        fitted,
        CanvasRect::new(
            CanvasPoint::new(-74.0, -60.0),
            CanvasSize::new(149.0, 130.0)
        )
    );
    assert_eq!(fit_container_rect(Some(parent), inner, [f32::NAN; 4]), None);
}

#[test]
fn external_side_badges_arm_on_card_bridge_gap_and_yield_to_alt_merge() {
    let mut graph: Graph = Graph::new();
    let dragged = graph.add_node(Node::new("dragged", CanvasPoint::new(-500.0, 0.0), ()));
    let card = CanvasRect::new(
        CanvasPoint::new(200.0, 100.0),
        CanvasSize::new(180.0, 100.0),
    );
    let parent = graph.add_node(Node::new("parent", card.origin, ()).with_fixed_size(card.size));
    let store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    let mut policy = CanvasProfile::spatial_hypertext().drop;
    policy.merge_mode = DropMergeMode::AltOnly;
    let excluded = [dragged].into_iter().collect();
    let center = card.center().unwrap();
    let eval = |pos, alt| {
        evaluate_drop_zone(
            &store,
            &view,
            pos,
            DragSubject::Node(dragged),
            &excluded,
            &excluded,
            policy,
            ModifiersState::new(false, alt, false, false, false),
            1.0,
        )
    };

    // Hovering the card body without Alt keeps spatial Canvas placement while arming both badges.
    let body = eval(center, false);
    assert!(matches!(body.intent, DropIntent::Canvas { .. }));
    assert!(body.badge_rect.is_none());
    let armed: Vec<_> = body.side_badges_iter().collect();
    assert_eq!(armed.len(), 2);
    assert!(
        armed
            .iter()
            .all(|badge| badge.parent == parent && !badge.active)
    );

    // Crossing the 10px gap toward the right badge keeps badges armed without committing AsChild.
    let gap = eval(CanvasPoint::new(card.right() + 5.0, center.y), false);
    assert!(matches!(gap.intent, DropIntent::Canvas { .. }));
    assert_eq!(gap.side_badges, body.side_badges);

    // Entering the right badge activates AsChild and marks only the right badge active.
    let hit = eval(CanvasPoint::new(card.right() + 54.0, center.y), false);
    assert_eq!(
        hit.intent,
        DropIntent::AsChild {
            parent,
            side: BranchSide::Right
        }
    );
    assert!(hit.badge_rect.is_some());
    let badges: Vec<_> = hit.side_badges_iter().collect();
    assert_eq!(badges.len(), 2);
    assert!(!badges[0].active && badges[0].side == BranchSide::Left);
    assert!(badges[1].active && badges[1].side == BranchSide::Right);

    // Holding Alt over any part of the card switches cleanly to MergeInto with no armed badges.
    let merged = eval(CanvasPoint::new(card.left() + 12.0, center.y), true);
    assert_eq!(merged.intent, DropIntent::MergeInto { target: parent });
    assert_eq!(merged.side_badges_iter().count(), 0);
}
