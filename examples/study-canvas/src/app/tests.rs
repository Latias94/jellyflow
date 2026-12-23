use super::*;
use crate::model::apply_geometry_changes;
use jellyflow::{BranchSide, CanvasSize, CommitError, DropCommitOutcome, DropRequest, ViewEdgeId};
use jellyflow::{
    CanvasEffects, CanvasEngine, CanvasInput, ChangeBatch, DropPreview, Edge, EdgeAnchor,
    EdgeMarkerKind, GraphCommandTarget, HandlePosition, InputContext, ModifiersState,
    PointerButton, PointerSample, Port, PortDirection, Selection, SelectionMode, ViewPoint,
    ViewSize,
};

#[test]
fn search_matches_title_excerpt_note_and_tags() {
    let mut graph = Graph::new();
    let card = graph.add_node(Node::new(
        "study.card",
        CanvasPoint::default(),
        StudyCard::excerpt_card(
            "Reading Strategy",
            "Spaced repetition",
            "Keep a synthesis note",
            "p. 1",
            "passage-1",
            AccentColor::Indigo,
            &["Recall"],
        ),
    ));
    graph.add_node(Node::new(
        "study.card",
        CanvasPoint::default(),
        StudyCard::topic("Another topic", "", AccentColor::Teal),
    ));

    for query in [
        " READING ",
        "repetition",
        "synthesis",
        "#recall",
        "reading recall",
    ] {
        assert_eq!(search::search_cards(&graph, query), vec![card], "{query}");
    }
    assert!(search::search_cards(&graph, "reading missing").is_empty());
    assert!(search::search_cards(&graph, "  ").is_empty());
}

#[test]
fn rename_and_card_flags_are_undoable_without_changing_other_cards() {
    let mut seed = build_initial_study_workspace();
    let card = seed.root_id;
    let other = seed.layout_chapter_id;
    let previous_title = seed.store.graph().nodes[&card].data.title.clone();
    let note = seed.store.graph().nodes[&card].data.note.clone();
    let layout = StudyLayout::new(card);
    assert!(
        drafts::edit_card(
            &mut seed.store,
            card,
            Some("   "),
            Some(&note),
            &layout,
            estimated_size
        )
        .unwrap()
        .is_none()
    );
    assert!(!seed.store.document().can_undo());

    assert!(
        drafts::edit_card(
            &mut seed.store,
            card,
            Some("  Close reading  "),
            Some(&note),
            &layout,
            estimated_size
        )
        .unwrap()
        .is_some()
    );
    seed.store
        .document_mut()
        .set_nodes_muted([card], true)
        .unwrap();
    seed.store
        .document_mut()
        .set_nodes_locked([card], true)
        .unwrap();
    let graph = seed.store.graph();
    assert_eq!(graph.nodes[&card].data.title, "Close reading");
    assert!(graph.nodes[&card].muted);
    assert!(graph.nodes[&card].locked);
    assert_eq!(graph.nodes[&card].draggable, None);
    assert!(!graph.nodes[&other].muted);
    assert!(!graph.nodes[&other].locked);

    assert!(seed.store.undo());
    assert!(seed.store.graph().nodes[&card].muted);
    assert!(!seed.store.graph().nodes[&card].locked);
    assert!(seed.store.undo());
    assert!(!seed.store.graph().nodes[&card].muted);
    assert!(seed.store.undo());
    assert_eq!(seed.store.graph().nodes[&card].data.title, previous_title);
    assert!(!seed.store.document().can_undo());
}

#[test]
fn splicing_a_branch_preserves_order_and_rewires_in_one_undo() {
    let mut seed = build_initial_study_workspace();
    let original = seed.store.graph().clone();
    let child = &original.nodes[&seed.layout_chapter_id];
    let middle = seed
        .store
        .document_mut()
        .transaction(|tx| {
            chrome::insert_topic_on_link(
                tx,
                ViewEdgeId::Structural(child.id),
                CanvasPoint::default(),
            )
        })
        .unwrap()
        .0;
    let graph = seed.store.graph();
    assert_eq!(graph.nodes[&middle].branch_parent, child.branch_parent);
    assert_eq!(graph.nodes[&middle].sibling_order, child.sibling_order);
    assert_eq!(graph.nodes[&middle].branch_side, child.branch_side);
    assert_eq!(graph.nodes[&child.id].branch_parent, Some(middle));
    assert_eq!(graph.edges, original.edges);
    assert!(seed.store.undo());
    assert_eq!(seed.store.graph().nodes, original.nodes);
    assert_eq!(seed.store.graph().edges, original.edges);
    assert!(!seed.store.document().can_undo());
}

fn card(title: &str, x: f32, y: f32) -> Node<StudyCard> {
    Node::new(
        "study.card",
        CanvasPoint::new(x, y),
        StudyCard::topic(title, "", AccentColor::Indigo),
    )
    .with_sizing(jellyflow::NodeSizing::fixed(120.0, 80.0))
}

