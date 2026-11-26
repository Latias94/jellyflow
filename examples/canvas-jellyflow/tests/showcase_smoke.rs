use open_gpui::{TestAppContext, px, size};
use open_gpui_canvas_jellyflow::app::{DemoMode, ShowcaseApp};
use open_gpui_ui_components::ThemeMode;
use open_gpui_ui_components::gpui_adapter::init_text_input;
use open_gpui_ui_components::theme::set_app_theme_mode;

#[open_gpui::test]
fn shader_and_workflow_demos_mount_and_measure_all_nodes(cx: &mut TestAppContext) {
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

        let (total, mounted, measured) = visual.update(|_, cx| {
            let app = app_entity.read(cx);
            let total = app.store().read(cx).graph().nodes.len();
            let canvas = app.canvas().read(cx);
            (
                total,
                canvas.mounted_node_count(),
                canvas.measured_node_sizes().len(),
            )
        });
        assert!(total >= 3);
        assert_eq!(mounted, total);
        assert_eq!(measured, total);
    }
}
