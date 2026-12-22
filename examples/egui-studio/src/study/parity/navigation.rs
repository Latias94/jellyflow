use super::*;
#[test]
fn bookmarks_follow_the_document_across_theme_changes_and_reload() {
    let mut studio = Studio::new();
    studio.scene.canvas.save_bookmark("Start");
    let saved = studio.scene.canvas.engine.view().save_state();
    studio.scene.set_preset(Preset::Organic);
    studio.step(vec![]);
    assert_eq!(studio.scene.canvas.bookmarks(), saved.bookmarks);
    assert_eq!(saved.bookmarks.len(), 1);
    studio.scene.store = StudyStore::new(studio.scene.store.graph().clone());
    studio.step(vec![]);
    assert!(studio.scene.canvas.bookmarks().is_empty());
}

#[test]
fn navigation_pans_to_an_offscreen_branch_without_changing_zoom() {
    let mut studio = Studio::new();
    let p = pos2(470., 290.);
    studio.press(p);
    studio.step(vec![button(p, false)]);
    studio.scene.canvas.engine.command(
        &mut studio.scene.store,
        vec![GraphChange::MoveNodes(vec![(
            RIGHT,
            CanvasPoint::new(3000., 240.),
        )])],
    );
    let zoom = studio.scene.canvas.engine.viewport().zoom;
    studio.step(vec![key(Key::ArrowRight, Modifiers::NONE)]);
    let engine = &studio.scene.canvas.engine;
    assert!(engine.view().selection().nodes.contains(&RIGHT));
    assert!(engine.is_viewport_moving());
    let destination = engine.viewport_destination();
    assert_eq!(destination.zoom, zoom);
    let bounds = engine
        .safe_viewport_rect(studio.scene.viewport_size)
        .to_canvas_rect(destination)
        .unwrap();
    assert!(bounds.contains_rect(engine.view().node_rect(&studio.scene.store, RIGHT).unwrap()));
    studio.step(vec![key(Key::Escape, Modifiers::NONE)]);
    assert_eq!(
        studio.scene.canvas.engine.view().selection().nodes,
        [ROOT].into()
    );
}

#[test]
fn escape_after_initial_fit_deselects_without_rewinding_the_camera() {
    let mut studio = Studio::new();
    studio.scene = StudyScene::new(false);
    let initial = studio.scene.canvas.engine.viewport();
    for _ in 0..3 {
        studio.step(vec![]);
    }
    let fitted = studio.scene.canvas.engine.viewport();
    assert_ne!(initial, fitted);
    assert!(studio.scene.canvas.can_navigate_back());
    let id = studio
        .scene
        .store
        .graph()
        .nodes
        .values()
        .find(|n| !n.is_container)
        .unwrap()
        .id;
    let rect = studio
        .scene
        .canvas
        .engine
        .view()
        .node_rect(&studio.scene.store, id)
        .unwrap();
    let center = fitted
        .screen_point_for_canvas(rect.center().unwrap())
        .unwrap();
    let pos = pos2(center.x, center.y);
    studio.press(pos);
    studio.step(vec![button(pos, false)]);
    assert!(
        studio
            .scene
            .canvas
            .engine
            .view()
            .selection()
            .nodes
            .contains(&id)
    );
    studio.step(vec![key(Key::Escape, Modifiers::NONE)]);
    assert!(
        studio
            .scene
            .canvas
            .engine
            .view()
            .selection()
            .nodes
            .is_empty()
    );
    assert_eq!(studio.scene.canvas.engine.viewport_destination(), fitted);
    assert!(studio.scene.canvas.can_navigate_back());
}