#[test]
fn study_store_forwards_instance_and_clipboard_commands() {
    use jellyflow::{GraphSource, PasteOutcome};
    let mut graph = Graph::new();
    let id = graph.add_node(card("Source", 0., 0.));
    let ported = graph.add_node(card("Ported", 0., 200.));
    graph.add_port(Port::new(ported, "out", PortDirection::Out));
    let mut store = StudyStore::new(graph);
    assert!(store.instance_id().is_some());
    assert_eq!(store.instance_id(), store.document().instance_id());
    assert_eq!(store.document_key(), store.document().document_key());
    assert_eq!(
        store.index_capabilities(),
        store.document().index_capabilities()
    );
    let mut owners = Vec::new();
    store.for_each_port(&mut |port| owners.push(port.node));
    assert_eq!(owners, [ported]);
    assert!(!store.has_graph_clipboard());
    assert!(store.copy_selection(&[id]));
    assert!(store.has_graph_clipboard());
    let offset = CanvasPoint::new(150., 0.);
    let PasteOutcome::Inserted { nodes, .. } = store.paste_clipboard(offset) else {
        panic!("expected a pasted card");
    };
    assert!(store.paste_is_insert_only());
    assert!(!store.pasted_nodes_have_ports(&nodes));
    let pasted = nodes[0];
    let batch = ChangeBatch::new(vec![GraphChange::Delete {
        nodes,
        edges: vec![],
    }]);
    assert!(matches!(
        store.cut_selection(&batch),
        ApplyOutcome::Applied(_)
    ));
    assert!(!store.graph().nodes.contains_key(&pasted));
    assert!(store.has_graph_clipboard());
    let PasteOutcome::Inserted { nodes, .. } = store.duplicate_selection_outcome(&[id], offset)
    else {
        panic!("expected a duplicate");
    };
    assert_eq!(store.graph().nodes[&nodes[0]].data.title, "Source");
    assert!(store.copy_selection(&[ported]));
    let PasteOutcome::Inserted { nodes, .. } = store.paste_clipboard(offset) else {
        panic!("expected a pasted ported card");
    };
    assert!(store.pasted_nodes_have_ports(&nodes));
}

#[test]
fn reader_return_restores_authored_edge_and_structural_branch() {
    let mut graph = Graph::new();
    let root = graph.add_node(card("Root", 30., 100.));
    let child = graph.add_node(card("Child", 260., 100.).with_branch_parent(root, 0));
    let target = graph.add_node(card("Excerpt", 1100., 100.));
    let edge = graph.add_edge(Edge::reference(child, target));
    let store = StudyStore::new(graph);
    let mut engine = CanvasEngine::new(jellyflow::CanvasProfile::mindmap_derived());
    let mut previous = Selection::default();
    previous.edges.insert(edge);
    previous.structural_branches.insert(child);
    engine.set_selection(&store, previous.clone());
    assert_eq!(engine.view().selection(), &previous);
    let plan = engine
        .plan_reveal(
            &store,
            jellyflow::RevealTarget::Node(target),
            ViewSize::new(600., 400.),
            RevealOptions::default().with_restore_selection(true),
        )
        .unwrap();
    engine.apply_reveal(&store, &plan, None);
    let state = ReaderState {
        activated_node: Some(target),
        ..Default::default()
    };
    engine.select_node(&store, Some(target));
    let before = engine.view().selection().clone();
    engine.restore_reveal(&store, &plan.restore, None);
    assert_eq!(
        state.restore_visible_selection(&mut engine, &store, before.clone()),
        None
    );
    assert_eq!(engine.view().selection(), &previous);
    engine.set_focus_root(&store, Some(root));
    state.restore_visible_selection(&mut engine, &store, before);
    assert!(engine.view().selection().edges.is_empty());
}

fn estimated_size(node: &Node<StudyCard>) -> CanvasSize {
    node.sizing.resolve(None, CanvasSize::new(256.0, 160.0))
}

fn drag_with_study_handler(
    engine: &mut CanvasEngine,
    store: &mut StudyStore,
    layout: &StudyLayout,
    start: ViewPoint,
    end: ViewPoint,
    alt: bool,
) -> CanvasEffects {
    let size = ViewSize::new(960.0, 700.0);
    let sample = |point, time, alt| {
        PointerSample::new(
            point,
            PointerButton::Left,
            ModifiersState::new(false, alt, false, false, false),
            size,
            time,
            1,
        )
    };
    let context = InputContext::default();
    let frame = engine.begin_frame(store, size);
    engine.finish_frame(store, frame, []);
    engine.dispatch(
        store,
        CanvasInput::PointerDown(sample(start, 0.0, false)),
        context,
    );
    engine.dispatch(
        store,
        CanvasInput::PointerMove(sample(end, 0.1, alt)),
        context,
    );
    engine.dispatch_with_drop_handler(
        store,
        CanvasInput::PointerUp(sample(end, 0.2, alt)),
        context,
        |source, _view, request| source.handle_drop(request, layout, None, estimated_size),
    )
}

