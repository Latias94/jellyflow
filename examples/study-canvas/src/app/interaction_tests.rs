use super::*;
use gpui_kit::{EntityInputHandler as _, Focusable as _, Keystroke, TestAppContext};
use jellyflow::{
    BranchLayoutMode, BranchSide, CanvasSize, ChangeBatch, DropCommitOutcome, DropPreview,
    DropRequest,
};
use jellyflow::{CanvasRect, ViewInsets, ViewRect, ViewSize};

fn with_workspace(
    cx: &mut TestAppContext,
    test: impl FnOnce(&mut StudyCanvasWorkspace, &mut Window, &mut Context<StudyCanvasWorkspace>),
) {
    cx.update(gpui_kit::init);
    cx.add_empty_window().update(|window, cx| {
        let app = cx.new(|cx| {
            StudyCanvasWorkspace::new(
                WorkspaceKind::Clusters,
                DemoState::Full,
                &StudyPreset::all()[1],
                window,
                cx,
            )
        });
        app.update(cx, |app, cx| test(app, window, cx));
    });
}

#[gpui_kit::test]
fn composing_inputs_own_shortcuts_before_search_or_canvas(cx: &mut TestAppContext) {
    with_workspace(cx, |app, window, cx| {
        let count = app.store.read(cx).node_count();
        let id = app.root_id;
        app.begin_title_edit(id, window, cx);
        for input in [
            app.title_input.clone(),
            app.note_input.clone(),
            app.search_input.clone(),
        ] {
            let searching = input == app.search_input;
            if searching {
                app.toggle_search(window, cx);
            }
            input.update(cx, |input, cx| {
                input.focus(window, cx);
                input.replace_and_mark_text_in_range(None, "拼", None, window, cx);
            });
            for key in ["ctrl-f", "enter", "escape", "ctrl-z"] {
                app.on_shortcut(&Keystroke::parse(key).unwrap(), window, cx);
                assert!(input.read(cx).is_composing());
                assert!(input.read(cx).focus_handle(cx).is_focused(window));
                assert_eq!(app.search.is_some(), searching);
                assert_eq!(app.edit.active, (!searching).then_some(id));
                assert_eq!(app.store.read(cx).node_count(), count);
            }
            input.update(cx, |input, cx| input.unmark_text(window, cx));
        }
    });
}

#[gpui_kit::test]
fn search_and_theme_changes_preserve_conflicting_card_inputs(cx: &mut TestAppContext) {
    with_workspace(cx, |app, window, cx| {
        let id = app.root_id;
        app.begin_title_edit(id, window, cx);
        app.title_input
            .update(cx, |input, cx| input.set_value("My title", window, cx));
        app.note_input
            .update(cx, |input, cx| input.set_value("My note", window, cx));
        app.on_shortcut(&Keystroke::parse("ctrl-f").unwrap(), window, cx);
        assert!(app.search.is_some());
        assert_eq!(
            app.edit.drafts[&id].note.phase(),
            jellyflow::EditPhase::Suspended
        );
        app.toggle_search(window, cx);
        app.begin_title_edit(id, window, cx);
        app.store.update(cx, |store, _| {
            store
                .document_mut()
                .update_node_data(id, |c| c.note = "Remote note".into())
                .unwrap();
        });
        app.finish_title_edit(EditExitMode::Commit, window, cx);
        assert_eq!(app.edit.active, Some(id));
        assert!(app.status_banner.contains("Conflict"));
        app.switch_preset(StudyPreset::midnight_dark(), window, cx);
        assert_eq!(app.edit.active, None);
        app.begin_title_edit(id, window, cx);
        assert!(app.status_banner.contains("Conflict"));
        assert_eq!(app.title_input.read(cx).value().as_ref(), "My title");
        assert_eq!(app.note_input.read(cx).value().as_ref(), "My note");
        assert_eq!(
            app.store.read(cx).card(id).unwrap().data.note,
            "Remote note"
        );
    });
}

#[gpui_kit::test]
fn palette_and_same_skeleton_preset_preserve_escape_return(cx: &mut TestAppContext) {
    with_workspace(cx, |app, window, cx| {
        let root = app.root_id;
        let target = app
            .store
            .read(cx)
            .graph()
            .nodes
            .values()
            .find(|n| n.is_container)
            .unwrap()
            .id;
        let before = app.canvas.update(cx, |canvas, cx| {
            let store = app.store.read(cx);
            let mut engine = canvas.engine_mut();
            assert!(engine.set_view_collapsed(store, root, Some(true)));
            let mount = engine.begin_frame(store, ViewSize::new(640., 420.));
            engine.finish_frame(store, mount, []);
            engine.viewport()
        });
        assert!(app.reveal(target, None, false, cx));
        assert!(!app.canvas.read(cx).engine().view().is_collapsed(root));
        assert_ne!(app.canvas.read(cx).viewport(), before);
        app.switch_preset(StudyPreset::midnight_dark(), window, cx);
        assert!(app.dark());
        app.swap_palette(StudyPreset::study_cards(), window, cx);
        assert!(!app.dark());
        assert!(!app.returns.is_empty());
        app.on_shortcut(&Keystroke::parse("escape").unwrap(), window, cx);
        assert!(app.returns.is_empty());
        let engine = app.canvas.read(cx).engine();
        assert!(engine.view().is_collapsed(root));
        assert_eq!(engine.viewport(), before);
    });
}