#[test]
fn study_escape_clears_excerpt_then_returns_then_deselects() {
    let mut studio = Studio::new();
    let quote = "Short excerpt";
    studio
        .scene
        .store
        .update_node_data(LEFT, |card| card.excerpt = quote.into())
        .unwrap();
    let start = jellyflow::ViewportTransform::new(CanvasPoint::new(-500., 0.), 1.).unwrap();
    studio.scene.canvas.engine.set_viewport(start);
    studio.scene.reveal_node(LEFT, false);
    for _ in 0..8 {
        studio.step(vec![]);
    }
    studio
        .scene
        .canvas
        .select_node(&studio.scene.store, Some(LEFT));
    let mut out = studio.ctx.run_ui(
        RawInput {
            time: Some(studio.time),
            ..Default::default()
        },
        |ui| studio.scene.ui_canvas(&studio.ctx, ui),
    );
    out.textures_delta.clear();
    studio.time += 0.05;
    let rect = out
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(t) if t.galley.text() == quote => {
                Some(Rect::from_min_size(t.pos, t.galley.size()))
            }
            _ => None,
        })
        .unwrap();
    let a = rect.left_center() + vec2(1., 0.);
    let b = rect.right_center() - vec2(1., 0.);
    studio.step(vec![Event::PointerMoved(a)]);
    studio.press(a);
    studio.step(vec![Event::PointerMoved(b)]);
    studio.step(vec![button(b, false)]);
    assert!(studio.scene.canvas.has_text_selection(&studio.ctx));
    assert!(!studio.scene.reveal_return.is_empty());
    let escape = || key(Key::Escape, Modifiers::NONE);
    studio.step(vec![escape()]);
    assert!(!studio.scene.canvas.has_text_selection(&studio.ctx));
    assert!(!studio.scene.reveal_return.is_empty());
    studio.step(vec![escape()]);
    assert_eq!(studio.scene.canvas.engine.viewport_destination(), start);
    assert!(
        studio
            .scene
            .canvas
            .engine
            .view()
            .selection()
            .nodes
            .contains(&LEFT)
    );
    studio.step(vec![escape()]);
    assert!(
        studio
            .scene
            .canvas
            .engine
            .view()
            .selection()
            .nodes
            .is_empty()
    );
}

#[test]
fn fitting_avoids_the_minimap_from_the_toolbar_and_keyboard() {
    let mut studio = Studio::new();
    studio.step(vec![]);
    studio.scene.fit_layout(48., None);
    let fitted = studio.scene.canvas.engine.viewport();
    let panel = studio.scene.canvas.minimap_bounds().unwrap();
    let bounds = studio
        .scene
        .canvas
        .engine
        .view()
        .content_bounds(&studio.scene.store, false)
        .unwrap();
    assert!(!panel.to_canvas_rect(fitted).unwrap().intersects(bounds));
    studio.scene.canvas.zoom_by(0.5, None);
    let response = studio.step(vec![]);
    response.response.request_focus();
    studio.step(vec![key(Key::Num0, Modifiers::COMMAND | Modifiers::SHIFT)]);
    assert_eq!(studio.scene.canvas.engine.viewport_destination(), fitted);
}

#[test]
fn graph_clipboard_preserves_external_text_in_clusters() {
    for cut in [false, true] {
        let mut studio = Studio::new();
        studio
            .scene
            .canvas
            .select_node(&studio.scene.store, Some(LEFT));
        studio.step(vec![]).response.request_focus();
        let before = studio.scene.store.graph().nodes.clone();
        crate::clipboard_round_trip(cut, |events| studio.frame(events).1);
        let nodes = &studio.scene.store.graph().nodes;
        assert_eq!(nodes.contains_key(&LEFT), !cut);
        assert_eq!(nodes.len(), before.len() + usize::from(!cut));
        assert!(
            nodes
                .values()
                .any(|n| !before.contains_key(&n.id) && n.data == before[&LEFT].data)
        );
    }
}

#[test]
fn palette_switch_preserves_the_reveal_return_across_render_passes() {
    let mut studio = Studio::new();
    studio.scene.set_preset(Preset::Organic);
    studio.step(vec![]);
    let start = jellyflow::ViewportTransform::new(CanvasPoint::new(-1500., 0.), 1.).unwrap();
    studio.scene.canvas.engine.set_viewport(start);
    studio.scene.reveal_node(LEFT, false);
    assert!(!studio.scene.reveal_return.is_empty());
    studio.scene.set_preset(Preset::Midnight);
    for _ in 0..8 {
        studio.step(vec![]);
    }
    assert!(!studio.scene.reveal_return.is_empty());
    studio.step(vec![key(Key::Escape, Modifiers::NONE)]);
    assert_eq!(studio.scene.canvas.engine.viewport_destination(), start);
}