#[test]
fn clusters_escape_cancels_drag_before_returning() {
    let mut graph = Graph::new();
    let node = graph.add_node(card("Drag", 900., 120.));
    let mut store = StudyStore::new(graph);
    let profile = CanvasMode::Mindmap.profile(&StudyPreset::study_cards().theme);
    crate::workspaces::assert_drag_before_return(&mut store, profile, node, false);
    assert!(!store.document().can_undo());
    assert!(!crate::workspaces::can_restore(false, true, || false));
    assert!(!crate::workspaces::can_restore(true, true, || false));
}

#[test]
fn outline_activation_targets_only_the_clicked_row_and_restores_selection() {
    use jellyflow::{KeySample, LogicalKey, RevealTarget};
    use jellyflow_mindmap::{FocusScope, MindmapKeyIntent, resolve_mindmap_key};
    let mut graph = Graph::new();
    let a = graph.add_node(card("A", 80., 120.));
    let b = graph.add_node(card("B", 900., 120.));
    let mut store = StudyStore::new(graph);
    let mut engine =
        CanvasEngine::new(CanvasMode::Mindmap.profile(&StudyPreset::study_cards().theme));
    engine.select_node(&store, Some(a));
    let active = Some(b);
    let plan = engine
        .plan_reveal(
            &store,
            RevealTarget::Node(b),
            ViewSize::new(600., 400.),
            RevealOptions::default().with_restore_selection(true),
        )
        .unwrap();
    engine.apply_reveal(&store, &plan, None);
    assert_eq!(engine.view().selection().nodes, [a].into());
    let state = ReaderState {
        activated_node: Some(b),
        previous_active_node: Some(a),
        ..Default::default()
    };
    engine.select_node(&store, active);
    assert_eq!(active, Some(b));
    let screen = ViewSize::new(600., 400.);
    let mount = engine.begin_frame(&store, screen);
    engine.finish_frame(&store, mount, []);
    let at = engine
        .viewport()
        .screen_point_for_canvas(
            engine
                .view()
                .node_rect(&store, b)
                .unwrap()
                .center()
                .unwrap(),
        )
        .unwrap();
    let sample = PointerSample::new(at, PointerButton::Left, Default::default(), screen, 0., 1);
    let mut text = InputContext::default();
    text.over_selectable_text = true;
    assert_eq!(
        engine
            .dispatch(&mut store, CanvasInput::PointerMove(sample), text)
            .cursor,
        Some(jellyflow::CursorHint::Text)
    );
    let press = engine.dispatch(&mut store, CanvasInput::PointerDown(sample), text);
    assert!(!press.consumed && !press.suppress_text_selection);
    assert!(!engine.has_active_gesture());
    let selection = engine.view().selection();
    assert_eq!(selection.nodes, [b].into());
    assert_eq!(outline_target(Some(a), selection), None);
    for (key, intent) in [
        (LogicalKey::F2, MindmapKeyIntent::Edit),
        (LogicalKey::Delete, MindmapKeyIntent::Delete),
    ] {
        assert_eq!(
            resolve_mindmap_key(
                FocusScope::OutlineRow,
                KeySample::new(key, Default::default())
            ),
            Some(intent)
        );
        assert_eq!(outline_target(active, selection), Some(b));
    }
    let replaced = StudyStore::new(store.graph().clone());
    assert!(plan.restore.pruned_previous_selection(&replaced).is_none());
    assert_eq!(
        plan.restore
            .pruned_previous_selection(&store)
            .unwrap()
            .nodes,
        [a].into()
    );
    let before = selection.clone();
    engine.restore_reveal(&store, &plan.restore, None);
    assert_eq!(
        state.restore_visible_selection(&mut engine, &store, before),
        Some(a)
    );
    assert_eq!(engine.view().selection().nodes, [a].into());
    engine.select_node(&store, Some(b));
    let mut context = InputContext::default();
    context.has_keyboard_focus = true;
    engine.dispatch(
        &mut store,
        CanvasInput::Key(KeySample::new(LogicalKey::Delete, Default::default())),
        context,
    );
    assert!(store.card(a).is_ok());
    assert!(store.card(b).is_err());
    let before = engine.view().selection().clone();
    engine.restore_reveal(&store, &plan.restore, None);
    assert_eq!(
        state.restore_visible_selection(&mut engine, &store, before),
        None
    );
}