#[gpui_kit::test]
fn passage_index_rebuilds_once_per_document_revision(cx: &mut TestAppContext) {
    with_workspace(cx, |app, _, cx| {
        assert!(!app.rebuild_passage_index(cx));
        let old = app.indexed_passages;
        app.store.update(cx, |store, _| {
            *store = StudyStore::new(store.graph().clone())
        });
        assert!(app.rebuild_passage_index(cx));
        assert_ne!(app.indexed_passages.key, old.key);
        assert_eq!(app.indexed_passages.revisions, old.revisions);
        assert!(!app.rebuild_passage_index(cx));
        let excerpt = app.passages[0].excerpt_node(CanvasPoint::default());
        let id = excerpt.id;
        app.store.update(cx, |store, _| {
            store
                .document_mut()
                .transaction(|tx| tx.add_node_with_ports(excerpt, []))
                .unwrap();
        });
        assert!(app.rebuild_passage_index(cx));
        assert!(app.occurrences.cards[&0].contains(&id));
        assert!(!app.rebuild_passage_index(cx));
        app.store.update(cx, |store, _| {
            store
                .document_mut()
                .update_node_data(id, |card| {
                    *card = StudyCard::topic("Topic", "", AccentColor::Teal);
                })
                .unwrap();
        });
        assert!(app.rebuild_passage_index(cx));
        assert!(!app.occurrences.passages.contains_key(&id));
        assert!(!app.rebuild_passage_index(cx));
        app.store
            .update(cx, |store, _| assert!(store.document_mut().undo()));
        assert!(app.rebuild_passage_index(cx));
        assert!(app.occurrences.cards[&0].contains(&id));
        assert!(!app.rebuild_passage_index(cx));
    });
}

#[test]
fn inline_growth_uses_existing_gap_without_moving_other_branches() {
    let mut graph = Graph::new();
    let root = graph.add_node(chrome::new_topic(CanvasPoint::default()));
    let edited = graph
        .add_node(chrome::new_topic(CanvasPoint::new(480., -200.)).with_branch_parent(root, 0));
    let sibling =
        graph.add_node(chrome::new_topic(CanvasPoint::new(480., 200.)).with_branch_parent(root, 1));
    let mut layout = StudyLayout::new(root);
    layout.mode = ActiveLayout::Right;
    let mut store = StudyStore::new(graph.clone());
    let delta = drafts::edit_card(
        &mut store,
        edited,
        None,
        Some("Longer note"),
        &layout,
        |_| CanvasSize::new(256., 140.),
    )
    .unwrap();
    assert_eq!(delta, Some(CanvasPoint::default()));
    for id in [root, edited, sibling] {
        assert_eq!(store.graph().nodes[&id].pos, graph.nodes[&id].pos);
    }
}

#[test]
fn suspended_inputs_are_isolated_and_discard_is_explicit() {
    let seed = build_initial_study_workspace();
    let a = seed.root_id;
    let b = seed.focus_demo_id;
    let mut edit = CardEditor::default();
    let original = CardBaseline::new("A", "");
    assert_eq!(
        edit.begin(seed.store.document_key(), a, "A", ""),
        (original.clone(), false)
    );
    edit.finish(
        EditExitMode::Suspend,
        &CardBaseline::new("  草稿 ", "first note"),
    );
    assert_eq!(
        edit.begin(seed.store.document_key(), b, "B", ""),
        (CardBaseline::new("B", ""), false)
    );
    edit.finish(EditExitMode::Suspend, &CardBaseline::new("second", ""));
    let (draft, conflict) = edit.begin(seed.store.document_key(), a, "A", "");
    assert!(!conflict);
    assert_eq!(draft.title, "  草稿 ");
    assert_eq!(draft.note, "first note");
    assert_eq!(edit.drafts[&a].title.phase(), jellyflow::EditPhase::Active);
    edit.finish(EditExitMode::Discard, &draft);
    assert!(!edit.drafts.contains_key(&a));
    assert_eq!(
        edit.begin(seed.store.document_key(), a, "A", ""),
        (original, false)
    );
    assert_eq!(edit.drafts[&b].title.draft(), "second");
    assert!(!seed.store.document().can_undo());

    let replacement = StudyStore::new(seed.store.graph().clone());
    assert_eq!(
        edit.begin(replacement.document_key(), b, "Reloaded", ""),
        (CardBaseline::new("Reloaded", ""), false)
    );
}
#[test]
fn rejected_edit_keeps_inputs_for_retry_without_creating_history() {
    let mut seed = build_initial_study_workspace();
    let id = NodeId::new();
    let mut edit = CardEditor::default();
    edit.begin(seed.store.document_key(), id, "", "");
    let result = drafts::edit_card(
        &mut seed.store,
        id,
        Some("Unpublished"),
        Some("note"),
        &StudyLayout::new(seed.root_id),
        |_| unreachable!(),
    );
    assert!(result.is_err());
    edit.remember(&CardBaseline::new("Unpublished", "note"));
    assert_eq!(edit.active, Some(id));
    assert_eq!(edit.drafts[&id].title.draft(), "Unpublished");
    assert!(!seed.store.document().can_undo());
}