#[test]
fn menu_escape_keeps_selection_and_mutation_invalidates_the_popup() {
    let mut studio = Studio::new();
    let at = pos2(465., 285.);
    for escape in [true, false] {
        studio
            .scene
            .canvas
            .select_node(&studio.scene.store, Some(ROOT));
        studio.step(vec![]).response.request_focus();
        studio.step(vec![Event::PointerMoved(at)]);
        for pressed in [true, false] {
            studio.step(vec![Event::PointerButton {
                pos: at,
                button: PointerButton::Secondary,
                pressed,
                modifiers: Modifiers::NONE,
            }]);
        }
        assert!(studio.scene.context_menu.is_some());
        if escape {
            studio.step(vec![key(Key::Escape, Modifiers::NONE)]);
        } else {
            studio
                .scene
                .store
                .update_node_data(OTHER, |card| card.title.push('!'))
                .unwrap();
            studio.step(vec![]);
            assert!(studio.scene.context_menu.is_some());
            studio
                .scene
                .store
                .update_node_data(ROOT, |card| card.title.push('!'))
                .unwrap();
            studio.step(vec![]);
        }
        assert!(studio.scene.context_menu.is_none());
        assert!(
            studio
                .scene
                .canvas
                .engine
                .view()
                .selection()
                .nodes
                .contains(&ROOT)
        );
    }
}

#[test]
fn search_peek_restores_all_results_or_transfers_one_return_point() {
    let mut studio = Studio::new();
    studio.render(vec![], true);
    let s = &mut studio.scene;
    s.canvas.select_node(&s.store, Some(OTHER));
    s.toggle_fold(ROOT);
    let start = s.canvas.engine.viewport();
    let back = s.canvas.can_navigate_back();
    s.preview_result(LEFT);
    s.preview_result(RIGHT);
    assert!(!s.canvas.engine.view().is_collapsed(ROOT));
    assert!(s.reveal_return.is_empty());
    studio.render(vec![key(Key::Escape, Modifiers::NONE)], true);
    let s = &mut studio.scene;
    assert!(!s.canvas.is_peek_reveal_active());
    assert!(s.canvas.engine.view().is_collapsed(ROOT));
    assert_eq!(s.canvas.engine.viewport(), start);
    assert_eq!(s.canvas.can_navigate_back(), back);
    assert_eq!(s.canvas.engine.view().selection().nodes, [OTHER].into());
    s.preview_result(LEFT);
    s.accept_peek();
    assert!(!s.reveal_return.is_empty());
    assert!(!s.canvas.is_peek_reveal_active());
    assert!(!s.store.can_undo());
}

#[test]
fn search_peek_preserves_shoal_positions() {
    let mut studio = Studio::new();
    studio.scene.canvas.reduce_motion = true;
    studio.click_label("Shoal DAG", true);
    let scene = &mut studio.scene;
    assert_eq!(scene.layout_mode, StudyLayoutMode::Shoal);
    scene.toggle_fold(ROOT);
    scene.preview_result(OTHER);
    assert_eq!(scene.peek, Some(OTHER));
    let overrides = scene.canvas.engine.view().view_layout_overrides();
    assert!(overrides.is_empty());
    scene.cancel_peek();
    let view = scene.canvas.engine.view();
    assert!(view.view_layout_overrides().is_empty());
    assert!(view.is_collapsed(ROOT));
}

#[test]
fn typed_search_arrows_preview_and_enter_commits() {
    let mut studio = Studio::new();
    studio.click_label("Filter cards…", true);
    studio.render(vec![Event::Text("Study Note".into())], true);
    studio.render(vec![key(Key::ArrowDown, Modifiers::NONE)], true);
    assert!(studio.scene.canvas.is_peek_reveal_active());
    let first = studio.scene.peek.unwrap();
    studio.render(vec![key(Key::ArrowDown, Modifiers::NONE)], true);
    let second = studio.scene.peek.unwrap();
    assert_ne!(first, second);
    studio.render(vec![key(Key::Enter, Modifiers::NONE)], true);
    assert!(!studio.scene.canvas.is_peek_reveal_active());
    assert!(!studio.scene.reveal_return.is_empty());
    assert_eq!(
        studio.scene.canvas.engine.view().selection().nodes,
        [second].into()
    );
    studio.render(vec![key(Key::Escape, Modifiers::NONE)], true);
    assert!(studio.scene.reveal_return.is_empty());
    assert!(
        studio
            .scene
            .canvas
            .engine
            .view()
            .selection()
            .nodes
            .is_empty()
    );
    assert!(!studio.scene.store.can_undo());
}
