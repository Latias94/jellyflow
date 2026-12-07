//! Dual-target Native Desktop + WebAssembly studio showcasing `jellyflow` + `jellyflow-egui`
//! across three live tabs (`#study`, `#shader`, `#stress`).

#![forbid(unsafe_code)]

mod shader;
mod stress;
mod study;

use egui::{CentralPanel, Context, Key, Panel, RichText, Ui, Visuals};
use shader::ShaderScene;
use stress::StressScene;
use study::StudyScene;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StudioTab {
    Study,
    Shader,
    Stress,
}

impl StudioTab {
    pub fn from_hash(hash: &str) -> Self {
        match hash
            .trim()
            .trim_start_matches('#')
            .to_ascii_lowercase()
            .as_str()
        {
            "shader" => Self::Shader,
            "stress" => Self::Stress,
            _ => Self::Study,
        }
    }

    pub const fn hash(self) -> &'static str {
        match self {
            Self::Study => "#study",
            Self::Shader => "#shader",
            Self::Stress => "#stress",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Study => "Study Mindmap",
            Self::Shader => "PBR Shader Graph",
            Self::Stress => "5,000-Node Stress",
        }
    }
}

pub struct StudioApp {
    pub active_tab: StudioTab,
    pub dark_mode: bool,
    pub study: StudyScene,
    pub shader: ShaderScene,
    pub stress: StressScene,
    last_hash: String,
    embed_mode: bool,
}

impl StudioApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let initial_hash = read_location_hash();
        let active_tab = StudioTab::from_hash(&initial_hash);
        let dark_mode = active_tab != StudioTab::Study;
        apply_visuals(&cc.egui_ctx, dark_mode);
        let embed_mode = cfg!(target_arch = "wasm32");

        Self {
            active_tab,
            dark_mode,
            study: StudyScene::new(false),
            shader: ShaderScene::new(),
            stress: StressScene::new(2_000),
            last_hash: initial_hash,
            embed_mode,
        }
    }

    fn switch_tab(&mut self, ctx: &Context, tab: StudioTab, sync_browser_hash: bool) {
        if self.active_tab == tab {
            return;
        }
        self.active_tab = tab;
        self.dark_mode = match tab {
            StudioTab::Study => self.study.dark,
            StudioTab::Shader | StudioTab::Stress => true,
        };
        apply_visuals(ctx, self.dark_mode);
        if sync_browser_hash {
            write_location_hash(tab.hash());
            self.last_hash = tab.hash().to_owned();
        }
    }
}

impl eframe::App for StudioApp {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();

        // Sync with outer GitHub Pages `/demo/` scene switcher via `window.location.hash`.
        #[cfg(target_arch = "wasm32")]
        {
            let current = read_location_hash();
            if current != self.last_hash {
                self.last_hash = current.clone();
                let target = StudioTab::from_hash(&current);
                self.switch_tab(&ctx, target, false);
            }
        }

        // Enforce active scene visuals so browser `prefers-color-scheme: light` never overrides
        // dark-studio `#shader` or `#stress` when opened directly via deep link.
        let want_dark = match self.active_tab {
            StudioTab::Study => self.study.dark,
            StudioTab::Shader | StudioTab::Stress => true,
        };
        if ctx.global_style().visuals.dark_mode != want_dark {
            apply_visuals(&ctx, want_dark);
        }

        // Ctrl/Cmd+F focuses search hint in Study or Shader scenes.
        if ctx.input(|i| i.modifiers.command && i.key_pressed(Key::F)) {
            match self.active_tab {
                StudioTab::Study => {
                    self.study.status =
                        "Tip: type in the Search box in the toolbar to filter cards live."
                            .to_owned();
                }
                StudioTab::Shader => {
                    self.shader.status =
                        "Tip: type in the Find box in the toolbar to emphasize shader nodes."
                            .to_owned();
                }
                StudioTab::Stress => {}
            }
        }

        Panel::top("jellyflow-studio-top").show(ui, |ui| {
            ui.add_space(2.0);
            if !self.embed_mode {
                ui.horizontal_wrapped(|ui| {
                    ui.strong(RichText::new("Jellyflow Studio").size(15.0));
                    ui.separator();
                    for tab in [StudioTab::Study, StudioTab::Shader, StudioTab::Stress] {
                        if ui
                            .selectable_label(self.active_tab == tab, tab.label())
                            .clicked()
                        {
                            self.switch_tab(&ctx, tab, true);
                        }
                    }
                    ui.separator();
                    if self.active_tab == StudioTab::Study {
                        let label = if self.study.dark { "Light" } else { "Dark" };
                        if ui.button(label).clicked() {
                            let next = !self.study.dark;
                            self.study.set_dark(next);
                            self.dark_mode = next;
                            apply_visuals(&ctx, next);
                        }
                    }
                });
                ui.separator();
            } else if self.active_tab == StudioTab::Study {
                ui.horizontal(|ui| {
                    let label = if self.study.dark {
                        "Light Theme"
                    } else {
                        "Dark Theme"
                    };
                    if ui.small_button(label).clicked() {
                        let next = !self.study.dark;
                        self.study.set_dark(next);
                        self.dark_mode = next;
                        apply_visuals(&ctx, next);
                    }
                    ui.separator();
                    self.study.ui_toolbar(ui);
                });
                ui.add_space(2.0);
                return;
            }

            match self.active_tab {
                StudioTab::Study => self.study.ui_toolbar(ui),
                StudioTab::Shader => self.shader.ui_toolbar(ui),
                StudioTab::Stress => self.stress.ui_toolbar(ui),
            }
            ui.add_space(2.0);
        });

