//! End-to-end study workflow over the same document and drop handler as the native canvas.

use jellyflow::{
    ApplyOutcome, BranchAttachment, BranchSide, CanvasEngine, CanvasEvent, CanvasInput,
    CanvasPoint, CanvasSize, ChangeBatch, DropCommitOutcome, DropIntent, DropPreview, DropRequest,
    Edge, EdgeAnchor, EdgeId, EdgeKind, EdgeRoute, ExternalDragInput, Graph, GraphCommandTarget,
    GraphId, GraphSource, InputContext, KeySample, LogicalKey, ModifiersState, Node, NodeId,
    NodeSizing, PathCommand, PointerButton, PointerSample, Port, PortDirection, PortId, ToolMode,
    ViewPoint, ViewSize,
};
use jellyflow_gpui_kit::{CanvasBackground, EdgeStyleTarget};
use jellyflow_layout::LayoutScratch;
use jellyflow_mindmap::{
    BranchPaletteCache, CollectorTarget, MindmapCommand, MindmapTheme, NodeShape, PendingNodeSpec,
    apply_mindmap_command, compact_view_for_fold, plan_ghost_slot,
};
use study_canvas::model::{
    self, AccentColor, ActiveLayout, CanvasMode, ReaderPassage, StudyCard, StudyEdgeData,
    StudyLayout, StudyPreset, StudyStore,
};

const SCREEN: ViewSize = ViewSize::new(1200., 800.);
const SIZE: CanvasSize = CanvasSize::new(120., 80.);

fn id(n: u64) -> NodeId {
    NodeId::from_u64(n)
}

fn topic(n: u64, x: f32, y: f32) -> Node<StudyCard> {
    let mut node = Node::new(
        "study.card",
        CanvasPoint::new(x, y),
        StudyCard::topic(format!("Topic {n}"), "", AccentColor::Indigo),
    )
    .with_sizing(NodeSizing::fixed(SIZE.width, SIZE.height));
    node.id = id(n);
    node
}

fn pointer(x: f32, y: f32) -> PointerSample {
    PointerSample::new(
        ViewPoint::new(x, y),
        PointerButton::Left,
        ModifiersState::default(),
        SCREEN,
        0.,
        1,
    )
}

fn children(store: &StudyStore, parent: NodeId) -> Vec<NodeId> {
    let mut ids = Vec::new();
    store.for_each_branch_child(Some(parent), &mut |child| ids.push(child));
    ids
}

fn command(store: &mut StudyStore, layout: &StudyLayout, command: MindmapCommand) {
    let outcome = apply_mindmap_command(
        store.document_mut(),
        &layout.mode.policy(),
        &layout.geometry(),
        &mut LayoutScratch::default(),
        &command,
        |spec| topic(spec.id.as_u128() as u64, 0., 0.),
    )
    .unwrap();
    assert!(!matches!(outcome, ApplyOutcome::Rejected(_)));
}

#[test]
fn presentation_root_survives_delete_cut_merge_and_undo() {
    let seed = model::build_initial_study_workspace();
    let mut store = seed.store;
    let root = seed.root_id;
    let original = store.graph().clone();
    let target = store.document_mut().add_node(topic(987, 0., 0.)).unwrap();
    let delete = ChangeBatch::new(vec![jellyflow::GraphChange::Delete {
        nodes: vec![root],
        edges: vec![],
    }]);
    store.apply_change_batch(&delete);
    assert_eq!(store.presentation().unwrap().root, root);
    store.cut_selection(&delete);
    assert_eq!(store.presentation().unwrap().root, root);
    let request = DropRequest::new(
        DropPreview::new(DropIntent::MergeInto { target }, Some(target), None),
        vec![root],
        vec![root],
        CanvasPoint::default(),
        CanvasPoint::default(),
        None,
        ChangeBatch::default(),
    );
    assert!(matches!(
        store.handle_drop(request, &StudyLayout::new(root), None, |_| SIZE),
        DropCommitOutcome::Rejected(jellyflow::CommitError::NotDeletable(id)) if id == root
    ));
    assert!(store.undo());
    assert_eq!(store.graph(), &original);
    assert_eq!(store.presentation().unwrap().root, root);
    assert!(!store.document().can_undo());
}