#[test]
fn temporary_reveal_reflows_and_reframes_then_restores_fold_compaction() {
    let mut graph = Graph::new();
    let root = graph.add_node(card("Root", 100., 400.));
    let branch = graph.add_node(card("Branch", 0., 0.).with_branch_parent(root, 0));
    let sibling = graph.add_node(card("Sibling", 0., 0.).with_branch_parent(root, 1));
    let neighbor = graph.add_node(card("Neighbor", 0., 0.).with_branch_parent(sibling, 0));
    let mut target = branch;
    for i in 0..5 {
        target = graph.add_node(card("Leaf", 0., 0.).with_branch_parent(branch, i));
    }
    let mut layout = StudyLayout::new(root);
    layout.mode = ActiveLayout::Right;
    let changes = layout.layout_changes(&graph, None, None).unwrap();
    apply_geometry_changes(&mut graph, changes);
    let store = StudyStore::new(graph);
    let mut engine = CanvasEngine::new(CanvasMode::Mindmap.profile(&layout.preset.theme));
    let size = ViewSize::new(460., 330.);
    let check_bounds = |engine: &CanvasEngine| {
        let visible: Vec<_> = store
            .graph()
            .nodes
            .keys()
            .copied()
            .filter(|&id| engine.view().is_node_effectively_visible(id))
            .map(|id| engine.view().node_rect(&store, id).unwrap())
            .collect();
        for (i, rect) in visible.iter().enumerate() {
            for other in &visible[..i] {
                assert!(!rect.intersects(*other), "{rect:?} overlaps {other:?}");
            }
        }
    };
    assert!(engine.set_view_collapsed(&store, branch, Some(true)));
    let policy = layout.mode.policy();
    let mut scratch = LayoutScratch::default();
    let frame = engine.begin_frame(&store, size);
    engine.finish_frame(&store, frame, []);
    assert!(sync_fold_compaction(&store, &mut engine, &policy, &mut scratch, false).unwrap());
    let compact = engine.view().view_layout_overrides().clone();
    assert!(!compact.is_empty());
    assert_ne!(compact[&root][&sibling], store.card(sibling).unwrap().pos);
    let options = RevealOptions::default().with_allow_exit_focus_root(true);
    let initial = engine
        .plan_reveal(
            &store,
            jellyflow::RevealTarget::Node(sibling),
            size,
            options,
        )
        .unwrap();
    engine.apply_reveal(&store, &initial, None);
    let before = engine.viewport();
    check_bounds(&engine);
    let (plan, _) = jellyflow_mindmap::reveal_node_compacted(
        &store,
        &mut engine,
        &policy,
        &mut scratch,
        target,
        options,
        None,
    )
    .unwrap()
    .unwrap();
    assert_eq!(plan.unfolded_ancestors, [branch]);
    let rect = |id| engine.view().node_rect(&store, id).unwrap();
    assert!(!rect(neighbor).intersects(rect(target)));
    assert!(!engine.view().is_collapsed(branch));
    assert!(engine.view().is_node_effectively_visible(target));
    assert!(engine.view().view_layout_overrides().is_empty());
    check_bounds(&engine);
    let safe = engine
        .safe_viewport_rect(size)
        .to_canvas_rect(engine.viewport())
        .unwrap();
    assert!(safe.contains_rect(engine.view().node_rect(&store, target).unwrap()));
    let mut returns = RevealReturnStack::new();
    returns.push(plan.restore, ());
    pop_reveal_return_compacted(
        &mut returns,
        &store,
        &mut engine,
        &policy,
        &mut scratch,
        CompactionOptions::new(false),
        None,
    )
    .unwrap()
    .unwrap();
    assert!(engine.view().is_collapsed(branch));
    assert!(!engine.view().is_node_effectively_visible(target));
    assert_eq!(engine.view().view_layout_overrides(), &compact);
    assert_eq!(engine.viewport(), before);
    check_bounds(&engine);
    assert!(!store.document().can_undo());
}

