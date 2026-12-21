#![forbid(unsafe_code)]

mod app;
mod model;
mod nodes;

use std::time::Duration;

use gpui_kit::{AppContext as _, Bounds, WindowBounds, WindowKind, WindowOptions, px, size};

use crate::app::{ShaderDemoState, ShaderGraphWorkspace};

struct CliArgs {
    state: ShaderDemoState,
    auto_exit_ms: Option<u64>,
    width: f32,
    height: f32,
}

fn parse_args() -> CliArgs {
    let mut state = ShaderDemoState::Default;
    let mut auto_exit_ms = None;
    let mut width = 1520.0_f32;
    let mut height = 920.0_f32;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--state" => {
                if let Some(val) = args.next() {
                    state = match val.as_str() {
                        "connect" => ShaderDemoState::Connect,
                        "cut" => ShaderDemoState::Cut,
                        "compact" => ShaderDemoState::Compact,
                        "animated" => ShaderDemoState::Animated,
                        "shoal" => ShaderDemoState::Shoal,
                        _ => ShaderDemoState::Default,
                    };
                }
            }
            "--auto-exit-ms" => {
                if let Some(val) = args.next() {
                    auto_exit_ms = val.parse::<u64>().ok();
                }
            }
            "--width" => {
                if let Some(val) = args.next()
                    && let Ok(w) = val.parse::<f32>()
                {
                    width = w.clamp(900.0, 2560.0);
                }
            }
            "--height" => {
                if let Some(val) = args.next()
                    && let Ok(h) = val.parse::<f32>()
                {
                    height = h.clamp(620.0, 1600.0);
                }
            }
            _ => {}
        }
    }
    CliArgs {
        state,
        auto_exit_ms,
        width,
        height,
    }
}

fn main() {
    let cli = parse_args();
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            let bounds = Bounds::centered(None, size(px(cli.width), px(cli.height)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(960.0), px(640.0))),
                kind: WindowKind::Normal,
                ..WindowOptions::default()
            };

            let state = cli.state;
            let open_task = gpui_kit::open_window(options, cx, move |window, cx| {
                window.set_window_title("Jellyflow Shader Studio — PBR Shader Graph Showcase");
                cx.new(|cx| ShaderGraphWorkspace::new(state, window, cx))
            });
            cx.spawn(async move |cx| {
                let window = match open_task.await {
                    Ok((window, _)) => window,
                    Err(error) => {
                        eprintln!("Could not open the Shader Graph window: {error}");
                        cx.update(|cx| cx.quit());
                        return;
                    }
                };
                cx.update(|cx| {
                    let _ = window.update(cx, |_, window, _| {
                        window.activate_window();
                    });
                });
            })
            .detach();
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();

            if let Some(ms) = cli.auto_exit_ms {
                cx.spawn(async move |cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(ms))
                        .await;
                    cx.update(|cx| cx.quit());
                })
                .detach();
            }
        });
}