#[test]
fn study_mindmap_parity() {
    let (root, left, right, other) = (id(1), id(2), id(3), id(4));
    let mut graph = Graph::new();
    graph.id = GraphId::from_u64(1);
    graph.add_node(topic(1, 450., 260.));
    let mut source = topic(2, 180., 260.)
        .with_branch_parent(root, 10)
        .with_branch_side(BranchSide::Left);
    source.data = StudyCard::excerpt_card(
        "Source",
        "Quote",
        "Annotation",
        "p. 2",
        "two",
        AccentColor::Teal,
        &["tag"],
    );
    graph.add_node(source);
    let mut target = topic(3, 750., 260.)
        .with_branch_parent(root, 20)
        .with_branch_side(BranchSide::Right);
    target.data = StudyCard::excerpt_card(
        "Target",
        "Original",
        "Prior",
        "p. 1",
        "one",
        AccentColor::Rose,
        &[],
    );
    graph.add_node(target);
    graph.add_node(topic(4, 0., 0.));
    graph.add_node(topic(5, 10., 180.).with_branch_parent(left, 20));
    graph.add_node(topic(6, 10., 380.).with_branch_parent(left, 10));
    let mut port = Port::new(left, "reference", PortDirection::Out);
    port.id = PortId::from_u64(1);
    let port = graph.add_port(port);
    let mut link = Edge::reference(left, right);
    link.id = EdgeId::from_u64(1);
    link.source_anchor = EdgeAnchor::Port(port);
    link.label = Some("citation".into());
    link.route = EdgeRoute::polyline();
    link.waypoints = vec![CanvasPoint::new(320., 580.)];
    let link = graph.add_edge(link);
    let mut layout = StudyLayout::new(root);
    let mut store = StudyStore::new(graph.clone());
    let mut engine =
        CanvasEngine::new(CanvasMode::Mindmap.profile(&StudyPreset::study_cards().theme));
    let mut context = InputContext::default();
    context.has_keyboard_focus = true;
    let mount = engine.begin_frame(&store, SCREEN);
    engine.finish_frame(&store, mount, []);

    engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(240., 300.)),
        context,
    );
    let end = pointer(800., 264.);
    let mut slot = None;
    engine.dispatch_with_handlers(
        &mut store,
        CanvasInput::PointerMove(end),
        context,
        |store, view, preview, roots| {
            assert!(matches!(
                preview.intent,
                DropIntent::InsertSibling {
                    side: Some(BranchSide::Right),
                    ..
                }
            ));
            slot = plan_ghost_slot(
                store,
                view,
                &layout.mode.policy(),
                preview,
                roots,
                &mut LayoutScratch::default(),
            );
            slot.clone()
        },
        |_, _, _| unreachable!(),
    );
    let slot = slot.unwrap();
    assert_eq!(engine.drop_probe_pos(right), Some(graph.nodes[&right].pos));
    assert_eq!(store.graph(), &graph);
    let result = engine.dispatch_with_drop_handler(
        &mut store,
        CanvasInput::PointerUp(end),
        context,
        |store, _view, request| store.handle_drop(request, &layout, None, |_| SIZE),
    );
    assert!(matches!(
        result.last_apply_outcome(),
        Some(ApplyOutcome::Applied(_))
    ));
    assert_eq!(store.card(left).unwrap().branch_side, BranchSide::Right);
    assert_eq!(store.card(left).unwrap().pos, slot[&left]);
    assert!(store.card(left).unwrap().pos.x > store.card(root).unwrap().pos.x);
    assert!(store.undo());
    assert_eq!(store.graph(), &graph);
    assert!(!store.document().can_undo());

    for cut in [false, true] {
        let mut engine =
            CanvasEngine::new(CanvasMode::Mindmap.profile(&StudyPreset::study_cards().theme));
        let mount = engine.begin_frame(&store, SCREEN);
        engine.finish_frame(&store, mount, []);
        assert_eq!(engine.view().structural_route(right).unwrap().parent, root);
        let effects = if cut {
            engine.set_tool_mode(ToolMode::Cut);
            engine.dispatch(
                &mut store,
                CanvasInput::PointerDown(pointer(700., 250.)),
                context,
            );
            engine.dispatch(
                &mut store,
                CanvasInput::PointerMove(pointer(700., 350.)),
                context,
            );
            engine.dispatch(
                &mut store,
                CanvasInput::PointerUp(pointer(700., 350.)),
                context,
            )
        } else {
            engine.dispatch(
                &mut store,
                CanvasInput::PointerDown(pointer(700., 300.)),
                context,
            );
            engine.dispatch(
                &mut store,
                CanvasInput::PointerUp(pointer(700., 300.)),
                context,
            );
            engine.dispatch(
                &mut store,
                CanvasInput::Key(KeySample::new(LogicalKey::Delete, Default::default())),
                context,
            )
        };
        assert!(
            effects
                .events
                .iter()
                .any(|e| matches!(e, CanvasEvent::BranchesDetached { nodes } if nodes == &[right]))
        );
        assert_eq!(store.card(right).unwrap().branch_parent, None);
        let mut reflowed = store.graph().clone();
        let changes = layout.layout_changes(&reflowed, None, None).unwrap();
        crate::model::apply_geometry_changes(&mut reflowed, changes);
        let reflowed = StudyStore::new(reflowed);
        let mut engine =
            CanvasEngine::new(CanvasMode::Mindmap.profile(&StudyPreset::study_cards().theme));
        let mount = engine.begin_frame(&reflowed, SCREEN);
        engine.finish_frame(&reflowed, mount, []);
        assert!(engine.view().structural_route(right).is_none());
        assert!(store.undo());
        assert_eq!(store.graph(), &graph);
    }

    let request = DropRequest::new(
        DropPreview::new(DropIntent::MergeInto { target: right }, Some(right), None),
        vec![left],
        vec![left, id(5), id(6)],
        CanvasPoint::default(),
        CanvasPoint::default(),
        None,
        ChangeBatch::default(),
    );
    assert!(matches!(
        store.handle_drop(request, &layout, None, |_| SIZE),
        DropCommitOutcome::Committed {
            semantic_completed: true,
            ..
        }
    ));
    let merged = &store.card(right).unwrap().data;
    assert_eq!(merged.passage_ids().collect::<Vec<_>>(), ["one", "two"]);
    assert!(merged.note.contains("Prior") && merged.note.contains("Annotation"));
    assert_eq!(children(&store, right), [id(6), id(5)]);
    assert_eq!(store.graph().ports[&port].node, right);
    let mut expected = graph.edges[&link].clone();
    expected.source = right;
    assert_eq!(store.graph().edges[&link], expected);
    assert!(store.undo());
    assert_eq!(store.graph(), &graph);
    assert!(!store.document().can_undo());

    let mut collector = CollectorTarget::new(other);
    for n in 10..20 {
        let mut spec = PendingNodeSpec::new(id(n), SIZE);
        spec.sizing = NodeSizing::fixed_width(120.);
        let insert = collector
            .next_command(&store, &layout.mode.policy(), spec)
            .unwrap();
        let passage = ReaderPassage {
            id: format!("p{n}"),
            section: "Reading".into(),
            page_ref: format!("p. {n}"),
            title: format!("Excerpt {n}"),
            quote: format!("Text {n}"),
            accent: AccentColor::Teal,
        };
        let result = apply_mindmap_command(
            store.document_mut(),
            &layout.mode.policy(),
            &layout.geometry(),
            &mut LayoutScratch::default(),
            &insert,
            |_| passage.excerpt_node(CanvasPoint::default()),
        )
        .unwrap();
        assert!(matches!(result, ApplyOutcome::Applied(_)));
        assert_eq!(
            store.card(id(n)).unwrap().data.sources[0].passage_id,
            passage.id
        );
        collector.after_sibling = Some(id(n));
    }
    assert_eq!(
        children(&store, other),
        (10..20).map(id).collect::<Vec<_>>()
    );
    assert!((10..20).all(|n| store.card(id(n)).unwrap().branch_parent == Some(other)));

    assert_eq!(store.card(other).unwrap().pos, CanvasPoint::new(0., 0.));
    let mut spec = PendingNodeSpec::new(id(7), SIZE);
    spec.sizing = NodeSizing::fixed_width(120.);
    command(
        &mut store,
        &layout,
        MindmapCommand::InsertChild {
            parent: root,
            new_node: spec,
            side: None,
        },
    );
    assert_eq!(store.card(other).unwrap().pos, CanvasPoint::new(0., 0.));
    let wings = |store: &StudyStore| {
        children(store, root)
            .into_iter()
            .map(|id| (id, store.card(id).unwrap().branch_side))
            .collect::<Vec<_>>()
    };
    let before = wings(&store);
    assert_ne!(store.card(id(7)).unwrap().branch_side, BranchSide::Auto);
    assert!(!store.card(id(7)).unwrap().branch_side_locked);
    layout.sizes.insert(id(7), CanvasSize::new(120., 640.));
    command(
        &mut store,
        &layout,
        MindmapCommand::ReflowOnSizeChange {
            changed_nodes: vec![id(7)],
            anchor: None,
        },
    );
    assert_eq!(wings(&store), before);
    assert_eq!(store.card(other).unwrap().pos, CanvasPoint::new(0., 0.));

    layout.mode = ActiveLayout::ShoalDag;
    let changes = layout.layout_changes(store.graph(), None, None).unwrap();
    store.document_mut().apply_changes(&changes).unwrap();
    for node in store.graph().nodes.values() {
        if let Some(parent) = node.branch_parent {
            assert!(node.pos.x > store.card(parent).unwrap().pos.x);
        }
    }
    assert_eq!(store.graph().edges.len(), 1);
    assert_eq!(store.graph().edges[&link].kind, EdgeKind::Reference);
}

