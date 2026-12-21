use super::*;

#[test]
fn source_changes_move_only_the_surviving_relations_notes_in_one_edit() {
    for (topic, reconnect) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut studio = Studio::new();
        let scene = &mut studio.scene;
        let mut graph = scene.store.graph().clone();
        if topic {
            for id in [LEFT, RIGHT] {
                graph.nodes.get_mut(&id).unwrap().kind = "topic".into();
            }
        }
        let edge = graph.add_edge(Edge::reference(LEFT, OTHER));
        let other = graph.add_edge(Edge::reference(ROOT, OTHER));
        scene.store = StudyStore::new(graph);
        for id in [edge, other] {
            scene.apply_test_excerpt(DropIntent::AttachToEdge {
                edge: id,
                label_slot: None,
                position: CanvasPoint::default(),
                progress: 0.5,
            });
        }
        let before = scene.store.graph().clone();
        scene.store.clear_history();
        if reconnect && topic {
            scene
                .store
                .reconnect(
                    edge,
                    jellyflow::EdgeEndpoint::Source,
                    jellyflow::ConnectionEndpoint::new(RIGHT, jellyflow::EdgeAnchor::default()),
                )
                .unwrap();
        } else if reconnect {
            let batch = ChangeBatch::new(vec![GraphChange::Reconnect {
                edge,
                endpoint: jellyflow::EdgeEndpoint::Source,
                node: RIGHT,
                anchor: jellyflow::EdgeAnchor::default(),
            }]);
            assert!(matches!(
                jellyflow::GraphCommandTarget::apply_change_batch(&mut scene.store, &batch),
                ApplyOutcome::Applied(_)
            ));
        } else {
            let request = DropRequest::new(
                DropPreview::new(DropIntent::MergeInto { target: RIGHT }, Some(RIGHT), None),
                vec![LEFT],
                vec![LEFT],
                CanvasPoint::default(),
                CanvasPoint::default(),
                None,
                ChangeBatch::default(),
            );
            let size = scene.note_size();
            let outcome = commit_drop(
                &mut scene.store,
                &scene.layout_mode.policy(),
                &LayoutGeometry::default(),
                request,
                1,
                size,
                |_, _| size,
            );
            assert!(
                matches!(outcome, DropCommitOutcome::Committed { .. }),
                "{outcome:?}"
            );
        }
        let after = scene.store.graph().clone();
        assert_eq!(after.edges[&edge].source, RIGHT);
        assert_eq!(
            after.edges[&edge].data.attachments,
            before.edges[&edge].data.attachments
        );
        assert_eq!(
            after.edges[&other].data.attachments,
            before.edges[&other].data.attachments
        );
        assert_eq!(scene.store.notes(edge, 0).count(), 1);
        studio.undo_exactly_once(&before);
        assert!(studio.scene.store.redo());
        assert_eq!(studio.scene.store.graph(), &after);
    }
}

#[test]
fn extra_label_retains_slot_one_without_a_primary_label() {
    let mut studio = Studio::new();
    let scene = &mut studio.scene;
    let mut graph = scene.store.graph().clone();
    let mut edge = Edge::reference(LEFT, OTHER);
    edge.extra_labels.push(jellyflow::EdgeLabel::new("Extra"));
    let edge = graph.add_edge(edge);
    scene.store = StudyStore::new(graph);
    let intent = |label_slot| DropIntent::AttachToEdge {
        edge,
        label_slot,
        position: CanvasPoint::default(),
        progress: 0.5,
    };
    scene.apply_test_excerpt(intent(Some(1)));
    assert_eq!(scene.store.notes(edge, 1).count(), 1);
    assert_eq!(scene.store.notes(edge, 0).count(), 0);
    let size = scene.note_size();
    for missing in [0, 2] {
        let request = DropRequest::new(
            DropPreview::new(intent(Some(missing)), None, None),
            vec![],
            vec![],
            CanvasPoint::default(),
            CanvasPoint::default(),
            Some(EXCERPT.into()),
            ChangeBatch::default(),
        );
        assert!(matches!(
            commit_drop(
                &mut scene.store,
                &scene.layout_mode.policy(),
                &LayoutGeometry::default(),
                request,
                1,
                size,
                |_, _| size
            ),
            DropCommitOutcome::Rejected(_)
        ));
    }
    scene.apply_test_excerpt(intent(None));
    assert_eq!(scene.store.notes(edge, 0).next().unwrap().slot, None);
    assert_eq!(scene.store.notes(edge, 1).count(), 1);
}

