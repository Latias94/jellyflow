use super::*;
#[test]
fn rename_from_overview_zooms_to_full_and_reflows_a_wrapped_title_in_one_undo() {
    let mut studio = Studio::new();
    let mut graph = studio.scene.store.graph().clone();
    graph.nodes.get_mut(&RIGHT).unwrap().sizing = NodeSizing::fixed_width(140.);
    let sibling = graph.add_node(
        StudyCard::excerpt(5)
            .with_branch_parent(ROOT, 20)
            .with_branch_side(BranchSide::Right),
    );
    studio.scene.store = StudyStore::new(graph);
    studio.scene.canvas.reduce_motion = true;
    studio.step(vec![]);
    studio.scene.apply_layout(StudyLayoutMode::Bilateral);
    studio.scene.store.clear_history();
    let initial = studio.scene.store.graph().clone();
    studio.scene.canvas.reduce_motion = false;
    studio.scene.canvas.zoom_by(0.1, None);
    assert_eq!(studio.scene.lod(), NodeLod::Overview);
    studio.scene.start_rename(RIGHT);
    assert!(studio.scene.canvas.engine.needs_tick());
    assert_eq!(studio.scene.canvas.editing_node(), None);
    for _ in 0..12 {
        studio.step(vec![]);
    }
    assert_eq!(studio.scene.lod(), NodeLod::Full);
    assert_eq!(studio.scene.canvas.editing_node(), Some(RIGHT));
    *studio.scene.rename.as_mut().unwrap().edit.draft_mut() =
        "A title that wraps across many lines ".repeat(9);
    studio.step(vec![key(Key::Enter, Modifiers::NONE)]);
    studio.step(vec![]);
    let scene = &studio.scene;
    let view = scene.canvas.engine.view();
    let renamed = view.node_rect(&scene.store, RIGHT).unwrap();
    let other = view.node_rect(&scene.store, sibling).unwrap();
    assert_ne!(
        scene.store.graph().nodes[&sibling].pos,
        initial.nodes[&sibling].pos
    );
    assert!(!renamed.intersects(other), "{renamed:?}, {other:?}");
    studio.undo_exactly_once(&initial);
}

#[test]
fn ime_commit_and_enter_keep_the_editor_live_until_the_next_confirm() {
    let mut studio = Studio::new();
    studio.scene.start_rename(ROOT);
    studio.step(vec![]);
    studio.step(vec![Event::Ime(egui::ImeEvent::Preedit {
        text: "go".into(),
        active_range_chars: None,
    })]);
    studio.step(vec![
        Event::Ime(egui::ImeEvent::Commit("語".into())),
        key(Key::Enter, Modifiers::NONE),
    ]);
    studio.step(vec![]);
    assert_eq!(studio.scene.canvas.editing_node(), Some(ROOT));
    assert!(studio.ctx.memory(|memory| memory.focused().is_some()));
    studio.step(vec![Event::Text("!".into())]);
    assert!(
        studio
            .scene
            .rename
            .as_ref()
            .unwrap()
            .edit
            .draft()
            .contains('!')
    );
    studio.step(vec![key(Key::Enter, Modifiers::NONE)]);
    assert_eq!(studio.scene.canvas.editing_node(), None);
    assert!(
        studio.scene.store.graph().nodes[&ROOT]
            .data
            .title
            .contains('!')
    );
    assert_eq!(studio.scene.store.graph().nodes.len(), 4);
}

#[test]
fn switching_presets_suspends_a_dirty_rename_until_resume() {
    let mut studio = Studio::new();
    let original = studio.scene.store.graph().nodes[&ROOT].data.title.clone();
    studio.draft("Keep my draft");
    studio.scene.set_preset(Preset::Organic);
    for _ in 0..3 {
        studio.step(vec![]);
        let edit = &studio.scene.rename.as_ref().unwrap().edit;
        assert_eq!(edit.phase(), EditPhase::Suspended);
        assert_eq!(edit.draft(), "Keep my draft");
        assert_eq!(studio.scene.canvas.editing_node(), None);
        assert_eq!(studio.scene.store.graph().nodes[&ROOT].data.title, original);
    }
    studio.click_label("Resume editing", false);
    for _ in 0..10 {
        studio.step(vec![]);
    }
    assert_eq!(studio.scene.canvas.editing_node(), Some(ROOT));
    studio.step(vec![Event::Text("!".into())]);
    let draft = studio.scene.rename.as_ref().unwrap().edit.draft();
    assert_eq!(draft.replace('!', ""), "Keep my draft");
    assert!(draft.contains('!'));
}