#[test]
fn external_root_insert_clears_the_target_and_nearby_cards() {
    let mut graph = Graph::new();
    let root = graph.add_node(topic(1, 200., 300.));
    graph.add_node(topic(2, 200., 180.));
    let mut store = StudyStore::new(graph.clone());
    let passage = &model::build_initial_study_workspace().passages[0];
    let intent = DropIntent::InsertSibling {
        side: None,
        parent: None,
        before_node: None,
        after_node: Some(root),
        sibling_order: -1,
        indicator_start: CanvasPoint::new(200., 296.),
        indicator_end: CanvasPoint::new(320., 296.),
    };
    let request = DropRequest::new(
        DropPreview::new(intent, Some(root), None),
        vec![],
        vec![],
        CanvasPoint::default(),
        CanvasPoint::default(),
        Some(passage.id.clone()),
        ChangeBatch::default(),
    );
    let result = store.handle_drop(
        request,
        &StudyLayout::new(root),
        Some(model::PendingExcerpt::new(passage, |_| {
            CanvasSize::new(256., 120.)
        })),
        |_| CanvasSize::new(256., 120.),
    );
    assert!(
        matches!(result, DropCommitOutcome::Committed { .. }),
        "{result:?}"
    );
    let note = store
        .graph()
        .nodes
        .values()
        .find(|node| !graph.nodes.contains_key(&node.id))
        .unwrap();
    assert_eq!(note.pos.x, 200.);
    assert!(note.pos.y + 120. < 180.);
    assert!(store.undo());
    assert_eq!(store.graph(), &graph);
}

#[test]
fn reader_view_action_tracks_excerpt_card_and_link_placements() {
    use study_canvas::model::{EdgeAttachment, ExcerptView, Occurrences, StudyGraph};

    let passage = ReaderPassage {
        id: "reader-passage".into(),
        section: "Notes".into(),
        page_ref: "p. 1".into(),
        title: "An excerpt".into(),
        quote: "A passage to link".into(),
        accent: AccentColor::Indigo,
    };
    let mut graph = StudyGraph::new();
    let passages = [passage];
    assert_eq!(
        Occurrences::index(&graph, &passages)
            .excerpt_view(0)
            .button_label(),
        None
    );

    let source = graph.add_node(topic(1, 0., 0.));
    let card = graph.add_node(passages[0].excerpt_node(CanvasPoint::new(160., 0.)));
    let action = Occurrences::index(&graph, &passages).excerpt_view(0);
    assert_eq!(action, ExcerptView::Card(card));
    assert_eq!(action.button_label().as_deref(), Some("View"));

    let mut link = Edge::<StudyEdgeData>::between_nodes(source, card);
    link.data.attachments.push(EdgeAttachment {
        passage_ids: vec![passages[0].id.clone()],
        ..EdgeAttachment::default()
    });
    let edge = graph.add_edge(link);
    let action = Occurrences::index(&graph, &passages).excerpt_view(0);
    assert_eq!(action, ExcerptView::Placements(2));
    assert_eq!(action.button_label().as_deref(), Some("View · 2"));

    graph.nodes.get_mut(&card).unwrap().data = StudyCard::topic("Topic", "", AccentColor::Indigo);
    let action = Occurrences::index(&graph, &passages).excerpt_view(0);
    assert_eq!(action, ExcerptView::Link(edge));
    assert_eq!(action.button_label().as_deref(), Some("View"));
}