#[test]
fn alt_merge_promotes_children_preserves_references_and_undoes_once() {
    let mut studio = Studio::new();
    let mut graph = studio.scene.store.graph().clone();
    let child = graph.add_node(StudyCard::excerpt(5).with_branch_parent(LEFT, 0));
    let mut link = Edge::between_nodes(LEFT, OTHER).with_kind(EdgeKind::Reference);
    link.data = "Citation".into();
    let link = graph.add_edge(link);
    studio.scene.store = StudyStore::new(graph.clone());
    studio.step(vec![]);
    studio.press(pos2(170., 290.));
    let at = pos2(810., 290.);
    studio.step(vec![Event::PointerMoved(at)]);
    let response = studio.step(vec![Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::ALT,
    }]);
    assert!(response.drop_committed(), "{:?}", response.events);
    let merged = studio.scene.store.graph();
    assert!(!merged.nodes.contains_key(&LEFT));
    assert_eq!(merged.nodes[&child].branch_parent, Some(RIGHT));
    assert!(
        merged.nodes[&RIGHT]
            .data
            .excerpt
            .contains(&graph.nodes[&LEFT].data.title)
    );
    assert_eq!(merged.edges.len(), 1);
    assert_eq!(merged.edges[&link].source, RIGHT);
    assert_eq!(merged.edges[&link].data.tag, "Citation");
    studio.undo_exactly_once(&graph);
}

#[test]
fn alt_merge_reflows_a_long_excerpt_before_committing() {
    let mut studio = Studio::new();
    let mut graph = studio.scene.store.graph().clone();
    graph.nodes.get_mut(&LEFT).unwrap().data.excerpt =
        "Another line of reading notes.\n".repeat(22);
    graph.nodes.get_mut(&RIGHT).unwrap().sizing = NodeSizing::fixed_width(140.);
    let sibling = graph.add_node(
        StudyCard::excerpt(5)
            .with_branch_parent(ROOT, 20)
            .with_branch_side(BranchSide::Right),
    );
    graph.nodes.get_mut(&sibling).unwrap().pos = CanvasPoint::new(740., 420.);
    studio.scene.store = StudyStore::new(graph.clone());
    studio.scene.canvas.reduce_motion = true;
    studio.step(vec![]);
    studio.press(pos2(170., 251.));
    let at = pos2(810., 280.);
    studio.step(vec![Event::PointerMoved(at)]);
    let response = studio.step(vec![Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::ALT,
    }]);
    assert!(response.drop_committed(), "{:?}", response.events);
    studio.step(vec![]);
    let scene = &studio.scene;
    let view = scene.canvas.engine.view();
    let merged = view.node_rect(&scene.store, RIGHT).unwrap();
    let other = view.node_rect(&scene.store, sibling).unwrap();
    assert!(merged.size.height > 300.);
    assert!(merged.bottom() < other.top(), "{merged:?} {other:?}");
    studio.undo_exactly_once(&graph);
}

#[test]
fn internal_child_drop_and_stale_external_release_are_atomic() {
    let mut studio = Studio::new();
    let initial = studio.scene.store.graph().clone();
    let at = pos2(870., 290.);
    studio.press(pos2(170., 290.));
    studio.step(vec![Event::PointerMoved(at)]);
    let response = studio.step(vec![button(at, false)]);
    assert!(response.drop_committed(), "{:?}", response.events);
    assert_eq!(
        studio.scene.store.graph().nodes[&LEFT].branch_parent,
        Some(RIGHT)
    );
    studio.undo_exactly_once(&initial);

    let mut studio = Studio::new();
    studio
        .scene
        .canvas
        .begin_external_drag(ExternalDragPayload::new(EXCERPT, "Excerpt"));
    studio.press(at);
    studio.scene.canvas.engine.command(
        &mut studio.scene.store,
        vec![jellyflow::GraphChange::MoveNodes(vec![(
            RIGHT,
            CanvasPoint::new(720., 240.),
        )])],
    );
    let changed = studio.scene.store.graph().clone();
    let response = studio.step(vec![button(at, false)]);
    assert!(response.drop_handled() && response.external_drop().is_none());
    assert!(!response.drop_committed());
    assert!(
        response
            .events
            .iter()
            .any(|event| matches!(event, CanvasEvent::MutationRejected(_)))
    );
    assert_eq!(studio.scene.store.graph(), &changed);
}