#[test]
fn concurrent_rename_keeps_both_titles_until_explicit_overwrite() {
    let mut studio = Studio::new();
    studio.draft("My title");
    studio
        .scene
        .store
        .update_node_data(ROOT, |card| card.title = "Live title".into())
        .unwrap();
    let mut output = studio.ctx.run_ui(RawInput::default(), |ui| {
        studio.scene.commit_rename(true, ui.painter());
    });
    output.textures_delta.clear();
    let edit = &studio.scene.rename.as_ref().unwrap().edit;
    assert_eq!(edit.draft(), "My title");
    assert_eq!(edit.conflict().map(String::as_str), Some("Live title"));
    assert_eq!(
        studio.scene.store.graph().nodes[&ROOT].data.title,
        "Live title"
    );
    studio.click_label("Overwrite live title", false);
    assert!(studio.scene.rename.is_none());
    assert_eq!(
        studio.scene.store.graph().nodes[&ROOT].data.title,
        "My title"
    );
    assert!(studio.scene.store.undo());
    assert_eq!(
        studio.scene.store.graph().nodes[&ROOT].data.title,
        "Live title"
    );
}

#[test]
fn deleted_card_draft_can_be_copied_before_discard() {
    let mut studio = Studio::new();
    studio.draft("  Unsaved words  ");
    studio.scene.store.delete([ROOT], []);
    let output = studio.click_label("Copy draft", false);
    assert!(output.platform_output.commands.iter().any(|cmd| {
        matches!(cmd, egui::OutputCommand::CopyText(text) if text == "  Unsaved words  ")
    }));
    assert_eq!(
        studio.scene.rename.as_ref().unwrap().edit.draft(),
        "  Unsaved words  "
    );
    assert_eq!(studio.scene.canvas.editing_node(), None);
    studio.click_label("Discard draft", false);
    assert!(studio.scene.rename.is_none());
}

#[test]
fn commit_then_new_preedit_keeps_the_commit_on_blur_or_cancel() {
    for blur in [true, false] {
        let mut studio = Studio::new();
        studio.draft("abc");
        let preedit = |text: &str| {
            Event::Ime(egui::ImeEvent::Preedit {
                text: text.into(),
                active_range_chars: None,
            })
        };
        studio.step(vec![preedit("yu")]);
        studio.step(vec![
            Event::Ime(egui::ImeEvent::Commit("语".into())),
            preedit("yan"),
        ]);
        assert!(
            studio
                .scene
                .rename
                .as_ref()
                .unwrap()
                .edit
                .draft()
                .contains("语yan")
        );
        if blur {
            let pos = pos2(200., 500.);
            studio.press(pos);
            studio.step(vec![button(pos, false)]);
        } else {
            studio.step(vec![preedit("")]);
        }
        assert_eq!(studio.scene.rename.as_ref().unwrap().edit.draft(), "abc语");
        assert!(!studio.scene.store.can_undo());
    }
}

#[test]
fn empty_toolbar_history_suspends_without_saving_on_blur() {
    for label in ["Undo", "Redo"] {
        let mut studio = Studio::new();
        let before = studio.scene.store.graph().clone();
        studio.render(vec![], true);
        assert!(
            studio
                .scene
                .canvas
                .engine
                .pending_viewport_settle_wake()
                .is_some()
        );
        studio.scene.start_rename(ROOT);
        assert_eq!(studio.scene.canvas.editing_node(), Some(ROOT));
        studio.render(vec![], true);
        studio.render(vec![Event::Text(" draft".into())], true);
        studio.click_label(label, true);
        let edit = &studio.scene.rename.as_ref().unwrap().edit;
        assert_eq!(edit.phase(), EditPhase::Suspended);
        assert!(edit.draft().contains("draft"));
        assert_eq!(studio.scene.store.graph(), &before);
        assert!(!studio.scene.store.can_undo());
    }
}

#[test]
fn same_frame_undo_redo_reconciles_a_suspended_draft_only_at_the_end() {
    let mut studio = Studio::new();
    let original = studio.scene.store.graph().nodes[&ROOT].data.title.clone();
    studio
        .scene
        .store
        .update_node_data(ROOT, |card| card.title = "Saved".into())
        .unwrap();
    studio.step(vec![]);
    studio.draft(&original);
    studio.scene.suspend_rename();
    studio.step(vec![]).response.request_focus();
    studio.step(vec![
        key(Key::Z, Modifiers::COMMAND),
        key(Key::Y, Modifiers::COMMAND),
    ]);
    let edit = &studio.scene.rename.as_ref().unwrap().edit;
    assert_eq!(edit.baseline(), "Saved");
    assert_eq!(edit.draft(), &original);
    assert!(edit.is_dirty());
    assert_eq!(edit.conflict(), None);
}

#[test]
fn toolbar_undo_and_redo_reconcile_instead_of_committing_on_blur() {
    let mut studio = Studio::new();
    let original = studio.scene.store.graph().nodes[&ROOT].data.title.clone();
    studio
        .scene
        .store
        .update_node_data(ROOT, |card| card.title = "Saved edit".into())
        .unwrap();
    studio.render(vec![], true);
    studio.scene.start_rename(ROOT);
    studio.render(vec![], true);
    studio.render(vec![Event::Text(" draft".into())], true);
    let draft = studio.scene.rename.as_ref().unwrap().edit.draft().clone();
    assert!(draft.contains("draft"));
    studio.click_label("Undo", true);
    let edit = &studio.scene.rename.as_ref().unwrap().edit;
    assert_eq!(edit.phase(), EditPhase::Suspended);
    assert_eq!(edit.draft(), &draft);
    assert_eq!(edit.conflict(), Some(&original));
    assert_eq!(studio.scene.store.graph().nodes[&ROOT].data.title, original);
    studio.click_label("Redo", true);
    let edit = &studio.scene.rename.as_ref().unwrap().edit;
    assert_eq!(edit.draft(), &draft);
    assert_eq!(edit.conflict(), None);
    assert_eq!(
        studio.scene.store.graph().nodes[&ROOT].data.title,
        "Saved edit"
    );
}