#[test]
fn engine_merge_keeps_multiple_titles_text_provenance_and_reference_edges() {
    let mut graph = Graph::new();
    let mut target_card = card("Target", 500.0, 120.0);
    target_card.data = StudyCard::excerpt_card(
        "Target",
        "Initial quote",
        "Prior study",
        "p. 1",
        "passage-1",
        AccentColor::Indigo,
        &["Recall"],
    );
    let target = graph.add_node(target_card);
    let title_only = graph.add_node(card("Title with no note", 80.0, 100.0));
    let mut excerpt = card("Second excerpt", 85.0, 280.0);
    excerpt.data = StudyCard::excerpt_card(
        "Second excerpt",
        "Source quote",
        "Source note",
        "p. 2",
        "passage-1",
        AccentColor::Teal,
        &["Recall", "Synthesis"],
    );
    let excerpt = graph.add_node(excerpt);
    let child = graph.add_node(card("Child", 270.0, 288.0).with_branch_parent(title_only, 10));
    let other = graph.add_node(card("Other", 748.0, 324.0));
    let port = graph.add_port(Port::new(title_only, "reference", PortDirection::Out));
    let mut outgoing = Edge::reference(title_only, other);
    outgoing.label = Some("supports".into());
    outgoing.source_anchor = EdgeAnchor::Port(port);
    outgoing.target_anchor = EdgeAnchor::side(HandlePosition::Bottom);
    outgoing.route = EdgeRoute::polyline();
    outgoing.waypoints = vec![CanvasPoint::new(400.0, 345.0)];
    outgoing.target_marker = EdgeMarkerKind::Diamond;
    let outgoing = graph.add_edge(outgoing);
    let incoming = graph.add_edge(Edge::reference(other, excerpt));
    let between = graph.add_edge(Edge::reference(excerpt, title_only));
    let unchanged = graph.add_edge(Edge::reference(other, target));

    let original = graph.clone();
    let mut store = StudyStore::new(graph);
    let layout = StudyLayout::new(target);
    let mut engine =
        CanvasEngine::new(CanvasMode::Mindmap.profile(&StudyPreset::study_cards().theme));
    let mut selection = Selection::default();
    selection.select_node(title_only, SelectionMode::Replace);
    selection.select_node(excerpt, SelectionMode::Add);
    engine.set_selection(&store, selection);
    let effects = drag_with_study_handler(
        &mut engine,
        &mut store,
        &layout,
        ViewPoint::new(138.0, 138.0),
        ViewPoint::new(560.0, 160.0),
        true,
    );
    assert!(matches!(
        effects.last_apply_outcome(),
        Some(ApplyOutcome::Applied(_))
    ));
    assert_eq!(effects.events.iter().filter(|event| matches!(event, CanvasEvent::DropCommitted { preview, drag_roots, .. }
        if matches!(preview.intent, DropIntent::MergeInto { target: id } if id == target)
            && drag_roots.len() == 2 && drag_roots.contains(&title_only) && drag_roots.contains(&excerpt))).count(), 1);

    let merged = store.graph().clone();
    let target_data = &merged.nodes[&target].data;
    assert_eq!(target_data.title, "Target");
    for content in [
        "Prior study",
        "Title with no note",
        "Second excerpt: Source note",
    ] {
        assert!(target_data.note.contains(content), "{content}");
    }
    assert!(target_data.excerpt.contains("Initial quote"));
    assert!(target_data.excerpt.contains("Source quote"));
    assert_eq!(target_data.tags, ["Recall", "Synthesis"]);
    assert_eq!(
        target_data
            .sources
            .iter()
            .map(|source| source.citation.as_str())
            .collect::<Vec<_>>(),
        ["p. 1", "p. 2"]
    );
    assert_eq!(merged.nodes.len(), original.nodes.len() - 2);
    assert!(!merged.nodes.contains_key(&title_only));
    assert!(!merged.nodes.contains_key(&excerpt));
    assert_eq!(merged.nodes[&child].branch_parent, Some(target));
    assert_eq!(merged.edges.len(), original.edges.len());
    assert!(
        merged
            .edges
            .values()
            .all(|edge| edge.kind == EdgeKind::Reference)
    );
    assert_eq!(merged.ports[&port].node, target);
    for (edge, source, destination) in [
        (outgoing, target, other),
        (incoming, other, target),
        (between, target, target),
        (unchanged, other, target),
    ] {
        let mut expected = original.edges[&edge].clone();
        expected.source = source;
        expected.target = destination;
        assert_eq!(merged.edges[&edge], expected);
    }
    assert!(store.undo() && !store.document().can_undo());
    assert_eq!(store.graph(), &original);
    assert!(store.redo());
    assert_eq!(store.graph(), &merged);
}

#[test]
fn merge_rejects_invalid_targets_and_entire_source_sets() {
    let mut graph = Graph::new();
    let target = graph.add_node(card("Target", 500.0, 120.0));
    let source = graph.add_node(card("Source", 80.0, 100.0));
    let descendant = graph.add_node(card("Descendant", 80.0, 250.0).with_branch_parent(source, 10));
    let mut frame = card("Frame", 500.0, 370.0);
    frame.is_container = true;
    let frame = graph.add_node(frame);
    let mut protected = card("Protected", 250.0, 130.0);
    protected.deletable = Some(false);
    let protected = graph.add_node(protected);
    let mut locked = card("Locked", 250.0, 300.0);
    locked.locked = true;
    let locked = graph.add_node(locked);
    let missing = NodeId::new();
    let original = graph.clone();
    let mut store = StudyStore::new(graph);
    let layout = StudyLayout::new(target);
    let revisions = store.document().revisions();

    for (destination, dragged) in [
        (missing, vec![source]),
        (frame, vec![source]),
        (target, vec![]),
        (target, vec![source, source]),
        (target, vec![source, target]),
        (target, vec![source, missing]),
        (target, vec![source, frame]),
        (target, vec![source, protected]),
        (target, vec![source, locked]),
        (descendant, vec![source]),
    ] {
        let request = DropRequest::new(
            DropPreview::new(
                DropIntent::MergeInto {
                    target: destination,
                },
                Some(destination),
                None,
            ),
            dragged.clone(),
            dragged,
            CanvasPoint::default(),
            CanvasPoint::default(),
            None,
            ChangeBatch::default(),
        );
        assert!(matches!(
            store.handle_drop(request, &layout, None, estimated_size),
            DropCommitOutcome::Rejected(_)
        ));
        assert_eq!(store.graph(), &original);
        assert_eq!(store.document().revisions(), revisions);
        assert!(!store.document().can_undo());
    }
}