fn suspend_then_merge(values: CardBaseline) -> (StudyStore, NodeId, CardEditor) {
    let mut graph = Graph::new();
    let mut target = chrome::new_topic(CanvasPoint::default());
    target.data = StudyCard::topic("A", "Original", AccentColor::Indigo);
    let a = graph.add_node(target);
    let mut source = chrome::new_topic(CanvasPoint::new(320., 0.));
    source.data = StudyCard::topic("B", "Comment", AccentColor::Teal);
    let b = graph.add_node(source);
    let mut store = StudyStore::new(graph);
    let mut edit = CardEditor::default();
    let card = &store.card(a).unwrap().data;
    edit.begin(store.document_key(), a, &card.title, &card.note);
    edit.finish(EditExitMode::Suspend, &values);
    let request = DropRequest::new(
        DropPreview::new(DropIntent::MergeInto { target: a }, Some(a), None),
        vec![b],
        vec![b],
        CanvasPoint::default(),
        CanvasPoint::default(),
        None,
        ChangeBatch::default(),
    );
    assert!(matches!(
        store.handle_drop(request, &StudyLayout::new(a), None, |_| CanvasSize::new(
            192., 96.
        )),
        DropCommitOutcome::Committed { .. }
    ));
    assert_eq!(store.card(a).unwrap().data.note, "Original · B: Comment");
    (store, a, edit)
}

fn commit_inputs(store: &mut StudyStore, edit: &mut CardEditor, values: &mut CardBaseline) -> bool {
    let id = edit.active.unwrap();
    if !edit.prepare_commit(&store.card(id).unwrap().data, values) {
        return false;
    }
    let (title, note) = edit.changes(values);
    drafts::edit_card(store, id, title, note, &StudyLayout::new(id), |_| {
        CanvasSize::new(192., 96.)
    })
    .unwrap();
    edit.finish(EditExitMode::Commit, values);
    true
}

#[test]
fn untouched_suspend_keeps_the_entire_merged_note() {
    let (mut store, id, mut edit) = suspend_then_merge(CardBaseline::new("A", "Original"));
    assert!(edit.drafts.is_empty());
    let card = &store.card(id).unwrap().data;
    let (mut values, conflict) = edit.begin(store.document_key(), id, &card.title, &card.note);
    assert!(!conflict);
    assert_eq!(values.note, "Original · B: Comment");
    let revisions = store.document().revisions();
    assert!(commit_inputs(&mut store, &mut edit, &mut values));
    assert_eq!(store.document().revisions(), revisions);
    assert_eq!(store.card(id).unwrap().data.note, "Original · B: Comment");
}

#[test]
fn title_only_draft_adopts_merged_note_and_patches_only_title() {
    let (mut store, id, mut edit) = suspend_then_merge(CardBaseline::new("Revised", "Original"));
    assert!(!edit.drafts[&id].note.is_dirty());
    let card = &store.card(id).unwrap().data;
    let (mut values, conflict) = edit.begin(store.document_key(), id, &card.title, &card.note);
    assert!(!conflict);
    assert_eq!(values.note, "Original · B: Comment");
    assert_eq!(edit.changes(&values), (Some("Revised"), None));
    assert!(commit_inputs(&mut store, &mut edit, &mut values));
    let card = &store.card(id).unwrap().data;
    assert_eq!(card.title, "Revised");
    assert_eq!(card.note, "Original · B: Comment");
}

#[test]
fn merged_note_conflict_requires_confirmation_or_discard() {
    for discard in [false, true] {
        let (mut store, id, mut edit) = suspend_then_merge(CardBaseline::new("A", "My note"));
        let card = &store.card(id).unwrap().data;
        let (mut values, conflict) = edit.begin(store.document_key(), id, &card.title, &card.note);
        assert!(conflict);
        assert_eq!(values.note, "My note");
        let revisions = store.document().revisions();
        assert!(!commit_inputs(&mut store, &mut edit, &mut values));
        assert_eq!(store.document().revisions(), revisions);
        assert_eq!(store.card(id).unwrap().data.note, "Original · B: Comment");
        assert_eq!(edit.active, Some(id));
        assert_eq!(edit.drafts[&id].note.baseline(), "Original · B: Comment");
        assert_eq!(edit.drafts[&id].note.draft(), "My note");
        if discard {
            edit.finish(EditExitMode::Discard, &values);
            assert_eq!(store.card(id).unwrap().data.note, "Original · B: Comment");
        } else {
            assert!(commit_inputs(&mut store, &mut edit, &mut values));
            assert_eq!(store.card(id).unwrap().data.note, "My note");
        }
        assert!(edit.drafts.is_empty());
    }
}

#[test]
fn concurrent_note_change_while_editor_is_open_survives_title_commit() {
    let (mut store, id, mut edit) = suspend_then_merge(CardBaseline::new("Revised", "Original"));
    let card = &store.card(id).unwrap().data;
    let (mut values, conflict) = edit.begin(store.document_key(), id, &card.title, &card.note);
    assert!(!conflict);
    store
        .document_mut()
        .transaction(|tx| tx.update_node_data(id, |card| card.note.push_str(" · More")))
        .unwrap();
    assert!(commit_inputs(&mut store, &mut edit, &mut values));
    let card = &store.card(id).unwrap().data;
    assert_eq!(card.title, "Revised");
    assert_eq!(card.note, "Original · B: Comment · More");
}