#[test]
fn external_root_bands_place_notes_outside_existing_cards() {
    for above in [true, false] {
        let mut studio = Studio::new();
        let scene = &mut studio.scene;
        let y = if above { 236. } else { 344. };
        let before = scene.store.graph().clone();
        scene.apply_test_excerpt(DropIntent::InsertSibling {
            side: None,
            parent: None,
            before_node: (!above).then_some(ROOT),
            after_node: above.then_some(ROOT),
            sibling_order: 1,
            indicator_start: CanvasPoint::new(400., y),
            indicator_end: CanvasPoint::new(540., y),
        });
        let note = scene
            .store
            .graph()
            .nodes
            .values()
            .find(|n| !before.nodes.contains_key(&n.id))
            .unwrap();
        assert!(note.hierarchy_parent().is_none());
        assert_eq!(note.pos.x, 400.);
        if above {
            assert!(note.pos.y + scene.note_size().height < 240.);
        } else {
            assert!(note.pos.y > 340.);
        }
        studio.undo_exactly_once(&before);
    }
}

#[test]
fn attach_to_label_or_wire_preserves_relation_and_undoes_once() {
    let mut scene = StudyScene::new(false);
    let before = scene.store.graph().clone();
    let relation = before.edges.values().find(|e| e.label.is_some()).unwrap();
    let card = before
        .nodes
        .values()
        .find(|n| !n.is_container && n.id != relation.source && n.id != relation.target)
        .unwrap()
        .id;
    for (slot, source) in [(Some(0), None), (None, Some(card))] {
        let intent = DropIntent::AttachToEdge {
            edge: relation.id,
            label_slot: slot,
            position: CanvasPoint::new(12., 16.),
            progress: 0.5,
        };
        let req = DropRequest::new(
            DropPreview::new(intent, None, None),
            source.into_iter().collect(),
            vec![],
            CanvasPoint::default(),
            CanvasPoint::default(),
            source.is_none().then(|| EXCERPT.into()),
            ChangeBatch::default(),
        );
        let size = scene.note_size();
        let outcome = commit_drop(
            &mut scene.store,
            &scene.layout_mode.policy(),
            &LayoutGeometry::default(),
            req,
            1,
            size,
            |_, _| size,
        );
        assert!(matches!(
            outcome,
            DropCommitOutcome::Committed {
                semantic_completed: true,
                ..
            }
        ));
        let graph = scene.store.graph();
        let attachment = &graph.edges[&relation.id].data.attachments[0];
        assert_eq!((attachment.slot, attachment.card), (slot, source));
        let mut expected = before.clone();
        expected
            .edges
            .get_mut(&relation.id)
            .unwrap()
            .data
            .attachments
            .push(attachment.clone());
        assert_eq!(graph, &expected);
        assert!(scene.store.undo());
        assert_eq!(scene.store.graph(), &before);
        assert!(!scene.store.can_undo());
    }
}

#[test]
fn dragging_an_excerpt_onto_a_measured_relation_label_attaches_it() {
    let mut studio = Studio::new();
    studio.scene = StudyScene::new(false);
    for _ in 0..6 {
        studio.step(vec![]);
    }
    let s = &mut studio.scene;
    let before = s.store.graph().clone();
    let edge = before
        .edges
        .values()
        .find(|edge| edge.label.as_deref() == Some("synthesizes"))
        .unwrap();
    let point = s
        .canvas
        .engine
        .hit_plan()
        .unwrap()
        .edge_label_bounds(edge.id)
        .unwrap()
        .center()
        .unwrap();
    let pos = pos2(point.x, point.y);
    s.canvas
        .begin_external_drag(ExternalDragPayload::new(EXCERPT, "Excerpt"));
    studio.press(pos);
    let response = studio.step(vec![button(pos, false)]);
    assert!(response.drop_committed(), "{:?}", response.events);
    let attachment = &studio.scene.store.graph().edges[&edge.id].data.attachments[0];
    assert_eq!(attachment.slot, Some(0));
    studio.undo_exactly_once(&before);
}