#[test]
fn engine_rejected_merge_leaves_no_commit_or_undo_step() {
    let mut graph = Graph::new();
    let target = graph.add_node(card("Target", 500.0, 120.0));
    let mut source = card("Protected", 80.0, 100.0);
    source.deletable = Some(false);
    let source = graph.add_node(source);
    let original = graph.clone();
    let mut store = StudyStore::new(graph);
    let mut engine =
        CanvasEngine::new(CanvasMode::Mindmap.profile(&StudyPreset::study_cards().theme));
    let effects = drag_with_study_handler(
        &mut engine,
        &mut store,
        &StudyLayout::new(target),
        ViewPoint::new(140.0, 140.0),
        ViewPoint::new(560.0, 160.0),
        true,
    );
    assert!(
        matches!(effects.last_apply_outcome(), Some(ApplyOutcome::Rejected(CommitError::NotDeletable(id))) if *id == source)
    );
    assert!(
        effects
            .events
            .iter()
            .all(|event| !matches!(event, CanvasEvent::DropCommitted { .. }))
    );
    assert_eq!(store.graph(), &original);
    assert!(!store.document().can_undo());
}

#[test]
fn engine_reparent_reflows_and_fits_a_frame_with_its_structural_edges_in_one_undo() {
    let mut graph = Graph::new();
    let mut frame_node = card("Frame", 365.0, 50.0);
    frame_node.is_container = true;
    frame_node.z_index = -10;
    frame_node.sizing = jellyflow::NodeSizing::fixed(230.0, 185.0);
    let frame = graph.add_node(frame_node);
    let mut target_node = card("New parent", 405.0, 115.0);
    target_node.container = Some(frame);
    let parent = graph.add_node(target_node);
    let old_parent = graph.add_node(card("Old parent", 70.0, 382.0));
    let mut moved_node = card("Child", 80.0, 102.0).with_branch_parent(old_parent, 10);
    moved_node.expand_container = true;
    let moved = graph.add_node(moved_node);

    let reference = graph.add_edge(Edge::reference(moved, old_parent));
    let original = graph.clone();
    let mut store = StudyStore::new(graph);
    let mut engine =
        CanvasEngine::new(CanvasMode::Mindmap.profile(&StudyPreset::study_cards().theme));
    let effects = drag_with_study_handler(
        &mut engine,
        &mut store,
        &StudyLayout::new(parent),
        ViewPoint::new(140.0, 140.0),
        ViewPoint::new(515.0, 155.0),
        false,
    );
    assert!(matches!(
        effects.last_apply_outcome(),
        Some(ApplyOutcome::Applied(_))
    ));
    assert_eq!(
        effects
            .events
            .iter()
            .filter(
                |event| matches!(event, CanvasEvent::DropCommitted { preview, .. }
        if matches!(preview.intent, DropIntent::AsChild { parent: id, .. } if id == parent))
            )
            .count(),
        1
    );

    let dropped = store.graph().clone();
    let child = &dropped.nodes[&moved];
    assert_eq!(child.branch_parent, Some(parent));
    assert_eq!(child.container, Some(frame));
    assert_eq!(dropped.nodes[&parent].pos, original.nodes[&parent].pos);
    assert!(child.pos.x > dropped.nodes[&parent].pos.x + 120.0);
    let bounds = dropped.nodes[&frame].rect_with_fallback(None, CanvasSize::default());
    assert!(bounds.contains_point(CanvasPoint::new(child.pos.x + 120.0, child.pos.y + 80.0)));
    assert_ne!(dropped.nodes[&frame].sizing, original.nodes[&frame].sizing);
    assert_eq!(dropped.edges.len(), 1);
    let mount = engine.begin_frame(&store, ViewSize::new(960., 700.));
    engine.finish_frame(&store, mount, []);
    assert!(engine.view().structural_route(moved).is_some());
    assert_eq!(dropped.edges[&reference], original.edges[&reference]);
    assert!(store.undo() && !store.document().can_undo());
    assert_eq!(store.graph(), &original);
    assert!(store.redo());
    assert_eq!(store.graph(), &dropped);
}

#[test]
fn insert_sibling_resolves_adjacent_order_collisions() {
    let mut graph = StudyGraph::new();
    let parent = graph.add_node(Node::new(
        "study.card",
        CanvasPoint::default(),
        StudyCard::topic("Root", "", AccentColor::Indigo),
    ));
    let mut a = Node::new(
        "study.card",
        CanvasPoint::default(),
        StudyCard::topic("A", "", AccentColor::Teal),
    );
    a.branch_parent = Some(parent);
    a.sibling_order = 10;
    let a_id = graph.add_node(a);

    let mut b = Node::new(
        "study.card",
        CanvasPoint::default(),
        StudyCard::topic("B", "", AccentColor::Teal),
    );
    b.branch_parent = Some(parent);
    b.sibling_order = 11; // No integer gap between 10 and 11!
    let b_id = graph.add_node(b);

    let mut mid = Node::new(
        "study.card",
        CanvasPoint::default(),
        StudyCard::topic("Mid", "", AccentColor::Amber),
    );
    mid.branch_parent = Some(parent);
    let mid_id = graph.add_node(mid);

    let mut store = StudyStore::new(graph);
    let request = DropRequest::new(
        DropPreview::new(
            DropIntent::InsertSibling {
                parent: Some(parent),
                side: Some(BranchSide::Right),
                before_node: Some(a_id),
                after_node: Some(b_id),
                sibling_order: 10,
                indicator_start: CanvasPoint::default(),
                indicator_end: CanvasPoint::default(),
            },
            Some(a_id),
            None,
        ),
        vec![mid_id],
        vec![mid_id],
        CanvasPoint::default(),
        CanvasPoint::default(),
        None,
        ChangeBatch::default(),
    );
    assert!(matches!(
        store.handle_drop(request, &StudyLayout::new(parent), None, estimated_size),
        DropCommitOutcome::Committed { .. }
    ));
    let graph = store.graph();

    let mut ordered: Vec<(i64, NodeId)> = [a_id, mid_id, b_id]
        .into_iter()
        .map(|id| (graph.nodes[&id].sibling_order, id))
        .collect();
    ordered.sort_by_key(|&(ord, id)| (ord, id));
    let ids: Vec<NodeId> = ordered.into_iter().map(|(_, id)| id).collect();
    assert_eq!(ids, vec![a_id, mid_id, b_id]);
}

