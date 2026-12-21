#![forbid(unsafe_code)]

use std::time::Duration;

use gpui_kit::{AppContext as _, Bounds, WindowBounds, WindowKind, WindowOptions, px, size};

use study_canvas::app::{DemoState, StudyCanvasWorkspace};
use study_canvas::model::StudyPreset;
use study_canvas::workspaces::WorkspaceKind;

struct CliArgs {
    workspace: WorkspaceKind,
    state: DemoState,
    preset: &'static StudyPreset,
    auto_exit_ms: Option<u64>,
    width: f32,
    height: f32,
}

fn parse_args(mut args: impl Iterator<Item = String>) -> Result<CliArgs, &'static str> {
    let mut state = DemoState::Full;
    let mut workspace = WorkspaceKind::Clusters;
    let mut preset = None;
    let mut auto_exit_ms = None;
    let mut width = 1480.0_f32;
    let mut height = 900.0_f32;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--workspace" => {
                workspace = args
                    .next()
                    .as_deref()
                    .and_then(WorkspaceKind::from_slug)
                    .ok_or("expected --workspace <clusters|tree|graph|argument|matrix|timeline>")?;
            }
            "--preset" => {
                let name = args.next();
                let selected = StudyPreset::all()
                    .iter()
                    .find(|p| Some(p.slug) == name.as_deref())
                    .ok_or("expected --preset <study|organic|balanced|org|midnight|radial>")?;
                preset = Some(selected);
            }
            "--state" => {
                if let Some(val) = args.next() {
                    state = match val.as_str() {
                        "folded" => DemoState::Folded,
                        "compact" => DemoState::Compact,
                        "overview" => DemoState::Overview,
                        "dark" => DemoState::Dark,
                        "focus" => DemoState::Focus,
                        _ => DemoState::Full,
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
                    width = w.clamp(800.0, 2560.0);
                }
            }
            "--height" => {
                if let Some(val) = args.next()
                    && let Ok(h) = val.parse::<f32>()
                {
                    height = h.clamp(600.0, 1600.0);
                }
            }
            _ => {}
        }
    }
    Ok(CliArgs {
        workspace,
        state,
        preset: preset.unwrap_or_else(|| {
            if state == DemoState::Dark {
                StudyPreset::midnight_dark()
            } else {
                StudyPreset::study_cards()
            }
        }),
        auto_exit_ms,
        width,
        height,
    })
}

fn main() {
    let cli = parse_args(std::env::args().skip(1)).unwrap_or_else(|message| {
        eprintln!("{message}");
        std::process::exit(2);
    });
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            let bounds = Bounds::centered(None, size(px(cli.width), px(cli.height)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(900.0), px(620.0))),
                kind: WindowKind::Normal,
                ..WindowOptions::default()
            };

            let state = cli.state;
            let open_task = gpui_kit::open_window(options, cx, move |window, cx| {
                window.set_window_title("Jellyflow Study Studio — Reading & Mindmap Showcase");
                cx.new(|cx| StudyCanvasWorkspace::new(cli.workspace, state, cli.preset, window, cx))
            });
            cx.spawn(async move |cx| {
                let window = match open_task.await {
                    Ok((window, _)) => window,
                    Err(error) => {
                        eprintln!("Could not open the Study Studio window: {error}");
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

#[test]
fn preset_selection_is_independent_of_state_order() {
    let parse = |args: &str| parse_args(args.split_whitespace().map(String::from));
    assert_eq!(parse("").unwrap().preset.label, "Study Cards");
    assert_eq!(parse("--state dark").unwrap().preset.label, "Midnight Dark");
    for (name, label) in [
        ("study", "Study Cards"),
        ("organic", "Organic Underline"),
        ("balanced", "Balanced Rainbow"),
        ("org", "Org Chart"),
        ("midnight", "Midnight Dark"),
        ("radial", "Radial Bloom"),
    ] {
        for args in [
            format!("--state dark --preset {name}"),
            format!("--preset {name} --state dark"),
            format!("--preset {name}"),
        ] {
            assert_eq!(parse(&args).unwrap().preset.label, label);
        }
    }
    assert!(parse("--preset").is_err());
    assert!(parse("--preset unknown").is_err());
}

#[test]
fn workspace_cli_is_orthogonal_to_presets_and_state() {
    let parse = |s: &str| parse_args(s.split_whitespace().map(String::from));
    assert_eq!(parse("").unwrap().workspace, WorkspaceKind::Clusters);
    for kind in WorkspaceKind::all() {
        let args = parse(&format!(
            "--state compact --workspace {} --preset radial",
            kind.slug()
        ))
        .unwrap();
        assert_eq!(args.workspace, kind);
        assert_eq!(args.state, DemoState::Compact);
        assert_eq!(args.preset.slug, "radial");
    }
    assert!(parse("--workspace").is_err());
    assert!(parse("--workspace unknown").is_err());
}