#[test]
fn live_conflict_rebases_untouched_input_and_rechecks_each_retry() {
    let id = NodeId::new();
    let document = StudyStore::new(Graph::new()).document_key();
    let mut edit = CardEditor::default();
    let (mut values, _) = edit.begin(document, id, "A", "Original");
    values.title = "My title".into();
    let mut current = StudyCard::topic("Other title", "New note", AccentColor::Teal);
    assert!(!edit.prepare_commit(&current, &mut values));
    assert_eq!(values.note, "New note");
    assert_eq!(edit.changes(&values), (Some("My title"), None));
    current.title = "Third title".into();
    assert!(!edit.prepare_commit(&current, &mut values));
    edit.finish(EditExitMode::Suspend, &values);
    let (values, conflict) = edit.begin(document, id, "My title", "Newest note");
    assert!(!conflict);
    assert_eq!(edit.changes(&values), (None, None));
    edit.finish(EditExitMode::Suspend, &values);
    assert!(edit.drafts.is_empty());
}

#[test]
fn demo_lod_thresholds_allow_hysteresis_and_a_full_selected_card() {
    let p = CanvasMode::Mindmap.profile(&StudyPreset::study_cards().theme);
    assert!(p.scene.keep_selected_full_lod);
    assert_eq!(p.scene.lod_hysteresis, 0.04);
    let mut options = p.scene.layout_options(jellyflow::ViewSize::new(980., 700.));
    options.previous_lod = Some(NodeLod::Full);
    assert_eq!(options.resolve_lod(0.34), NodeLod::Compact);
    assert_eq!(options.resolve_lod(0.18), NodeLod::Overview);
    options.previous_lod = Some(NodeLod::Compact);
    assert_eq!(options.resolve_lod(0.40), NodeLod::Compact);
}

#[test]
fn collector_keeps_cursor_across_selection_and_falls_back_only_to_root() {
    let seed = build_initial_study_workspace();
    let root = seed.root_id;
    let mut graph = seed.store.graph().clone();
    let parent = graph.add_node(seed.passages[0].excerpt_node(CanvasPoint::default()));
    let child = graph.add_node(
        seed.passages[1]
            .excerpt_node(CanvasPoint::default())
            .with_branch_parent(parent, 0),
    );
    let mut pin = CollectorTarget::new(parent);
    pin.after_sibling = Some(child);
    let store = StudyStore::new(graph.clone());
    let mut engine = jellyflow::CanvasEngine::new(jellyflow::CanvasProfile::mindmap());
    engine.select_node(&store, Some(root));
    let cursor = editing::collector_for(&store, Some(pin), root).unwrap();
    assert_eq!(cursor, pin);
    assert_eq!(
        cursor
            .resolve(&store, &ActiveLayout::Right.policy())
            .unwrap()
            .index,
        1
    );
    graph.remove_node(parent);
    let store = StudyStore::new(graph.clone());
    assert_eq!(
        editing::collector_for(&store, Some(pin), root)
            .unwrap()
            .parent,
        root
    );
    graph.remove_node(root);
    assert!(editing::collector_for(&StudyStore::new(graph), Some(pin), root).is_none());
}
#[test]
fn merged_sources_support_multiple_placements_in_both_directions() {
    let p = build_initial_study_workspace().passages;
    let mut g = Graph::new();
    let mut a = p[0].excerpt_node(CanvasPoint::default());
    let b = p[1].excerpt_node(CanvasPoint::default());
    a.data.merge_source_card(&b.data);
    let a = g.add_node(a);
    let b = g.add_node(b);
    let index = Occurrences::index(&g, &p);
    assert_eq!(index.cards[&1], [a, b].into());
    assert_eq!(index.passages[&a], [0, 1].into());
    g.remove_node(a);
    let index = Occurrences::index(&g, &p);
    assert!(!index.cards.contains_key(&0));
    assert_eq!(index.cards[&1], [b].into());
}
#[test]
fn chapter_drop_appends_below_measured_members_in_one_undo_step() {
    let passage = &build_initial_study_workspace().passages[0];
    let mut graph = Graph::new();
    let frame = graph.add_node(
        chrome::new_topic(CanvasPoint::new(50., 70.))
            .with_is_container(true)
            .with_fixed_size(CanvasSize::new(320., 320.)),
    );
    let member =
        graph.add_node(chrome::new_topic(CanvasPoint::new(74., 130.)).with_container(frame));
    let mut store = StudyStore::new(graph.clone());
    let mut layout = StudyLayout::new(frame);
    layout.sizes.insert(member, CanvasSize::new(256., 123.));
    let pending = PendingExcerpt::new(passage, |_| CanvasSize::new(256., 93.));
    let id = pending.spec.id;
    let request = DropRequest::new(
        DropPreview::new(
            DropIntent::InsideContainer { container: frame },
            Some(frame),
            None,
        ),
        vec![],
        vec![],
        CanvasPoint::default(),
        CanvasPoint::default(),
        Some(passage.id.clone()),
        ChangeBatch::default(),
    );
    assert!(matches!(
        store.handle_drop(request, &layout, Some(pending), |_| panic!(
            "measured twice"
        )),
        DropCommitOutcome::Committed { .. }
    ));
    let node = store.card(id).unwrap();
    assert_eq!(node.container, Some(frame));
    assert_eq!(node.pos, CanvasPoint::new(74., 130. + 123. + 16.));
    assert!(store.document_mut().undo());
    assert_eq!(store.graph(), &graph);
}