#[test]
fn mindmap_scope_follows_branches_and_excludes_free_cards() {
    let seed = build_initial_study_workspace();
    let mut graph = seed.store.graph().clone();
    let free = graph.add_node(card("Free Floating Note", 1200.0, 900.0));
    let branch = seed.layout_chapter_id;
    graph.nodes.get_mut(&branch).unwrap().pos = CanvasPoint::new(1300.0, 880.0);
    let before = graph.clone();
    let mut layout = StudyLayout::new(seed.root_id);
    layout.mode = ActiveLayout::Right;
    let changes = layout.layout_changes(&graph, None, None).unwrap();
    apply_geometry_changes(&mut graph, changes);
    assert_eq!(graph.nodes[&free], before.nodes[&free]);
    assert_ne!(graph.nodes[&branch].pos, before.nodes[&branch].pos);
    assert_eq!(
        graph.nodes[&seed.root_id].pos,
        before.nodes[&seed.root_id].pos
    );
}

#[test]
fn outline_membership_matches_projection_in_each_focus_scope() {
    let seed = build_initial_study_workspace();
    let graph = seed.store.graph();
    let member = graph
        .nodes
        .values()
        .find(|n| n.container.is_some())
        .unwrap();
    let mut engine =
        CanvasEngine::new(CanvasMode::Mindmap.profile(&StudyPreset::study_cards().theme));
    for focus in [None, member.container, Some(member.id)] {
        engine.set_focus_root(&seed.store, focus);
        let projection = engine.view().build_outline_projection();
        let visible: FxHashSet<_> = projection.iter().map(|row| row.node).collect();
        let rows = outline::outline_rows(graph, projection);
        assert_eq!(rows.len(), visible.len());
        assert!(rows.iter().all(|row| visible.contains(&row.node)));
        if let Some(id) = focus {
            assert_eq!(rows[0].node, id);
            assert_eq!(rows[0].depth, 0);
        } else {
            assert!(rows.iter().find(|r| r.node == member.id).unwrap().depth > 0);
        }
    }
}

#[test]
fn attach_excerpt_and_card_are_stamped_undoable_annotations() {
    let seed = build_initial_study_workspace();
    let mut store = seed.store;
    let layout = StudyLayout::new(seed.root_id);
    let before = store.graph().clone();
    let edge = *before.edges.keys().next().unwrap();
    let card = before
        .nodes
        .values()
        .find(|n| n.container.is_some() && n.id != before.edges[&edge].target)
        .unwrap();
    let passage = &seed.passages[0];
    for external in [true, false] {
        let position = CanvasPoint::new(200., 120.);
        let intent = DropIntent::AttachToEdge {
            edge,
            label_slot: external.then_some(0),
            position,
            progress: 0.5,
        };
        let roots = if external { vec![] } else { vec![card.id] };
        let request = DropRequest::new(
            DropPreview::for_edge(intent, edge),
            roots.clone(),
            roots,
            position,
            position,
            external.then(|| passage.id.clone()),
            ChangeBatch::default()
                .with_expected_geometry_rev(store.revisions().unwrap().geometry)
                .with_expected_content_rev(store.revisions().unwrap().content),
        );
        let pending =
            || external.then(|| PendingExcerpt::new(passage, |_| CanvasSize::new(256., 110.)));
        let mut stale = request.clone();
        stale.default_batch.expected_geometry_rev = Some(u64::MAX);
        assert!(matches!(
            store.handle_drop(stale, &layout, pending(), |_| unreachable!()),
            DropCommitOutcome::Rejected(_)
        ));
        let mut stale_content = request.clone();
        stale_content.default_batch.expected_content_rev = Some(u64::MAX);
        assert!(matches!(
            store.handle_drop(stale_content, &layout, pending(), |_| unreachable!()),
            DropCommitOutcome::Rejected(CommitError::StaleContent { .. })
        ));
        assert!(matches!(
            store.handle_drop(request, &layout, pending(), |_| unreachable!()),
            DropCommitOutcome::Committed {
                semantic_completed: true,
                ..
            }
        ));
        let mut expected = before.clone();
        let labels = &store.graph().edges[&edge].extra_labels;
        assert_eq!(labels.len(), 1);
        assert!(matches!(
            labels[0].placement,
            jellyflow::EdgeLabelPlacement::AlongPath { .. }
        ));
        assert!(labels[0].text.contains(if external {
            &passage.title
        } else {
            &card.data.title
        }));
        let attachments = &store.graph().edges[&edge].data.attachments;
        assert_eq!(attachments.len(), 1);
        if external {
            assert_eq!(attachments[0].passage_ids, vec![passage.id.clone()]);
            let occ = Occurrences::index(store.graph(), &seed.passages);
            assert!(occ.edges[&0].contains(&edge));
            assert!(occ.edge_passages[&edge].contains(&0));
        } else {
            assert_eq!(attachments[0].source_card, Some(card.id));
        }
        let target_edge = expected.edges.get_mut(&edge).unwrap();
        target_edge.extra_labels.clone_from(labels);
        target_edge.data.attachments.clone_from(attachments);
        assert_eq!(store.graph(), &expected);
        assert!(store.undo());
        assert_eq!(store.graph(), &before);
        assert!(!store.document().can_undo());
    }
}