#[test]
fn initial_clusters_pack_cleanly_across_presets() {
    let seed = model::build_initial_study_workspace();
    let mut store = seed.store;
    let mut layout = StudyLayout::new(seed.root_id);
    let initial = store.graph().clone();
    let clusters: Vec<_> = initial
        .nodes
        .values()
        .filter(|n| n.is_container)
        .map(|n| n.id)
        .collect();
    assert_eq!(clusters.len(), 4);
    assert!(!store.document().can_undo());

    let check = |store: &StudyStore, layout: &StudyLayout, preset: &StudyPreset| {
        store.graph().validate().unwrap();
        let mut engine = CanvasEngine::new(CanvasMode::Mindmap.profile(&preset.theme));
        engine.fit_view(store, SCREEN, 28., None);
        let mount = engine.begin_frame(store, SCREEN);
        let default_size = layout.mode.policy().default_card_size;
        let measurements: Vec<_> = store
            .graph()
            .nodes
            .values()
            .filter(|n| !n.is_container)
            .map(|n| {
                jellyflow::NodeMeasurement::new(
                    n.id,
                    n.sizing.resolve(None, default_size),
                    jellyflow::PortMeasurement::Unreported,
                )
            })
            .collect();
        let _ = engine.finish_frame(store, mount, measurements);
        let rect = |id| engine.view().node_rect(store, id).unwrap();
        let top_level: Vec<_> = store
            .graph()
            .nodes
            .values()
            .filter(|n| n.container.is_none())
            .map(|n| (n.id, n.data.title.as_str(), rect(n.id)))
            .collect();
        for i in 0..top_level.len() {
            for j in (i + 1)..top_level.len() {
                assert!(
                    !top_level[i].2.intersects(top_level[j].2),
                    "{} top-level overlap: {} vs {}",
                    preset.label,
                    top_level[i].1,
                    top_level[j].1
                );
            }
        }
        for node in store.graph().nodes.values() {
            if let Some(frame_id) = node.container {
                let frame = rect(frame_id);
                let card = rect(node.id);
                assert!(
                    card.origin.x >= frame.origin.x - 1.0
                        && card.origin.y >= frame.origin.y - 1.0
                        && card.right() <= frame.right() + 1.0
                        && card.bottom() <= frame.bottom() + 1.0,
                    "{} card {} escaped cluster frame",
                    preset.label,
                    node.data.title
                );
            }
        }
    };
    for preset in StudyPreset::all() {
        layout.set_preset(preset);
        let changes = layout
            .layout_changes(store.graph(), Some(seed.root_id), None)
            .unwrap();
        store.document_mut().apply_changes(&changes).unwrap();
        check(&store, &layout, preset);
    }
    while store.undo() {}
    assert_eq!(store.graph(), &initial);
}

#[test]
fn preset_and_layout_changes_clear_offsets_and_keep_cluster_members_contained() {
    let seed = model::build_initial_study_workspace();
    let layout_chapter = seed
        .store
        .graph()
        .nodes
        .values()
        .find(|node| node.is_container && node.data.title == "III. LAYOUT ENGINE")
        .expect("layout chapter in the seed")
        .id;
    let mut layout = StudyLayout::new(seed.root_id);
    for mode in [
        None,
        Some(ActiveLayout::Right),
        Some(ActiveLayout::ShoalDag),
    ] {
        let mut graph = seed.store.graph().clone();
        graph.nodes.get_mut(&layout_chapter).unwrap().branch_offset = CanvasPoint::new(500., 730.);
        let mut store = StudyStore::new(graph.clone());
        layout.set_preset(&StudyPreset::all()[5]);
        if let Some(mode) = mode {
            layout.mode = mode;
        }
        let changes = layout.layout_changes(store.graph(), None, None).unwrap();
        store.document_mut().apply_changes(&changes).unwrap();
        let nodes = &store.graph().nodes;
        for node in nodes.values() {
            assert_eq!(node.branch_offset, CanvasPoint::default());
            if let Some(frame_id) = node.container {
                let frame = &nodes[&frame_id];
                let frame_sz = frame
                    .sizing
                    .resolve(None, layout.mode.policy().default_card_size);
                let card_sz = node
                    .sizing
                    .resolve(None, layout.mode.policy().default_card_size);
                assert!(
                    node.pos.x >= frame.pos.x - 1.0
                        && node.pos.y >= frame.pos.y - 1.0
                        && node.pos.x + card_sz.width <= frame.pos.x + frame_sz.width + 1.0
                        && node.pos.y + card_sz.height <= frame.pos.y + frame_sz.height + 1.0,
                    "{mode:?} card {} outside its cluster frame",
                    node.data.title
                );
            }
        }
        assert!(store.undo());
        assert_eq!(store.graph(), &graph);
        assert!(!store.document().can_undo());
    }
}

#[test]
fn reset_theme_discards_old_heights_and_preserves_focus_and_selection() {
    let (store, layout) = theme_fixture();
    let profile = CanvasMode::Mindmap.profile(&layout.preset.theme);
    let mut engine = CanvasEngine::new(profile);
    let mount = engine.begin_frame(&store, SCREEN);
    engine.finish_frame(
        &store,
        mount,
        [jellyflow::NodeMeasurement::new(
            id(3),
            SIZE,
            jellyflow::PortMeasurement::Unreported,
        )],
    );
    assert_eq!(engine.view().node_size(id(3)), Some(SIZE));
    engine.set_focus_root(&store, Some(id(3)));
    engine.select_node(&store, Some(id(3)));
    engine.reset_profile_preserving_view(profile);
    assert!(engine.view().node_size(id(3)).is_none());
    assert_eq!(engine.view().focus_root(), Some(id(3)));
    assert!(engine.view().selection().nodes.contains(&id(3)));
}