#[test]
fn summary_shape_is_independent_of_branch_color_mode() {
    let mut theme = StudyPreset::study_cards().theme.clone();
    theme.skeleton.summary_bracket_shape = jellyflow::SummaryBracketShape::StraightBar;
    for mode in [CanvasMode::Mindmap, CanvasMode::SpatialHypertext] {
        assert_eq!(
            mode.profile(&theme).scene.summary_bracket_shape,
            theme.skeleton.summary_bracket_shape
        );
    }
}

#[test]
fn premeasured_drag_commits_the_preview_identity_and_position() {
    let p = &build_initial_study_workspace().passages[0];
    let mut g = Graph::new();
    let parent = g.add_node(chrome::new_topic(CanvasPoint::new(50., 60.)));
    let mut store = StudyStore::new(g);
    let layout = StudyLayout::new(parent);
    let pending = PendingExcerpt::new(p, |n| {
        assert!(!n.data.note.is_empty());
        CanvasSize::new(256., 213.)
    });
    let spec = pending.spec.clone();
    assert_eq!(spec.sizing, jellyflow::NodeSizing::fixed_width(256.));
    let side = BranchSide::Right;
    let plan = plan_mindmap_command(
        &store,
        &layout.mode.policy(),
        &layout.geometry(),
        &mut LayoutScratch::default(),
        &MindmapCommand::InsertChild {
            parent,
            new_node: spec.clone(),
            side: Some(side),
        },
    )
    .unwrap();
    let preview = DropPreview::new(DropIntent::AsChild { parent, side }, Some(parent), None);
    let request = DropRequest::new(
        preview,
        vec![],
        vec![],
        CanvasPoint::default(),
        CanvasPoint::default(),
        Some(p.id.clone()),
        ChangeBatch::default(),
    );
    assert!(matches!(
        store.handle_drop(request, &layout, Some(pending), |_| panic!(
            "measured twice"
        )),
        DropCommitOutcome::Committed { .. }
    ));
    let node = store.card(spec.id).unwrap();
    assert_eq!(node.data.note, "Excerpted via cross-pane drag");
    assert_eq!(node.pos, plan.preview_positions[&spec.id]);
    assert_eq!(node.sizing, spec.sizing);
}
#[test]
fn growing_an_edited_child_preserves_its_screen_anchor_and_undo_is_atomic() {
    let mut graph = Graph::new();
    let root = graph.add_node(chrome::new_topic(CanvasPoint::default()));
    let mut children = vec![];
    let mut layout = StudyLayout::new(root);
    layout.mode = ActiveLayout::Right;
    for i in 0..3 {
        let id =
            graph.add_node(chrome::new_topic(CanvasPoint::default()).with_branch_parent(root, i));
        layout.sizes.insert(id, CanvasSize::new(192., 64.));
        children.push(id);
    }
    let changes = layout.layout_changes(&graph, None, None).unwrap();
    crate::model::apply_geometry_changes(&mut graph, changes);
    let mut store = StudyStore::new(graph.clone());
    let id = children[0];
    let mut engine =
        jellyflow::CanvasEngine::new(CanvasMode::Mindmap.profile(&layout.preset.theme));
    engine.fit_view(&store, jellyflow::ViewSize::new(760., 520.), 36., None);
    let before = engine
        .viewport()
        .screen_point_for_canvas(graph.nodes[&id].pos)
        .unwrap();
    let delta = drafts::edit_card(
        &mut store,
        id,
        Some("Revised"),
        Some("Long note"),
        &layout,
        |_| CanvasSize::new(192., 240.),
    )
    .unwrap()
    .unwrap();
    engine.sync(&store);
    engine.compensate_world_shift(delta);
    assert_eq!(
        engine
            .viewport()
            .screen_point_for_canvas(store.graph().nodes[&id].pos)
            .unwrap(),
        before
    );
    assert!(store.document_mut().undo());
    assert_eq!(store.graph(), &graph);
    assert!(!store.document().can_undo());
}

#[test]
fn skeleton_directions_and_palette_change_are_independent() {
    let seed = build_initial_study_workspace();
    let mut layout = StudyLayout::new(seed.root_id);
    let mut preset = StudyPreset::study_cards().clone();
    for (mode, expected) in [
        (BranchLayoutMode::Right, ActiveLayout::Right),
        (BranchLayoutMode::Left, ActiveLayout::Left),
        (BranchLayoutMode::Bilateral, ActiveLayout::Bilateral),
        (BranchLayoutMode::TopDown, ActiveLayout::TopDown),
    ] {
        preset.theme.skeleton.layout = jellyflow_mindmap::MindmapLayout::from_branch_mode(mode);
        layout.set_preset(&preset);
        assert_eq!(layout.mode, expected);
        assert_eq!(
            CanvasMode::Mindmap.profile(&preset.theme).drop.orientation,
            mode
        );
    }
    layout.set_preset(&StudyPreset::all()[5]);
    assert!(matches!(layout.mode, ActiveLayout::Radial(_)));
    let skeleton = layout.preset.theme.skeleton.clone();
    let mut graph = seed.store.graph().clone();
    let offset = CanvasPoint::new(15., 27.);
    graph
        .nodes
        .get_mut(&seed.focus_demo_id)
        .unwrap()
        .branch_offset = offset;
    let store = StudyStore::new(graph);
    layout
        .sizes
        .insert(seed.root_id, CanvasSize::new(252., 104.));
    layout.swap_palette(StudyPreset::study_cards());
    assert_eq!(layout.preset.theme.skeleton, skeleton);
    assert_eq!(layout.sizes.len(), 1);
    assert_eq!(
        store.graph().nodes[&seed.focus_demo_id].branch_offset,
        offset
    );
    assert!(!store.document().can_undo());
}

