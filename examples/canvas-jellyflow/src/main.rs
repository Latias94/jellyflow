use std::process::ExitCode;

use open_gpui::{App, QuitMode};
use open_gpui_canvas_jellyflow::app::{DemoMode, open_showcase_window};
use open_gpui_platform::application;
use open_gpui_ui_components::gpui_adapter::init_text_input;

const USAGE: &str = "usage: open-gpui-canvas-jellyflow [--workflow]";

fn main() -> ExitCode {
    let mode = match DemoMode::parse(std::env::args().skip(1)) {
        Ok(mode) => mode,
        Err(err) => {
            eprintln!("{err}\n{USAGE}");
            return ExitCode::from(2);
        }
    };

    application().run(move |cx: &mut App| {
        cx.init_colors();
        init_text_input(cx);
        cx.set_quit_mode(QuitMode::LastWindowClosed);

        if let Err(err) = open_showcase_window(cx, mode, (1_180.0, 720.0)) {
            eprintln!("failed to launch showcase: {err}");
            cx.quit();
        }
    });

    ExitCode::SUCCESS
}