#[test]
fn attach_to_edge_preserves_distinct_passage_provenance_and_tracks_moved_wire() {
    let seed = build_initial_study_workspace();
    let edge = *seed.store.graph().edges.keys().next().unwrap();
    let p_a = ReaderPassage {
        id: "passage-alpha".into(),
        section: "Same Section".into(),
        page_ref: "p. 12".into(),
        title: "Identical Heading".into(),
        quote: "First passage body.".into(),
        accent: AccentColor::Amber,
    };
    let p_b = ReaderPassage {
        id: "passage-beta".into(),
        section: "Same Section".into(),
        page_ref: "p. 12".into(),
        title: "Identical Heading".into(),
        quote: "Second passage body.".into(),
        accent: AccentColor::Amber,
    };
    let passages = vec![p_a.clone(), p_b.clone()];
    let layout = StudyLayout::new(seed.root_id);
    let attach = |passage: &ReaderPassage| {
        let mut store = StudyStore::new(seed.store.graph().clone());
        let position = CanvasPoint::new(220., 140.);
        let req = DropRequest::new(
            DropPreview::for_edge(
                DropIntent::AttachToEdge {
                    edge,
                    label_slot: None,
                    position,
                    progress: 0.5,
                },
                edge,
            ),
            vec![],
            vec![],
            position,
            position,
            Some(passage.id.clone()),
            ChangeBatch::default()
                .with_expected_geometry_rev(store.revisions().unwrap().geometry)
                .with_expected_content_rev(store.revisions().unwrap().content),
        );
        let pending = PendingExcerpt::new(passage, |_| CanvasSize::new(256., 110.));
        assert!(matches!(
            store.handle_drop(req, &layout, Some(pending), |_| unreachable!()),
            DropCommitOutcome::Committed {
                semantic_completed: true,
                ..
            }
        ));
        store
    };
    let mut store_a = attach(&p_a);
    let store_b = attach(&p_b);

    // Distinct passages with identical display text still produce distinct typed graphs and reverse indexes.
    assert_eq!(
        store_a.graph().edges[&edge].extra_labels,
        store_b.graph().edges[&edge].extra_labels
    );
    assert_ne!(store_a.graph(), store_b.graph());
    let occ_a = Occurrences::index(store_a.graph(), &passages);
    let occ_b = Occurrences::index(store_b.graph(), &passages);
    assert!(occ_a.edges[&0].contains(&edge) && !occ_a.edges.contains_key(&1));
    assert!(occ_b.edges[&1].contains(&edge) && !occ_b.edges.contains_key(&0));
    assert_eq!(occ_a.count_for_passage(&0), 1);
    assert_eq!(occ_a.count_for_passage(&1), 0);

    // Bare-wire attachment uses AlongPath so moving endpoints shifts the resolved label with the wire.
    assert!(matches!(
        store_a.graph().edges[&edge].extra_labels[0].placement,
        jellyflow::EdgeLabelPlacement::AlongPath { .. }
    ));
    let mut view = jellyflow::CanvasView::new();
    view.sync_graph(&store_a);
    let before_anchor = view
        .resolve_edge_route(&store_a, edge)
        .unwrap()
        .label_anchors[1]
        .point;
    let shift = CanvasPoint::new(180., 90.);
    let src = store_a.graph().edges[&edge].source;
    let dst = store_a.graph().edges[&edge].target;
    let moved_src = store_a.graph().nodes[&src].pos + shift;
    let moved_dst = store_a.graph().nodes[&dst].pos + shift;
    store_a
        .document_mut()
        .move_nodes([(src, moved_src), (dst, moved_dst)])
        .unwrap();
    view.sync_graph(&store_a);
    let after_anchor = view
        .resolve_edge_route(&store_a, edge)
        .unwrap()
        .label_anchors[1]
        .point;
    let actual_delta = after_anchor - before_anchor;
    assert!(
        (actual_delta.x - shift.x).abs() < 1e-2 && (actual_delta.y - shift.y).abs() < 1e-2,
        "expected label anchor to shift by {shift:?}, got {actual_delta:?}"
    );
}