#[test]
fn fit_avoids_minimap_on_both_aspect_ratios_without_accumulating_padding() {
    let viewport = ViewSize::new(840., 640.);
    let panel = ViewRect::new(
        jellyflow::ViewPoint::new(630., 490.),
        ViewSize::new(192., 132.),
    );
    let base = ViewInsets::new(8., 12., 18., 16.);
    for (w, h) in [(1400., 500.), (410., 1200.)] {
        let bounds = CanvasRect::new(
            CanvasPoint::new(-55., 80.),
            jellyflow::CanvasSize::new(w, h),
        );
        let transform = jellyflow::fit_viewport_avoiding_panel(
            bounds,
            viewport,
            base,
            Some(panel),
            24.,
            0.01,
            5.,
            Default::default(),
        )
        .unwrap();
        let corner = transform
            .screen_point_for_canvas(CanvasPoint::new(bounds.right(), bounds.bottom()))
            .unwrap();
        assert!(corner.x <= panel.origin.x || corner.y <= panel.origin.y);
    }
}
#[test]
fn escape_defers_return_to_drag_then_native_selection() {
    let mut stack = vec![1];
    for (gesture, pending, text) in [
        (true, false, true),
        (false, true, true),
        (false, false, true),
        (false, false, false),
    ] {
        if crate::workspaces::can_restore(gesture, pending, || {
            assert!(!gesture && !pending);
            text
        }) {
            stack.pop();
        }
        assert_eq!(stack.is_empty(), !text);
    }
}

#[test]
fn fitted_study_chapters_clear_the_minimap() {
    let seed = build_initial_study_workspace();
    let mut store = seed.store;
    let layout = StudyLayout::new(seed.root_id);
    let changes = layout.layout_changes(store.graph(), None, None).unwrap();
    store.document_mut().apply_changes(&changes).unwrap();
    let mut e = jellyflow::CanvasEngine::new(CanvasMode::Mindmap.profile(&layout.preset.theme));
    let size = ViewSize::new(840., 760.);
    e.fit_view(&store, size, 24., None);
    let m = e.begin_frame(&store, size);
    e.finish_frame(
        &store,
        m,
        store
            .graph()
            .nodes
            .values()
            .filter(|n| !n.is_container)
            .map(|n| {
                jellyflow::NodeMeasurement::new(
                    n.id,
                    n.sizing
                        .resolve(None, layout.mode.policy().default_card_size),
                    jellyflow::PortMeasurement::Unreported,
                )
            }),
    );
    let panel = e.minimap_panel_rect().unwrap();
    let bounds = e.view().content_bounds(&store, false).unwrap();
    e.fit_bounds_avoiding_panel(bounds, size, Some(panel), 24., None);
    let m = e.begin_frame(&store, size);
    let f = e.finish_frame(&store, m, []);
    let chapters: Vec<_> = f.backdrop_nodes.iter().filter(|n| n.is_container).collect();
    assert_eq!(chapters.len(), 4);
    for node in chapters {
        let r = node.screen_rect();
        assert!(
            r.origin.x + r.size.width <= panel.origin.x
                || r.origin.y + r.size.height <= panel.origin.y
        );
    }
}

#[gpui_kit::test]
fn wrap_parents_free_cards_in_one_step_and_selects_the_parent(cx: &mut TestAppContext) {
    with_workspace(cx, |app, window, cx| {
        let (a, b) = app.store.update(cx, |store, _| {
            let doc = store.document_mut();
            let a = doc
                .add_node(chrome::new_topic(CanvasPoint::new(1200., 0.)))
                .unwrap();
            let b = doc
                .add_node(chrome::new_topic(CanvasPoint::new(1200., 200.)))
                .unwrap();
            doc.clear_history();
            (a, b)
        });
        let before = app.store.read(cx).graph().clone();
        app.canvas.update(cx, |c, cx| {
            c.sync_now(cx);
            c.select_nodes([a, b], cx);
        });
        app.selected_action(chrome::StudyAction::WrapSelection, window, cx);
        let selection = app.canvas.read(cx).selection();
        assert_eq!(selection.nodes.len(), 1, "{}", app.status_banner);
        let parent = *selection.nodes.first().unwrap();
        let graph = app.store.read(cx).graph();
        assert!(!graph.nodes[&parent].is_container);
        for child in [a, b] {
            assert_eq!(graph.nodes[&child].branch_parent, Some(parent));
            assert_eq!(graph.nodes[&child].container, None);
        }
        app.canvas.update(cx, |c, cx| {
            assert!(c.undo(window, cx));
        });
        assert_eq!(app.store.read(cx).graph(), &before);
        assert!(!app.store.read(cx).document().can_undo());
    });
}

