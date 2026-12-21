use egui_studio::{StudioApp, StudioTab};
use jellyflow::CanvasPoint;

#[test]
fn hash_routing_maps_all_demo_scenes() {
    assert_eq!(StudioTab::from_hash(""), StudioTab::Mindmap);
    assert_eq!(StudioTab::from_hash("#mindmap"), StudioTab::Mindmap);
    assert_eq!(StudioTab::from_hash("#study"), StudioTab::Study);
    assert_eq!(StudioTab::from_hash("#shader"), StudioTab::Shader);
    assert_eq!(StudioTab::from_hash("#stress"), StudioTab::Stress);
    assert_eq!(StudioTab::from_hash("#unknown"), StudioTab::Mindmap);
}

fn app(ctx: &egui::Context) -> StudioApp {
    StudioApp::new(&eframe::CreationContext::_new_kittest(ctx.clone()))
}

#[test]
fn shader_scene_evaluates_pbr_preview_and_bypass_live() {
    let mut scene = app(&egui::Context::default()).shader;
    assert!(!scene.store.graph().nodes.is_empty());
    assert!(!scene.store.graph().edges.is_empty());
    let muted =
        scene
            .canvas
            .engine
            .set_nodes_muted(&mut scene.store, vec![scene.color_ramp_node], true);
    assert!(matches!(muted, jellyflow::ApplyOutcome::Applied(_)));
    assert!(scene.store.graph().nodes[&scene.color_ramp_node].muted);
    assert!(scene.store.undo());
    assert!(!scene.store.graph().nodes[&scene.color_ramp_node].muted);
}

#[test]
fn study_and_stress_scenes_initialize_cleanly() {
    let mut app = app(&egui::Context::default());
    assert!(app.study.store.graph().nodes.len() >= 10);
    app.stress.rebuild(500);
    assert_eq!(app.stress.store.graph().nodes.len(), 500);
}

#[test]
fn study_initial_settle_preserves_undo_and_redo() {
    for redo_pending in [false, true] {
        let ctx = egui::Context::default();
        let mut scene = app(&ctx).study;
        let node = scene
            .store
            .graph()
            .nodes
            .values()
            .find(|node| node.branch_parent.is_some())
            .unwrap()
            .id;
        let initial = CanvasPoint::new(840.0, 550.0);
        let input = |time| egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280., 720.),
            )),
            time: Some(time),
            ..Default::default()
        };
        scene.store.move_nodes([(node, initial)]).unwrap();
        scene.store.clear_history();
        ctx.run_ui(input(0.0), |ui| scene.ui_canvas(&ctx, ui))
            .textures_delta
            .clear();

        let edited = CanvasPoint::new(810.0, 530.0);
        assert!(scene.store.move_nodes([(node, edited)]).unwrap());
        if redo_pending {
            assert!(scene.store.undo());
        }
        let revisions = scene.store.revisions();
        ctx.run_ui(input(0.05), |ui| scene.ui_canvas(&ctx, ui))
            .textures_delta
            .clear();
        assert_eq!(scene.store.revisions(), revisions);
        if redo_pending {
            assert!(!scene.store.can_undo());
            assert!(scene.store.redo());
            assert_eq!(scene.store.graph().nodes[&node].pos, edited);
        } else {
            assert!(scene.store.undo());
            assert_eq!(scene.store.graph().nodes[&node].pos, initial);
            assert!(!scene.store.can_undo());
        }
    }
}
