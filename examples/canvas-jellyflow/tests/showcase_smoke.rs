use jellyflow_open_gpui::GraphTheme;
use open_gpui::{TestAppContext, px, size};
use open_gpui_canvas_jellyflow::app::{DemoMode, ShowcaseApp};
use open_gpui_ui_components::ThemeMode;
use open_gpui_ui_components::gpui_adapter::init_text_input;
use open_gpui_ui_components::theme::set_app_theme_mode;

#[open_gpui::test]
fn shader_and_workflow_demos_mount_measure_and_toggle_theme(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.init_colors();
        init_text_input(cx);
        set_app_theme_mode(cx, ThemeMode::Dark).unwrap();
    });

    for mode in [DemoMode::Shader, DemoMode::Workflow] {
        let win = cx.open_window(size(px(1180.0), px(720.0)), move |_window, cx| {
            ShowcaseApp::new(mode, cx)
        });
        let mut visual = open_gpui::VisualTestContext::from_window(win.into(), cx);
        visual.run_until_parked();
        let app_entity = win.entity(&visual).unwrap();

        let (total, mounted, measured, dark_bg) = visual.update(|_, cx| {
            let app = app_entity.read(cx);
            let total = app.store().read(cx).graph().nodes.len();
            let canvas = app.canvas().read(cx);
            (
                total,
                canvas.mounted_node_count(),
                canvas.measured_node_sizes().len(),
                canvas.theme().background,
            )
        });
        assert!(total >= 3);
        assert_eq!(mounted, total);
        assert_eq!(measured, total);
        assert_eq!(dark_bg, GraphTheme::dark().background);

        // Toggle Dark -> Light and verify GraphCanvas tracks ThemeResolver automatically
        visual.update(|_, cx| {
            app_entity.update(cx, |app, cx| app.toggle_theme(cx));
        });
        visual.run_until_parked();
        let light_bg =
            visual.update(|_, cx| app_entity.read(cx).canvas().read(cx).theme().background);
        assert_eq!(light_bg, GraphTheme::light().background);

        // Reset back to Dark for next iteration
        visual.update(|_, cx| {
            let _ = set_app_theme_mode(cx, ThemeMode::Dark);
        });
    }
}

#[open_gpui::test]
fn wave7_auto_layout_rewraps_groups_palette_shortcuts_and_blueprint_context_menu(
    cx: &mut open_gpui::TestAppContext,
) {
    cx.update(|cx| {
        cx.init_colors();
        init_text_input(cx);
        set_app_theme_mode(cx, ThemeMode::Dark).unwrap();
    });

    let win = cx.open_window(size(px(1180.0), px(720.0)), move |_window, cx| {
        ShowcaseApp::new(DemoMode::Shader, cx)
    });
    let mut visual = open_gpui::VisualTestContext::from_window(win.into(), cx);
    visual.run_until_parked();
    let app_entity = win.entity(&visual).unwrap();

    // 1. Auto Layout repositions nodes AND atomically resizes/moves GroupFrame to re-wrap its members
    let (group_id, initial_members, initial_group_pos) = visual.update(|_, cx| {
        let app = app_entity.read(cx);
        let store = app.store().read(cx);
        let group = store
            .graph()
            .nodes
            .values()
            .find(|n| n.group)
            .expect("shader demo has a group frame");
        let members = app
            .canvas()
            .read(cx)
            .with_view(|v| v.nodes_contained_in(store, group.id));
        (group.id, members, group.pos)
    });
    assert!(
        !initial_members.is_empty(),
        "shader demo group should contain nodes before Auto Layout"
    );

    visual.update(|_, cx| {
        app_entity.update(cx, |app, cx| app.run_auto_layout(cx));
    });
    visual.run_until_parked();

    let members_after_layout = visual.update(|_, cx| {
        let app = app_entity.read(cx);
        let store = app.store().read(cx);
        app.canvas()
            .read(cx)
            .with_view(|v| v.nodes_contained_in(store, group_id))
    });
    assert_eq!(
        members_after_layout, initial_members,
        "GroupFrame must still wrap all of its members after Auto Layout"
    );

    // 1 Undo restores both nodes and GroupFrame position!
    visual.update(|_, cx| {
        let canvas = app_entity.read(cx).canvas().clone();
        canvas.update(cx, |c, cx| {
            assert!(c.undo(cx));
        });
    });
    visual.run_until_parked();
    let group_pos_after_undo =
        visual.update(|_, cx| app_entity.read(cx).store().read(cx).graph().nodes[&group_id].pos);
    assert_eq!(group_pos_after_undo, initial_group_pos);

    // 2. Capture-phase Cmd/Ctrl+K opens Quick Search palette and Escape closes it cleanly
    visual.simulate_mouse_down(
        open_gpui::point(px(900.0), px(500.0)),
        open_gpui::MouseButton::Left,
        open_gpui::Modifiers::none(),
    );
    visual.simulate_mouse_up(
        open_gpui::point(px(900.0), px(500.0)),
        open_gpui::MouseButton::Left,
        open_gpui::Modifiers::none(),
    );
    visual.run_until_parked();

    visual.simulate_keystrokes("secondary-k");
    visual.run_until_parked();
    assert!(visual.update(|_, cx| app_entity.read(cx).is_palette_open()));
    visual.simulate_keystrokes("escape");
    visual.run_until_parked();
    assert!(!visual.update(|_, cx| app_entity.read(cx).is_palette_open()));

    // 3. Zero-drag right-click in Shader (Blueprint preset) opens context menu, Escape closes it
    visual.simulate_mouse_down(
        open_gpui::point(px(900.0), px(500.0)),
        open_gpui::MouseButton::Right,
        open_gpui::Modifiers::none(),
    );
    visual.simulate_mouse_up(
        open_gpui::point(px(900.0), px(500.0)),
        open_gpui::MouseButton::Right,
        open_gpui::Modifiers::none(),
    );
    visual.run_until_parked();
    assert!(
        visual.update(|_, cx| app_entity.read(cx).has_context_menu()),
        "Blueprint right-click without drag must open showcase context menu"
    );
    visual.simulate_keystrokes("escape");
    visual.run_until_parked();
    assert!(!visual.update(|_, cx| app_entity.read(cx).has_context_menu()));
}