#[gpui_kit::test]
fn outline_delete_then_undo_and_redo_keeps_keyboard_focus(cx: &mut TestAppContext) {
    with_workspace(cx, |app, window, cx| {
        let id = app
            .store
            .read(cx)
            .graph()
            .nodes
            .values()
            .find(|n| n.container.is_some())
            .unwrap()
            .id;
        app.canvas.update(cx, |canvas, cx| {
            canvas.sync_now(cx);
            canvas.select_node(Some(id), cx);
        });
        app.active_node = Some(id);
        window.focus(&app.outline_focus, cx);
        for (key, present) in [
            ("delete", false),
            ("ctrl-z", true),
            ("ctrl-shift-z", false),
            ("ctrl-z", true),
            ("ctrl-y", false),
        ] {
            app.on_shortcut(&Keystroke::parse(key).unwrap(), window, cx);
            assert_eq!(
                app.store.read(cx).graph().nodes.contains_key(&id),
                present,
                "{key}"
            );
            assert!(app.outline_focus.is_focused(window), "{key}");
        }
    });
}

#[gpui_kit::test]
fn layout_rejection_and_history_keep_orientation_in_sync(cx: &mut TestAppContext) {
    with_workspace(cx, |app, window, cx| {
        app.apply_mindmap_layout(ActiveLayout::Bilateral, false, window, cx);
        let before = app.store.read(cx).graph().clone();
        app.store.update(cx, |s, _| {
            s.document_mut()
                .set_policy(jellyflow::GraphPolicy::read_only())
        });
        app.apply_mindmap_layout(ActiveLayout::TopDown, true, window, cx);
        assert_eq!(app.store.read(cx).graph(), &before);
        assert_eq!(app.layout.borrow().mode, ActiveLayout::Bilateral);
        assert_eq!(
            app.canvas.read(cx).profile().drop.orientation,
            BranchLayoutMode::Bilateral
        );
        app.store
            .update(cx, |s, _| s.document_mut().set_policy(Default::default()));
        app.apply_mindmap_layout(ActiveLayout::TopDown, true, window, cx);
        assert_eq!(app.layout.borrow().mode, ActiveLayout::TopDown);
        for (redo, mode) in [
            (false, ActiveLayout::Bilateral),
            (true, ActiveLayout::TopDown),
        ] {
            app.canvas.update(cx, |c, cx| {
                if redo {
                    c.redo(window, cx)
                } else {
                    c.undo(window, cx)
                }
            });
            app.sync_presentation(window, cx);
            assert_eq!(
                app.canvas.read(cx).profile().drop.orientation,
                mode.orientation()
            );
            assert_eq!(app.layout.borrow().mode, mode);
            if !redo {
                assert_eq!(app.store.read(cx).graph(), &before);
            }
        }
    });
}

#[gpui_kit::test]
fn ortho_roundtrip_preserves_authored_routes_and_new_edge_default(cx: &mut TestAppContext) {
    with_workspace(cx, |app, window, cx| {
        let (source, target) = app.store.update(cx, |s, _| {
            let id = *s.graph().edges.keys().next().unwrap();
            let route = s.graph().edges[&id].route;
            s.document_mut()
                .set_edge_route(id, route, Some(vec![CanvasPoint::new(180., -50.)]))
                .unwrap();
            let a = s
                .document_mut()
                .add_node(chrome::new_topic(CanvasPoint::new(1200., 0.)))
                .unwrap();
            let b = s
                .document_mut()
                .add_node(chrome::new_topic(CanvasPoint::new(1500., 0.)))
                .unwrap();
            s.document_mut().clear_history();
            (a, b)
        });
        app.canvas.update(cx, |c, cx| c.sync_now(cx));
        let original = app.store.read(cx).graph().edges.clone();
        app.toggle_obstacle_routing(cx);
        assert!(
            app.store.read(cx).routing_enabled(),
            "{}",
            app.status_banner
        );
        app.canvas.update(cx, |c, cx| {
            c.undo(window, cx);
        });
        assert!(!app.store.read(cx).routing_enabled());
        assert_eq!(app.store.read(cx).graph().edges, original);
        app.canvas.update(cx, |c, cx| {
            c.redo(window, cx);
        });
        assert!(app.store.read(cx).routing_enabled());
        let new = app.store.update(cx, |s, _| {
            s.document_mut()
                .connect_nodes(source, target, EdgeKind::Reference)
                .unwrap()
                .0
        });
        assert_eq!(
            app.store.read(cx).graph().edges[&new].route,
            EdgeRoute::orthogonal()
        );
        app.toggle_obstacle_routing(cx);
        let current = &app.store.read(cx).graph().edges;
        for (id, e) in original {
            assert_eq!(current[&id], e);
        }
        assert_eq!(current[&new].route, EdgeRoute::reference_link());
    });
}