#[test]
fn external_excerpt_is_created_or_merged_exactly_once() {
    let mut graph = Graph::new();
    let mut original = topic(1, 400., 180.);
    original.data.note = "Prior".into();
    let root = graph.add_node(original);
    let passage = ReaderPassage {
        id: "p1".into(),
        section: "Reading".into(),
        page_ref: "p. 1".into(),
        title: "Excerpt".into(),
        quote: "Text".into(),
        accent: AccentColor::Teal,
    };
    let layout = StudyLayout::new(root);
    for merge in [false, true] {
        let mut store = StudyStore::new(graph.clone());
        let mut engine =
            CanvasEngine::new(CanvasMode::Mindmap.profile(&StudyPreset::study_cards().theme));
        let mut sample = pointer(510., 220.);
        sample.modifiers.alt = merge;
        let context = InputContext::default();
        engine.dispatch(
            &mut store,
            CanvasInput::ExternalDrag(ExternalDragInput::Enter {
                payload_id: passage.id.clone(),
                sample,
            }),
            context,
        );
        let pending = model::PendingExcerpt::new(&passage, |n| {
            assert_eq!(n.data.note, "Excerpted via cross-pane drag");
            SIZE
        });
        let spec = pending.spec.clone();
        let mut pending = Some(pending);
        let result = engine.dispatch_with_drop_handler(
            &mut store,
            CanvasInput::ExternalDrag(ExternalDragInput::Drop(sample)),
            context,
            |store, _view, request| store.handle_drop(request, &layout, pending.take(), |_| SIZE),
        );
        assert!(result.drop_handled);
        assert_eq!(
            result
                .events
                .iter()
                .filter(|e| matches!(e, CanvasEvent::DropCommitted { .. }))
                .count(),
            1
        );
        assert_eq!(store.graph().nodes.len(), if merge { 1 } else { 2 });
        let target = if merge {
            root
        } else {
            children(&store, root)[0]
        };
        let card = store.card(target).unwrap();
        if merge {
            assert_eq!(card.data.note, "Prior · Excerpt");
            assert!(!card.data.note.contains("Excerpted via cross-pane drag"));
            assert_eq!(card.data.excerpt, "[p. 1] Text");
        } else {
            assert_eq!(card.id, spec.id);
            assert_eq!(card.sizing, spec.sizing);
            assert_eq!(spec.size_hint, SIZE);
            assert_eq!(card.data.note, "Excerpted via cross-pane drag");
        }
        assert_eq!(card.data.citation_label().as_deref(), Some("p. 1"));
        assert!(card.data.tags.iter().any(|tag| tag == "Excerpt"));
        assert_eq!(card.data.passage_ids().collect::<Vec<_>>(), ["p1"]);
        assert!(store.undo());
        assert_eq!(store.graph(), &graph);
        assert!(!store.document().can_undo());
    }
}

#[test]
fn folding_compacts_the_visible_tree_without_document_edits() {
    let (mut store, _) = theme_fixture();
    store
        .document_mut()
        .add_node(topic(9, 740., 280.).with_branch_parent(id(3), 20))
        .unwrap();
    store
        .document_mut()
        .add_node(topic(10, 740., 340.).with_branch_parent(id(4), 10))
        .unwrap();
    store.document_mut().clear_history();
    let revisions = store.document().revisions();
    let mut engine =
        CanvasEngine::new(CanvasMode::Mindmap.profile(&StudyPreset::study_cards().theme));
    engine.sync(&store);
    let root = id(1);
    let branch = id(3);
    let policy = ActiveLayout::Bilateral.policy();
    let mut scratch = LayoutScratch::default();
    let expanded =
        compact_view_for_fold(&store, engine.view(), &policy, root, &mut scratch).unwrap();
    assert!(engine.set_view_collapsed(&store, branch, Some(true)));
    let compact =
        compact_view_for_fold(&store, engine.view(), &policy, root, &mut scratch).unwrap();
    assert!(compact[&id(5)].y - compact[&id(3)].y < expanded[&id(5)].y - expanded[&id(3)].y);
    let pos = compact[&branch];
    engine.set_view_layout_overrides(root, compact, true);
    assert_eq!(engine.view().view_resting_pos(branch), Some(pos));
    assert!(
        engine
            .view()
            .branch_children(Some(branch))
            .iter()
            .all(|&id| !engine.view().is_node_effectively_visible(id))
    );
    engine.set_view_collapsed(&store, branch, Some(false));
    engine.clear_view_layout_overrides(Some(root), true);
    assert_eq!(
        engine.view().view_resting_pos(branch),
        Some(store.card(branch).unwrap().pos)
    );
    assert_eq!(store.document().revisions(), revisions);
    assert!(!store.document().can_undo());
}

fn theme_fixture() -> (StudyStore, StudyLayout) {
    let mut graph = Graph::new();
    graph.id = GraphId::from_u64(42);
    graph.add_node(topic(1, 300., 320.));
    // The right wing starts at palette index one, even though its IDs precede the left wing.
    for (child, order, side, x, y) in [
        (5, 40, BranchSide::Right, 520., 460.),
        (4, 30, BranchSide::Right, 520., 320.),
        (3, 20, BranchSide::Right, 520., 180.),
        (8, 10, BranchSide::Left, 80., 320.),
    ] {
        graph.add_node(
            topic(child, x, y)
                .with_branch_parent(id(1), order)
                .with_branch_side(side),
        );
    }
    graph.add_node(topic(6, 740., 180.).with_branch_parent(id(3), 10));
    (StudyStore::new(graph), StudyLayout::new(id(1)))
}