        Panel::bottom("jellyflow-studio-status").show(ui, |ui| {
            ui.horizontal(|ui| {
                let status = match self.active_tab {
                    StudioTab::Study => &self.study.status,
                    StudioTab::Shader => &self.shader.status,
                    StudioTab::Stress => &self.stress.status,
                };
                ui.label(RichText::new(status).small().weak());
            });
        });

        if self.active_tab == StudioTab::Shader {
            Panel::right("shader-inspector")
                .resizable(true)
                .default_size(252.0)
                .min_size(200.0)
                .show(ui, |ui| {
                    self.shader.ui_inspector(&ctx, ui);
                });
        }

        CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| match self.active_tab {
                StudioTab::Study => self.study.ui_canvas(&ctx, ui),
                StudioTab::Shader => self.shader.ui_canvas(&ctx, ui),
                StudioTab::Stress => self.stress.ui_canvas(ui),
            });
    }
}

fn apply_visuals(ctx: &Context, dark: bool) {
    if dark {
        ctx.set_visuals(Visuals::dark());
    } else {
        ctx.set_visuals(Visuals::light());
    }
}

#[cfg(target_arch = "wasm32")]
fn read_location_hash() -> String {
    web_sys::window()
        .and_then(|w| w.location().hash().ok())
        .unwrap_or_default()
}

#[cfg(not(target_arch = "wasm32"))]
fn read_location_hash() -> String {
    String::new()
}

#[cfg(target_arch = "wasm32")]
fn write_location_hash(hash: &str) {
    if let Some(window) = web_sys::window() {
        let _ = window.location().set_hash(hash);
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn write_location_hash(_hash: &str) {}

/// Browser entry point invoked by `site/demo/demo.js`:
/// `const { default: init, start_studio } = await import("./pkg/egui_studio.js");`
/// `await init(); await start_studio("jellyflow_demo_canvas");`
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub async fn start_studio(canvas_id: &str) -> Result<(), wasm_bindgen::JsValue> {
    use wasm_bindgen::JsCast as _;

    let window = web_sys::window()
        .ok_or_else(|| wasm_bindgen::JsValue::from_str("window is unavailable"))?;
    let document = window
        .document()
        .ok_or_else(|| wasm_bindgen::JsValue::from_str("document is unavailable"))?;
    let canvas = document
        .get_element_by_id(canvas_id)
        .ok_or_else(|| wasm_bindgen::JsValue::from_str("missing canvas element"))?
        .dyn_into::<web_sys::HtmlCanvasElement>()?;

    let web_options = eframe::WebOptions::default();
    eframe::WebRunner::new()
        .start(
            canvas,
            web_options,
            Box::new(|cc| Ok(Box::new(StudioApp::new(cc)))),
        )
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_routing_maps_all_demo_scenes() {
        assert_eq!(StudioTab::from_hash(""), StudioTab::Study);
        assert_eq!(StudioTab::from_hash("#study"), StudioTab::Study);
        assert_eq!(StudioTab::from_hash("#shader"), StudioTab::Shader);
        assert_eq!(StudioTab::from_hash("#stress"), StudioTab::Stress);
        assert_eq!(StudioTab::from_hash("#UNKNOWN"), StudioTab::Study);
    }

    #[test]
    fn shader_scene_evaluates_pbr_preview_and_bypass_live() {
        let mut scene = ShaderScene::new();
        assert!(!scene.store.graph().nodes.is_empty());
        assert!(!scene.store.graph().edges.is_empty());
        let muted_ok = jellyflow_egui::set_nodes_muted_in_target(
            &mut scene.store,
            vec![scene.color_ramp_node],
            true,
        );
        assert!(muted_ok);
        assert!(scene.store.graph().nodes[&scene.color_ramp_node].muted);
        assert!(scene.store.undo());
        assert!(!scene.store.graph().nodes[&scene.color_ramp_node].muted);
    }

    #[test]
    fn study_and_stress_scenes_initialize_cleanly() {
        let study = StudyScene::new(false);
        assert!(study.store.graph().nodes.len() >= 10);
        let stress = StressScene::new(500);
        assert_eq!(stress.store.graph().nodes.len(), 500);
    }
}