#[gpui_kit::test]
fn chained_peek_escape_and_commit_preserve_the_original_return_point(cx: &mut TestAppContext) {
    with_workspace(cx, |app, window, cx| {
        let root = app.root_id;
        let graph = app.store.read(cx).graph();
        let chapter = graph.nodes.values().find(|n| n.is_container).unwrap().id;
        let member = graph
            .nodes
            .values()
            .find(|n| n.container.is_some())
            .unwrap()
            .id;
        let before = app.canvas.update(cx, |c, cx| {
            let store = app.store.read(cx);
            let mut engine = c.engine_mut();
            engine.set_focus_root(store, Some(root));
            engine.set_view_collapsed(store, root, Some(true));
            engine.select_node(store, Some(root));
            let mount = engine.begin_frame(store, ViewSize::new(640., 420.));
            engine.finish_frame(store, mount, []);
            engine.viewport()
        });
        app.passage = Some(0);
        for commit in [false, true] {
            assert!(app.preview(chapter, cx));
            assert!(!app.canvas.read(cx).engine().view().is_collapsed(root));
            assert!(app.preview(member, cx));
            assert!(app.canvas.read(cx).is_peek_reveal_active());
            assert!(app.returns.is_empty());
            if commit {
                app.on_shortcut(&Keystroke::parse("enter").unwrap(), window, cx);
                assert!(!app.returns.is_empty());
                assert_eq!(app.canvas.read(cx).selection().nodes, [member].into());
            }
            app.on_shortcut(&Keystroke::parse("escape").unwrap(), window, cx);
            let engine = app.canvas.read(cx).engine();
            assert!(!engine.is_peek_reveal_active());
            assert_eq!(engine.viewport(), before);
            assert_eq!(engine.view().focus_root(), Some(root));
            assert!(engine.view().is_collapsed(root));
            assert_eq!(engine.view().selection().nodes, [root].into());
            assert!(!engine.can_navigate_back() && !engine.can_navigate_forward());
            assert_eq!(app.passage, Some(0));
            assert!(app.returns.is_empty());
        }
    });
}

#[gpui_kit::test]
fn search_arrows_preview_and_close_restores_without_committing(cx: &mut TestAppContext) {
    with_workspace(cx, |app, window, cx| {
        let before = app.canvas.update(cx, |c, cx| {
            let store = app.store.read(cx);
            let mut engine = c.engine_mut();
            let mount = engine.begin_frame(store, ViewSize::new(640., 420.));
            engine.finish_frame(store, mount, []);
            engine.viewport()
        });
        for commit in [false, true] {
            app.toggle_search(window, cx);
            app.search_input
                .update(cx, |input, cx| input.set_value("a", window, cx));
            app.refresh_search(cx);
            let down = Keystroke::parse("down").unwrap();
            app.on_shortcut(&down, window, cx);
            let first = app.peek.as_ref().unwrap().node;
            app.on_shortcut(&down, window, cx);
            let second = app.peek.as_ref().unwrap().node;
            assert_ne!(first, second);
            assert!(
                app.search_input
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window)
            );
            assert!(app.returns.is_empty());
            if commit {
                app.jump_to_search_hit(window, cx);
                assert_eq!(app.revealed.get(), Some(second));
                assert!(app.return_from_reveal(cx));
            } else {
                app.toggle_search(window, cx);
            }
            assert!(app.search.is_none() && app.peek.is_none() && app.returns.is_empty());
            assert_eq!(app.canvas.read(cx).viewport(), before);
            assert!(!app.canvas.read(cx).engine().can_navigate_back());
        }
    });
}

#[gpui_kit::test]
fn atomic_fold_helper_and_f_shortcut_compact_in_one_step(cx: &mut TestAppContext) {
    with_workspace(cx, |app, window, cx| {
        let root = app.root_id;
        app.apply_mindmap_layout(ActiveLayout::Right, false, window, cx);
        let branch = app.store.update(cx, |store, _| {
            let doc = store.document_mut();
            let branch = doc
                .add_node(chrome::new_topic(CanvasPoint::default()).with_branch_parent(root, 100))
                .unwrap();
            let _sibling = doc
                .add_node(chrome::new_topic(CanvasPoint::default()).with_branch_parent(root, 101))
                .unwrap();
            for i in 0..4 {
                doc.add_node(
                    chrome::new_topic(CanvasPoint::default()).with_branch_parent(branch, i),
                )
                .unwrap();
            }
            branch
        });
        app.apply_mindmap_layout(ActiveLayout::Right, false, window, cx);
        app.canvas.update(cx, |canvas, cx| {
            canvas.select_node(Some(branch), cx);
        });
        window.focus(&app.canvas.read(cx).focus_handle(cx), cx);

        // Pressing `F` must fold and populate compacted resting overrides atomically in one step.
        app.on_shortcut(&Keystroke::parse("f").unwrap(), window, cx);
        {
            let engine = app.canvas.read(cx).engine();
            assert!(engine.view().is_collapsed(branch));
            assert!(!engine.view().view_layout_overrides().is_empty());
        }
        assert!(app.atomic_fold_events.contains(&(branch, true)));

        // Calling `toggle_fold` directly unfolds and clears overrides in one step.
        assert!(app.toggle_fold(branch, false, window, cx));
        {
            let engine = app.canvas.read(cx).engine();
            assert!(!engine.view().is_collapsed(branch));
            assert!(engine.view().view_layout_overrides().is_empty());
        }
    });
}