fn summary_spec() -> PendingNodeSpec {
    let mut spec = PendingNodeSpec::new(id(7), SIZE);
    spec.sizing = NodeSizing::fixed(SIZE.width, SIZE.height);
    spec
}

#[test]
fn presets_drive_layout_surface_and_document_ordered_styles() {
    let (mut store, mut layout) = theme_fixture();
    let add = MindmapCommand::add_summary_from_selection_with_spec(
        &store,
        vec![id(5), id(4)],
        summary_spec(),
    )
    .unwrap();
    command(&mut store, &layout, add);
    let mut engine = CanvasEngine::new(CanvasMode::Mindmap.profile(&layout.preset.theme));
    let expected = [
        (
            "Study Cards",
            MindmapTheme::structured_study(),
            CanvasBackground::dots(28., 1.),
        ),
        (
            "Organic Underline",
            MindmapTheme::organic_underline_light(),
            CanvasBackground::none(),
        ),
        (
            "Balanced Rainbow",
            MindmapTheme::balanced_rainbow(),
            CanvasBackground::dots(28., 1.),
        ),
        (
            "Org Chart",
            MindmapTheme::org_chart_clean(),
            CanvasBackground::none(),
        ),
        (
            "Midnight Dark",
            MindmapTheme::organic_underline_dark(),
            CanvasBackground::dots(28., 1.),
        ),
        (
            "Radial Bloom",
            MindmapTheme::radial_bloom_dark(),
            CanvasBackground::dots(28., 1.),
        ),
    ];
    assert_eq!(StudyPreset::all().len(), expected.len());
    assert_eq!(layout.preset.label, "Study Cards");
    for (preset, (name, theme, grid)) in StudyPreset::all().iter().zip(expected) {
        layout.set_preset(preset);
        assert_eq!(layout.preset.label, name);
        let profile = CanvasMode::Mindmap.profile(&layout.preset.theme);
        engine.set_profile(profile);
        assert_eq!(
            engine.view().structural_connectors(),
            theme.structural_connector_mode()
        );
        assert_eq!(
            profile.drop.orientation,
            theme.layout().branch_layout_mode()
        );
        assert_eq!(
            layout.mode.orientation(),
            theme.layout().branch_layout_mode()
        );
        assert_eq!(layout.mode.policy().layout, theme.layout());
        let appearance = preset.appearance();
        assert_eq!(appearance.background, grid);
        assert_eq!(
            appearance.edge_emphasis,
            jellyflow::EdgeEmphasisMode::Default
        );
        assert_eq!(
            profile.scene.side_anchor_fan_out,
            jellyflow::SideAnchorFanOutPolicy::balanced()
        );
        assert_eq!(
            profile.scene.summary_bracket_shape,
            match preset.slug {
                "study" => jellyflow::SummaryBracketShape::SquareBracket,
                "org" => jellyflow::SummaryBracketShape::StraightBar,
                _ => jellyflow::SummaryBracketShape::CurlyBrace,
            }
        );
        assert_eq!(
            appearance.theme.surface.background,
            model::color(theme.palette.surface.background)
        );
        assert_eq!(
            appearance.theme.surface.grid,
            model::color(theme.palette.surface.grid_color)
        );
        let mut graph = store.graph().clone();
        let changes = layout.layout_changes(&graph, None, None).unwrap();
        model::apply_geometry_changes(&mut graph, changes);
        let root = graph.nodes[&id(1)].pos;
        let left = graph.nodes[&id(8)].pos;
        let right = graph.nodes[&id(3)].pos;
        match layout.mode {
            ActiveLayout::TopDown => assert!(left.y > root.y && right.y > root.y),
            ActiveLayout::Radial(_) => {
                let radius = |n| {
                    let delta = graph.nodes[&id(n)].pos - root;
                    delta.x.hypot(delta.y)
                };
                let ring = radius(8);
                assert!(ring > 0.);
                for child in [3, 4, 5] {
                    assert!((radius(child) - ring).abs() < 0.001);
                }
                // Summary 7 occupies the next ring outside its leaf targets 4 and 5.
                assert!(radius(7) > ring);
                assert!((radius(7) - radius(6)).abs() < 0.001);
                assert!(radius(6) > ring);
            }
            _ => assert!(left.x < root.x && right.x > root.x),
        }
        let active = &layout.preset.theme;
        for (node, depth, index) in [
            (1, 0, None),
            (8, 1, Some(0)),
            (3, 1, Some(1)),
            (6, 2, Some(1)),
        ] {
            let style =
                model::node_style(&store, active, id(node), Some(layout.mode.orientation()));
            assert_eq!(style, theme.resolve_node_style(depth, index));
            if matches!(style.shape, NodeShape::Underline | NodeShape::Borderless) {
                assert_eq!(
                    (style.fill.a, style.border.a, style.border_width_px),
                    (0, 0, 0.)
                );
            }
        }
        let mount = engine.begin_frame(&store, SCREEN);
        let plan = engine.finish_frame(&store, mount, []).edge_plan;
        let edge = plan
            .resting_edges
            .iter()
            .find(|edge| edge.target == id(6))
            .unwrap();
        let target = EdgeStyleTarget::Edge {
            item: edge,
            role: jellyflow::EdgeVisualRole::KnifeCut,
        };
        let style = model::edge_style(&store, active, target);
        let expected = theme.resolve_edge_style(2, 1);
        assert_eq!(style.color, Some(model::color(expected.start_color)));
        assert_eq!(style.width, Some(expected.start_width_px));
        assert_eq!(
            style.end_width,
            expected.is_tapered.then_some(expected.end_width_px)
        );
        let bracket = &plan.summary_brackets[0];
        let target = EdgeStyleTarget::from_summary_bracket(bracket);
        let style = model::edge_style(&store, active, target);
        let expected = theme.resolve_summary_style(1, Some(2));
        assert_eq!(style.color, Some(model::color(expected.stroke_color)));
        assert_eq!(style.width, Some(expected.stroke_width_px));
        assert_eq!(style.end_width, None);
        assert_eq!(
            model::node_style(&store, active, id(7), Some(layout.mode.orientation())),
            expected.node
        );
        let (_, underline) =
            active.resolve_node_style_for_node(&store, &mut BranchPaletteCache::default(), id(7));
        assert_eq!(
            underline,
            expected.node.underlined.then_some(expected.stroke_width_px)
        );
    }
}