#[test]
fn clicking_away_commits_the_original_card_even_if_canvas_blurs_first() {
    for at in [pos2(790., 280.), pos2(200., 500.)] {
        let mut studio = Studio::new();
        let before = studio.scene.store.graph().clone();
        studio.scene.start_rename(ROOT);
        studio.step(vec![]);
        studio.step(vec![Event::Text("edited".into())]);
        studio.press(at);
        studio.step(vec![button(at, false)]);
        assert!(studio.scene.rename.is_none());
        assert!(
            studio.scene.store.graph().nodes[&ROOT]
                .data
                .title
                .contains("edited")
        );
        studio.undo_exactly_once(&before);
    }
}

#[test]
fn escape_cancels_pending_rename_then_filters_then_focus() {
    let mut studio = Studio::new();
    studio
        .scene
        .canvas
        .set_focus_root(&studio.scene.store, Some(ROOT));
    studio.scene.active_tag = Some("test".into());
    studio.scene.canvas.zoom_by(0.1, None);
    studio.scene.start_rename(RIGHT);
    let escape = || key(Key::Escape, Modifiers::NONE);
    studio.step(vec![escape()]);
    assert!(studio.scene.rename.is_none());
    assert!(studio.scene.active_tag.is_some());
    studio.step(vec![escape()]);
    assert!(studio.scene.active_tag.is_none());
    assert_eq!(studio.scene.canvas.engine.view().focus_root(), Some(ROOT));
    studio.step(vec![escape()]);
    assert_eq!(studio.scene.canvas.engine.view().focus_root(), None);
}

#[test]
fn escape_in_search_keeps_suspended_draft_until_discard() {
    let mut studio = Studio::new();
    studio.draft("unsaved title");
    studio.scene.suspend_rename();
    studio.render(vec![], true);
    studio.click_label("Filter cards…", true);
    studio.render(vec![Event::Text("find".into())], true);
    assert_eq!(studio.scene.search_query, "find");
    studio.render(vec![key(Key::Escape, Modifiers::NONE)], true);
    let edit = &studio.scene.rename.as_ref().unwrap().edit;
    assert_eq!(edit.phase(), EditPhase::Suspended);
    assert_eq!(edit.draft(), "unsaved title");
    studio.click_label("Discard draft", true);
    assert!(studio.scene.rename.is_none());
}
#[test]
fn preedit_then_blank_click_and_late_commit_preserve_confirmed_draft() {
    let mut studio = Studio::new();
    let initial = studio.scene.store.graph().clone();
    studio.draft("confirmed");
    studio.step(vec![Event::Ime(egui::ImeEvent::Preedit {
        text: "go".into(),
        active_range_chars: None,
    })]);
    assert!(
        studio
            .scene
            .rename
            .as_ref()
            .unwrap()
            .edit
            .draft()
            .contains("go")
    );
    let pos = pos2(200., 500.);
    studio.press(pos);
    studio.step(vec![button(pos, false)]);
    studio.step(vec![
        Event::Ime(egui::ImeEvent::Commit("語".into())),
        key(Key::Enter, Modifiers::NONE),
    ]);
    let edit = &studio.scene.rename.as_ref().unwrap().edit;
    assert_eq!(edit.phase(), EditPhase::Suspended);
    assert_eq!(edit.draft(), "confirmed");
    assert_eq!(studio.scene.store.graph(), &initial);
    assert!(!studio.scene.store.can_undo());
}

#[test]
fn pending_rename_does_not_consume_another_widgets_escape() {
    let mut studio = Studio::new();
    studio.click_label("Filter cards…", true);
    studio.scene.canvas.zoom_by(0.1, None);
    studio.scene.start_rename(RIGHT);
    assert_eq!(
        studio.scene.rename.as_ref().unwrap().edit.phase(),
        EditPhase::Pending
    );
    studio.render(vec![key(Key::Escape, Modifiers::NONE)], true);
    assert_eq!(
        studio.scene.rename.as_ref().unwrap().edit.phase(),
        EditPhase::Suspended
    );
}

#[test]
fn leaving_during_composition_suspends_only_the_confirmed_text() {
    let mut studio = Studio::new();
    studio.draft("keep this");
    studio.step(vec![
        Event::Ime(egui::ImeEvent::Preedit {
            text: "go".into(),
            active_range_chars: None,
        }),
        key(Key::Escape, Modifiers::NONE),
    ]);
    studio.scene.leave_scene();
    let session = &studio.scene.rename.as_ref().unwrap().edit;
    assert_eq!(session.phase(), EditPhase::Suspended);
    assert_eq!(session.draft(), "keep this");
    assert!(!studio.scene.store.can_undo());
}
