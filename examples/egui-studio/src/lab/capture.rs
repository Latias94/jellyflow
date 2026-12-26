use super::*;
use crate::gif_recorder::FrameRasterizer;
use egui::{Event, Pos2, RawInput, Rect, Shape, vec2};
use std::{fs, io::BufWriter, path::PathBuf};

#[test]
#[ignore = "Set JELLYFLOW_STUDIO_PNG_DIR to an external artifact directory"]
fn capture_studio_pngs() {
    let dir =
        PathBuf::from(std::env::var_os("JELLYFLOW_STUDIO_PNG_DIR").expect("output directory"));
    assert!(dir.is_absolute());
    fs::create_dir_all(&dir).unwrap();
    for (tab, name) in [
        (StudioTab::Study, "studio-study-interaction-lab"),
        (StudioTab::Research, "studio-lab-research-fanout-crossings"),
        (StudioTab::Shader, "studio-shader-lab-shared-slot"),
        (StudioTab::Mindmap, "studio-mindmap-clean-default"),
        (StudioTab::Stress, "studio-high-contrast-dark"),
    ] {
        let ctx = Context::default();
        let mut app = StudioApp::new(&eframe::CreationContext::_new_kittest(ctx.clone()));
        app.switch_tab(&ctx, tab, false);
        app.lab_open = matches!(
            tab,
            StudioTab::Study | StudioTab::Research | StudioTab::Shader
        );
        if tab == StudioTab::Study {
            app.lab.section = LabSection::HandlesAndBudget;
        }
        let settings = app.lab.settings(tab);
        if tab == StudioTab::Research {
            app.research.follow_hash("#research/graph");
            settings.fan_out = SideAnchorFanOutPolicy::balanced();
            settings.crossings = EdgeCrossingPolicy::subtle();
            settings.overlay = DebugOverlayOptions::hud();
        } else if tab == StudioTab::Stress {
            settings.contrast = true;
            settings.indicators = OffscreenIndicatorPolicy::standard();
            app.stress.rebuild(500);
        }
        let mut raster = FrameRasterizer::<1280, 800>::new();
        for frame in 0..12 {
            let mut events = Vec::new();
            if tab == StudioTab::Study && frame == 6 {
                let first_card = app
                    .study
                    .store
                    .graph()
                    .nodes
                    .values()
                    .find(|n| !n.is_container && !n.data.is_frame && n.branch_parent.is_some())
                    .map(|n| n.id);
                if let Some(id) = first_card {
                    app.study.canvas.select_node(&app.study.store, Some(id));
                    if let Some(rect) = app
                        .study
                        .canvas
                        .engine
                        .view()
                        .node_rect(&app.study.store, id)
                        .and_then(|r| app.study.canvas.canvas_rect_to_screen(r))
                    {
                        events.push(Event::PointerMoved(egui::pos2(
                            rect.right() - 4.0,
                            rect.center().y,
                        )));
                    }
                }
            }
            if tab == StudioTab::Stress && frame == 3 {
                let scene = &mut app.stress;
                let node = scene
                    .store
                    .graph()
                    .nodes
                    .values()
                    .find(|n| n.data.title == "Node #0028")
                    .unwrap();
                scene.canvas.center_on(
                    jellyflow::CanvasPoint::new(node.pos.x + 180., node.pos.y + 160.),
                    0.75,
                    None,
                );
                scene.canvas.select_node(&scene.store, Some(node.id));
                scene.canvas.request_focus(&ctx);
                events.push(Event::Key {
                    key: Key::ArrowRight,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                });
            }
            let mut output = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280., 800.))),
                    time: Some(frame as f64 / 24.),
                    focused: true,
                    events,
                    ..Default::default()
                },
                |ui| app.show(ui),
            );
            if frame < 11 {
                raster.apply_texture_sets(&output);
                raster.apply_texture_frees(&output);
                output.textures_delta.clear();
                continue;
            }
            if app.lab_open {
                assert!(app.active_canvas().engine.viewport_size().width > 980.);
            }
            if tab == StudioTab::Stress {
                assert!(app.stress.canvas.engine.keyboard_focus_visible());
                let theme = CanvasTheme::high_contrast_dark();
                assert!(output.shapes.windows(2).any(|w| matches!((&w[0].shape, &w[1].shape),
                    (Shape::Rect(a), Shape::Rect(b)) if a.stroke.color == theme.surface.background && b.stroke.color == theme.interaction.focus && a.rect.expand(2.) == b.rect)));
            }
            let rgb = raster.rasterize(&ctx, &mut output, Color32::BLACK);
            output.textures_delta.clear();
            let file = BufWriter::new(fs::File::create(dir.join(format!("{name}.png"))).unwrap());
            let mut encoder = png::Encoder::new(file, 1280, 800);
            encoder.set_color(png::ColorType::Rgb);
            encoder
                .write_header()
                .unwrap()
                .write_image_data(rgb)
                .unwrap();
        }
    }
}