#[test]
fn summary_packs_and_paints_then_undo_restores_the_document() {
    for preset in StudyPreset::all() {
        for targets in [vec![id(4)], vec![id(4), id(5)]] {
            let (mut store, mut layout) = theme_fixture();
            layout.set_preset(preset);
            let before = store.graph().clone();
            let add = MindmapCommand::add_summary_from_selection_with_spec(
                &store,
                targets.iter().rev().copied(),
                summary_spec(),
            )
            .unwrap();
            command(&mut store, &layout, add);
            let summary = store.card(id(7)).unwrap().branch_summary.as_ref().unwrap();
            assert_eq!(summary.targets, targets);
            let mut owners = Vec::new();
            store.for_each_summary_for_target(id(4), &mut |owner| owners.push(owner));
            assert_eq!(owners, [id(7)]);
            let mut engine = CanvasEngine::new(CanvasMode::Mindmap.profile(&layout.preset.theme));
            let mount = engine.begin_frame(&store, ViewSize::new(1800., 1400.));
            let plan = engine.finish_frame(&store, mount, []);
            let brackets = &plan.edge_plan.summary_brackets;
            assert_eq!(brackets.len(), 1);
            assert_eq!(brackets[0].summary_node, id(7));
            assert_eq!(brackets[0].parent, id(1));
            assert!(
                plan.edge_plan
                    .bracket_path(&brackets[0])
                    .unwrap()
                    .commands
                    .len()
                    > 2
            );
            assert!(plan.foreground_nodes.iter().any(|node| node.id == id(7)));
            let rect = engine.view().node_rect(&store, id(7)).unwrap();
            for &other in before.nodes.keys() {
                assert!(!rect.intersects(engine.view().node_rect(&store, other).unwrap()));
            }
            assert!(store.undo());
            assert_eq!(store.graph(), &before);
            assert!(!store.document().can_undo());
            let mount = engine.begin_frame(&store, SCREEN);
            assert!(
                engine
                    .finish_frame(&store, mount, [])
                    .edge_plan
                    .summary_brackets
                    .is_empty()
            );
        }
    }
}

#[test]
fn invalid_summary_selections_leave_history_empty() {
    let (mut store, layout) = theme_fixture();
    let before = store.graph().clone();
    for targets in [vec![], vec![id(1)], vec![id(3), id(6)]] {
        assert!(
            MindmapCommand::add_summary_from_selection_with_spec(&store, targets, summary_spec())
                .is_none()
        );
    }
    for targets in [vec![id(3), id(5)], vec![id(3), id(8)]] {
        let add =
            MindmapCommand::add_summary_from_selection_with_spec(&store, targets, summary_spec())
                .unwrap();
        assert!(
            apply_mindmap_command(
                store.document_mut(),
                &layout.mode.policy(),
                &layout.geometry(),
                &mut LayoutScratch::default(),
                &add,
                |_| unreachable!()
            )
            .is_err()
        );
    }
    assert_eq!(store.graph(), &before);
    assert!(!store.document().can_undo());
}

#[test]
fn subtree_connector_override_inherits_and_undo_restores_each_step() {
    let (mut store, layout) = theme_fixture();
    let theme = &layout.preset.theme;
    let before = store.graph().clone();
    let mut engine = CanvasEngine::new(CanvasMode::Mindmap.profile(theme));
    engine.sync(&store);
    let sibling = engine.view().structural_route(id(4)).unwrap().clone();
    let cycle = |store: &mut StudyStore| {
        let change = store.connector_command(&[id(3)], theme).unwrap();
        command(store, &layout, change);
    };
    cycle(&mut store);
    let underline = store.graph().clone();
    let style = store.card(id(3)).unwrap().branch_connector.unwrap();
    assert_eq!(
        style.attachment,
        Some(BranchAttachment::bottom_underline(1))
    );
    assert!(matches!(style.route, Some(EdgeRoute::MindmapBranch { .. })));
    engine.sync(&store);
    for node in [id(3), id(6)] {
        let rect = engine.view().node_rect(&store, node).unwrap();
        let route = engine.view().structural_route(node).unwrap();
        assert_eq!(
            route.endpoints.target.point,
            CanvasPoint::new(rect.left(), rect.bottom())
        );
        assert_eq!(
            route.path.commands.last(),
            Some(&PathCommand::LineTo(CanvasPoint::new(
                rect.right(),
                rect.bottom()
            )))
        );
        let style = model::node_style(&store, theme, node, Some(layout.mode.orientation()));
        assert_eq!(style.shape, NodeShape::Underline);
        assert_eq!(style.fill.a, 0);
    }
    assert_eq!(engine.view().structural_route(id(4)), Some(&sibling));
    cycle(&mut store);
    let fork = store.graph().clone();
    let style = store.card(id(3)).unwrap().branch_connector.unwrap();
    assert_eq!(style.route, Some(EdgeRoute::fork_spine()));
    assert_eq!(style.attachment, Some(BranchAttachment::SideCenter));
    engine.sync(&store);
    assert!(
        engine
            .view()
            .structural_route(id(6))
            .unwrap()
            .trunk_segment
            .is_some()
    );
    cycle(&mut store);
    let organic = store.graph().clone();
    assert_eq!(
        store.card(id(3)).unwrap().branch_connector.unwrap().route,
        Some(EdgeRoute::organic_trunk())
    );
    cycle(&mut store);
    assert!(store.card(id(3)).unwrap().branch_connector.is_none());
    for snapshot in [organic, fork, underline, before] {
        assert!(store.undo());
        assert_eq!(store.graph(), &snapshot);
    }
    assert!(!store.document().can_undo());
}

