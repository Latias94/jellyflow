use std::cell::Cell;
use std::process::ExitCode;
use std::rc::Rc;
use std::time::{Duration, Instant};

use open_gpui::{App, QuitMode};
use open_gpui_canvas_jellyflow::app::{DemoMode, open_showcase_window};
use open_gpui_platform::application;
use open_gpui_ui_components::gpui_adapter::init_text_input;

fn main() -> ExitCode {
    let mode = match DemoMode::parse(std::env::args().skip(1)) {
        Ok(mode) => mode,
        Err(err) => {
            eprintln!("{err}");
            return ExitCode::from(2);
        }
    };

    let passed = Rc::new(Cell::new(false));
    let passed_run = Rc::clone(&passed);

    application().run(move |cx: &mut App| {
        cx.init_colors();
        init_text_input(cx);
        cx.set_quit_mode(QuitMode::LastWindowClosed);

        let Ok(win) = open_showcase_window(cx, mode, (1_180.0, 720.0)) else {
            eprintln!("failed to open smoke window");
            cx.quit();
            return;
        };

        let passed_probe = Rc::clone(&passed_run);
        cx.spawn(async move |cx| {
            let started = Instant::now();
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
                let ready = cx.update(|cx| {
                    win.read_with(cx, |app, cx| {
                        let canvas = app.canvas().read(cx);
                        let nodes = app.store().read(cx).graph().nodes.len();
                        let mounted = canvas.mounted_node_count();
                        let measured = canvas.measured_node_sizes().len();
                        nodes > 0 && mounted == nodes && measured == nodes
                    })
                    .unwrap_or(false)
                });
                if ready {
                    passed_probe.set(true);
                    eprintln!("real-window smoke passed ({mode:?})");
                    cx.update(|cx| cx.quit());
                    return;
                }
                if started.elapsed() > Duration::from_secs(15) {
                    eprintln!("smoke timed out waiting for measured scene ({mode:?})");
                    std::process::exit(1);
                }
                cx.update(|cx| {
                    let _ = win.update(cx, |_, window, _| window.refresh());
                });
            }
        })
        .detach();
    });

    if passed.get() {
        eprintln!("real-window smoke passed ({mode:?})");
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
