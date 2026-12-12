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
    let at = |point, subject| {
        evaluate_drop_zone(
            &store,
            &view,
            point,
            subject,
            &excluded,
            &excluded,
            drop,
            ModifiersState::new(false, true, false, false, false),
            1.0,
        )
    };
    let center = CanvasPoint::new(100.0, 50.0);
    let left = CanvasPoint::new(10.0, 50.0);
    let top = CanvasPoint::new(100.0, 5.0);
    assert_eq!(
        at(center, DragSubject::Node(a)).intent,
        DropIntent::MergeInto { target: parent }
    );
    assert_eq!(
        at(left, DragSubject::Node(a)).intent,
        DropIntent::AsChild {
            parent,
            side: BranchSide::Left
        }
    );
    assert!(matches!(
        at(top, DragSubject::Node(a)).intent,
        DropIntent::InsertSibling { .. }
    ));
    for point in [center, left, top] {
        assert_eq!(
            at(point, DragSubject::Nodes(&dragged)).intent,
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