#[test]
fn cluster_projection_and_outline_layout_follow_chapter_numbers() {
    let seed = model::build_initial_study_workspace();
    let mut store = seed.store;
    let mut layout = StudyLayout::new(seed.root_id);
    layout.mode = ActiveLayout::Outline;
    let changes = layout.layout_changes(store.graph(), None, None).unwrap();
    store.document_mut().apply_changes(&changes).unwrap();
    let mut engine = CanvasEngine::new(CanvasMode::Mindmap.profile(&layout.preset.theme));
    engine.sync(&store);
    let chapters: Vec<_> = engine
        .view()
        .build_outline_projection()
        .into_iter()
        .map(|r| &store.graph().nodes[&r.node])
        .filter(|n| n.is_container)
        .collect();
    assert_eq!(
        chapters.iter().map(|n| n.sibling_order).collect::<Vec<_>>(),
        [10, 20, 30, 40]
    );
    assert_eq!(
        chapters
            .iter()
            .map(|n| n.data.title.split('.').next().unwrap())
            .collect::<Vec<_>>(),
        ["I", "II", "III", "IV"]
    );
    assert!(chapters.windows(2).all(|p| p[0].pos.y < p[1].pos.y));
    for mode in [CanvasMode::Mindmap, CanvasMode::SpatialHypertext] {
        assert_eq!(
            mode.measurement_profile(&layout.preset.theme).text,
            jellyflow::TextDragPolicy::SelectWhenSelected
        );
    }
}

#[test]
fn switching_chapter_ink_preserves_edge_identity_provenance_and_user_links() {
    let seed = model::build_initial_study_workspace();
    let mut graph = seed.store.graph().clone();
    let mut layout = StudyLayout::new(seed.root_id);
    let chapters: Vec<_> = graph.edges.keys().copied().collect();
    assert_eq!(chapters.len(), 5);
    let first = graph.edges.get_mut(&chapters[0]).unwrap();
    first.data.attachments.push(model::EdgeAttachment {
        citation: "p. 12".into(),
        ..Default::default()
    });
    let a = first.target;
    let b = graph.edges[&chapters[1]].target;
    let user = graph.add_edge(Edge::between_nodes(a, b).with_label("related"));
    let mut store = StudyStore::new(graph.clone());
    for preset in &StudyPreset::all()[1..] {
        layout.set_preset(preset);
        assert!(matches!(
            store.apply_presentation(&[], Some(&layout)),
            Ok(ApplyOutcome::Applied(_))
        ));
        for id in &chapters {
            let mut expected = graph.edges[id].clone();
            expected.hidden = true;
            assert_eq!(store.graph().edges[id], expected);
        }
        assert_eq!(store.graph().edges[&user], graph.edges[&user]);
        assert!(store.undo());
        assert_eq!(store.graph().edges, graph.edges);
    }
}

#[test]
fn deleting_the_second_chapter_keeps_its_branch_color_or_hidden_study_style() {
    use jellyflow::{TrunkStyleAccumulator, ViewEdgeId};
    for preset in StudyPreset::all()
        .iter()
        .filter(|p| matches!(p.slug, "study" | "balanced" | "midnight"))
    {
        let mut graph = model::StudyGraph::new();
        let root = graph.add_node(topic(1, 40., 180.));
        let mut chapter = |n, y| {
            graph.add_node(
                topic(n, 420., y)
                    .with_is_container(true)
                    .with_branch_parent(root, n as i64),
            )
        };
        chapter(2, 50.);
        let second = chapter(3, 290.);
        let mut store = StudyStore::new(graph);
        let mut profile = CanvasMode::Mindmap.profile(&preset.theme);
        profile.motion.exit_ghost.enabled = true;
        let mut engine = CanvasEngine::new(profile);
        let mut paint = |store: &StudyStore| {
            let mount = engine.begin_frame(store, SCREEN);
            engine.finish_frame(store, mount, [])
        };
        let live = paint(&store);
        let mut groups = TrunkStyleAccumulator::new();
        let palette = preset.appearance().theme.edges;
        for item in &live.edge_plan.resting_edges {
            let target = EdgeStyleTarget::from_edge_item(item, &live.presentation);
            groups.record_edge_item(
                item,
                model::edge_style(&store, &preset.theme, target),
                palette.structural,
                2.,
            );
        }
        store.document_mut().delete([second], []);
        let gone = paint(&store);
        groups.retain_frame_exits(&gone);
        let item = gone
            .exiting_edges
            .iter()
            .find(|item| item.view_edge == ViewEdgeId::Structural(second))
            .unwrap();
        let overrides =
            model::edge_style(&store, &preset.theme, EdgeStyleTarget::ExitingEdge { item });
        let exit = groups.exiting_edge_input(item, overrides, 1., 2.);
        if preset.slug == "study" {
            assert_eq!(exit.style.opacity, Some(0.));
        } else {
            assert_eq!(
                exit.style.color,
                Some(model::color(preset.theme.resolve_branch_color(1)))
            );
        }
    }
}
