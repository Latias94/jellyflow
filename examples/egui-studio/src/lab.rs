//! Live, per-tab presentation settings. The document and camera stay with the scene.
use super::{ResearchArchetype, StudioApp, StudioTab, study};
use egui::{Button, Color32, Context, Frame, Key, Modifiers, Panel, RichText, Ui};
use jellyflow::{
    CanvasDiagnostics, CanvasWake, DebugOverlayLayers, DebugOverlayOptions, EdgeCrossingPolicy,
    EdgeLodPolicy, MotionPreset, MotionProfile, OffscreenIndicatorPolicy, SideAnchorFanOutPolicy,
    ZoomMeasurementPolicy,
};
use jellyflow_egui::{CanvasTheme, FlowCanvasState};

#[derive(Clone, Copy, Default, PartialEq)]
struct Settings {
    motion: MotionPreset,
    measurement: ZoomMeasurementPolicy,
    fan_out: SideAnchorFanOutPolicy,
    crossings: EdgeCrossingPolicy,
    lod: EdgeLodPolicy,
    indicators: OffscreenIndicatorPolicy,
    contrast: bool,
    overlay: DebugOverlayOptions,
}

impl Settings {
    fn defaults(tab: StudioTab) -> Self {
        let motion = match tab {
            StudioTab::Mindmap | StudioTab::Study => MotionPreset::Fluid,
            _ => MotionPreset::Snappy,
        };
        Self {
            motion,
            ..Self::default()
        }
    }

    fn apply(self, canvas: &mut FlowCanvasState, normal: CanvasTheme, dark: bool) {
        let mut scene = canvas.engine.profile().scene;
        scene.zoom_measurement_policy = self.measurement;
        scene.side_anchor_fan_out = self.fan_out;
        scene.edge_crossings = self.crossings;
        scene.edge_lod_policy = self.lod;
        scene.offscreen_indicators = self.indicators;
        canvas.engine.set_scene_settings(scene);
        if canvas.engine.profile().motion.preset != self.motion {
            canvas.set_motion_profile(MotionProfile::for_preset(self.motion));
        }
        canvas.set_debug_overlay(self.overlay);
        canvas.appearance.theme = match (self.contrast, dark) {
            (false, _) => normal,
            (true, true) => CanvasTheme::high_contrast_dark(),
            (true, false) => CanvasTheme::high_contrast_light(),
        };
    }
}

#[derive(Default)]
pub(super) struct Lab {
    tabs: [Option<Settings>; 5],
    copied: Option<(StudioTab, f64)>,
}

impl Lab {
    fn settings(&mut self, tab: StudioTab) -> &mut Settings {
        self.tabs[tab as usize].get_or_insert_with(|| Settings::defaults(tab))
    }

    fn drawer(
        &mut self,
        ui: &mut Ui,
        tab: StudioTab,
        diagnostics: CanvasDiagnostics,
        wake: CanvasWake,
        zoom: f32,
    ) -> bool {
        let now = ui.input(|i| i.time);
        let copied = self
            .copied
            .is_some_and(|(t, until)| t == tab && now < until);
        let settings = self.settings(tab);
        let before = *settings;
        let mut copy = false;
        egui::ScrollArea::vertical()
            .id_salt("lab-settings")
            .show(ui, |ui| {
                settings.controls(ui);
                readout(ui, diagnostics, wake, zoom);
                ui.add_space(4.);
                ui.columns(2, |cols| {
                    let size = [cols[0].available_width(), 28.];
                    if cols[0]
                        .add_sized(size, Button::new("Reset Defaults"))
                        .clicked()
                    {
                        *settings = Settings::defaults(tab);
                    }
                    let label = if copied { "Copied!" } else { "Copy Rust" };
                    copy = cols[1]
                        .add_sized(size, Button::new(label).selected(true))
                        .clicked();
                });
            });
        if before != *settings {
            self.copied = None;
            ui.ctx().request_repaint();
        }
        copy
    }

    pub(super) fn shortcuts(&mut self, ctx: &Context, tab: StudioTab, open: &mut bool) {
        ctx.input_mut(|i| {
            if i.consume_key(Modifiers::SHIFT, Key::F12) {
                let overlay = &mut self.settings(tab).overlay;
                *overlay = if overlay.is_active() {
                    DebugOverlayOptions::Off
                } else {
                    DebugOverlayOptions::hud()
                };
            } else if i.consume_key(Modifiers::NONE, Key::F12)
                || i.consume_key(Modifiers::ALT, Key::L)
            {
                *open = !*open;
            }
        });
    }
}

impl StudioApp {
    fn lab_target(&mut self) -> (&mut FlowCanvasState, CanvasTheme, &'static str) {
        match self.active_tab {
            StudioTab::Study | StudioTab::Mindmap => {
                let editor = if self.active_tab == StudioTab::Study {
                    &mut self.study
                } else {
                    &mut self.mindmap.editor
                };
                (
                    &mut editor.canvas,
                    study::styles::canvas_theme(&editor.theme.palette),
                    "mindmap",
                )
            }
            StudioTab::Research => {
                let (canvas, theme, view) = self.research.lab_canvas();
                let profile = if view == ResearchArchetype::ExtractionTree {
                    "mindmap_derived"
                } else {
                    "workflow"
                };
                (canvas, theme, profile)
            }
            StudioTab::Shader => (&mut self.shader.canvas, CanvasTheme::dark(), "shader_graph"),
            StudioTab::Stress => (&mut self.stress.canvas, CanvasTheme::dark(), "workflow"),
        }
    }

    pub fn active_canvas(&mut self) -> &mut FlowCanvasState {
        self.lab_target().0
    }

    pub fn lab_snippet(&mut self) -> String {
        let dark = self.dark_mode;
        let (canvas, _, profile) = self.lab_target();
        snippet(canvas, profile, dark)
    }

    pub(super) fn show_lab(&mut self, ui: &mut Ui) -> Option<(CanvasDiagnostics, CanvasWake)> {
        let mut displayed = None;
        let tab = self.active_tab;
        let shader = tab == StudioTab::Shader;
        let mut copy = false;
        if shader || self.lab_open {
            Panel::right("jellyflow-lab-drawer")
                .resizable(true)
                .default_size(276.)
                .min_size(240.)
                .frame(Frame::side_top_panel(ui.style()).inner_margin(12))
                .show(ui, |ui| {
                    if shader {
                        segments(
                            ui,
                            &mut self.lab_open,
                            [("Inspector", false), ("Lab", true)],
                        );
                    } else {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Lab").strong().size(17.));
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui.button("Close").clicked() {
                                        self.lab_open = false;
                                    }
                                },
                            );
                        });
                    }
                    ui.add_space(3.);
                    if self.lab_open {
                        let canvas = self.active_canvas();
                        let diagnostics = canvas.diagnostics();
                        let wake = canvas.wake_demand();
                        displayed = Some((diagnostics, wake));
                        let zoom = canvas.engine.viewport().zoom;
                        copy = self.lab.drawer(ui, tab, diagnostics, wake, zoom);
                    } else if shader {
                        self.shader.ui_inspector(&ui.ctx().clone(), ui);
                    }
                });
        }
        let settings = *self.lab.settings(tab);
        let dark = self.dark_mode;
        let (canvas, normal, _) = self.lab_target();
        settings.apply(canvas, normal, dark);
        if copy {
            ui.ctx().copy_text(self.lab_snippet());
            self.lab.copied = Some((tab, ui.input(|i| i.time) + 1.4));
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(1400));
        }
        displayed
    }
}

fn segments<T: Copy + PartialEq, const N: usize>(
    ui: &mut Ui,
    value: &mut T,
    items: [(&str, T); N],
) {
    let dark = ui.visuals().dark_mode;
    let track = if dark {
        Color32::from_rgb(33, 39, 50)
    } else {
        Color32::from_rgb(229, 232, 237)
    };
    let selected = if dark {
        Color32::from_rgb(58, 79, 105)
    } else {
        Color32::WHITE
    };
    Frame::new()
        .fill(track)
        .corner_radius(7)
        .inner_margin(2)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.;
                let width = (ui.available_width() + 2.) / N as f32 - 2.;
                for (label, choice) in items {
                    let active = *value == choice;
                    let mut button = Button::new(RichText::new(label).size(12.))
                        .selected(active)
                        .corner_radius(5);
                    if active {
                        button = button.fill(selected);
                    } else {
                        button = button.frame_when_inactive(false);
                    }
                    if ui.add_sized([width, 23.], button).clicked() {
                        *value = choice;
                    }
                }
            });
        });
}

impl Settings {
    fn controls(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 2.;
        ui.spacing_mut().interact_size.y = 18.;
        ui.strong("Motion preset");
        segments(
            ui,
            &mut self.motion,
            [
                ("Snappy", MotionPreset::Snappy),
                ("Fluid", MotionPreset::Fluid),
                ("Instant", MotionPreset::Instant),
            ],
        );
        ui.strong("Zoom measurement");
        segments(
            ui,
            &mut self.measurement,
            [
                (
                    "Freeze measured",
                    ZoomMeasurementPolicy::FreezeMeasuredDuringZoom,
                ),
                ("Always measure", ZoomMeasurementPolicy::Live),
            ],
        );
        ui.strong("Side-anchor fan-out");
        segments(
            ui,
            &mut self.fan_out,
            [
                ("Off", SideAnchorFanOutPolicy::Off),
                ("Balanced", SideAnchorFanOutPolicy::balanced()),
            ],
        );
        ui.strong("Edge crossing gaps");
        segments(
            ui,
            &mut self.crossings,
            [
                ("Off", EdgeCrossingPolicy::Off),
                ("Subtle (10 px)", EdgeCrossingPolicy::subtle()),
            ],
        );
        ui.strong("Edge detail (LOD)");
        segments(
            ui,
            &mut self.lod,
            [
                ("Full", EdgeLodPolicy::Full),
                ("Adaptive", EdgeLodPolicy::adaptive()),
            ],
        );
        ui.strong("Off-screen indicators");
        segments(
            ui,
            &mut self.indicators,
            [
                ("Off", OffscreenIndicatorPolicy::Off),
                ("Standard", OffscreenIndicatorPolicy::standard()),
            ],
        );
        ui.checkbox(&mut self.contrast, "High contrast (AAA)");
        ui.separator();
        ui.strong("Debug overlay")
            .on_hover_text("Toggle HUD with Shift+F12");
        segments(
            ui,
            &mut self.overlay,
            [
                ("Off", DebugOverlayOptions::Off),
                ("HUD", DebugOverlayOptions::hud()),
                ("All", DebugOverlayOptions::all()),
            ],
        );
        let mut layers = match self.overlay {
            DebugOverlayOptions::Active(l) => l,
            _ => DebugOverlayLayers::default(),
        };
        ui.columns(2, |cols| {
            cols[0].checkbox(&mut layers.stats_hud, "Stats HUD");
            cols[0].checkbox(&mut layers.hit_rects, "Hit rects");
            cols[0].checkbox(&mut layers.port_anchors, "Port anchors");
            cols[1].checkbox(&mut layers.spatial_bounds, "Spatial bounds");
            cols[1].checkbox(&mut layers.label_obstacles, "Label obstacles");
            cols[1].checkbox(&mut layers.lod_badges, "LOD badges");
        });
        self.overlay = if layers == DebugOverlayLayers::default() {
            DebugOverlayOptions::Off
        } else {
            DebugOverlayOptions::Active(layers)
        };
    }
}

fn wake_summary(wake: CanvasWake) -> String {
    if wake.is_idle() {
        return "idle".into();
    }
    let mut channels = Vec::with_capacity(3);
    if wake.redraw {
        channels.push("redraw");
    }
    if wake.needs_tick() {
        channels.push("tick");
    } else if wake.needs_visual_frame() {
        channels.push("visual");
    }
    if wake.settle.is_some() {
        channels.push("settle");
    }
    channels.join(" · ")
}

fn readout(ui: &mut Ui, d: CanvasDiagnostics, wake: CanvasWake, zoom: f32) {
    let f = d.last_frame.unwrap_or_default();
    Frame::new()
        .inner_margin(7)
        .corner_radius(8)
        .fill(ui.visuals().faint_bg_color)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.;
            ui.spacing_mut().interact_size.y = 15.;
            for (label, value, help) in [
                (
                    "Nodes",
                    format!(
                        "{} / {} / {}",
                        f.mounted_nodes, f.culled_nodes, d.total_nodes
                    ),
                    "Mounted / culled / total",
                ),
                (
                    "Edges",
                    format!(
                        "{} / {} / {}",
                        f.routed_edges, d.dirty_edges, d.cached_routes
                    ),
                    "Painted / dirty / cached",
                ),
                ("Zoom", format!("{:.1}%", zoom * 100.), "Viewport zoom"),
                (
                    "Last sync",
                    format!("{:?}", d.last_sync_kind),
                    "last_sync_kind",
                ),
                (
                    "Wake",
                    wake_summary(wake),
                    "wake_demand(): redraw / motion / settle",
                ),
                (
                    "Visual frame",
                    wake.needs_visual_frame().to_string(),
                    "wake_demand().needs_visual_frame()",
                ),
                (
                    "Spatial cells",
                    d.spatial_cells.to_string(),
                    "spatial_cells",
                ),
            ] {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(label).size(12.));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(value).monospace().size(12.));
                    });
                })
                .response
                .on_hover_text(help);
            }
        });
}

// Emit a self-contained expression. Preserve palette overrides on the non-AAA themes.
fn snippet(canvas: &FlowCanvasState, base: &str, dark: bool) -> String {
    let profile = canvas.engine.profile();
    let s = &profile.scene;
    let theme = canvas.appearance.theme;
    let (constructor, stock) = if theme == CanvasTheme::high_contrast_dark() {
        ("high_contrast_dark", theme)
    } else if theme == CanvasTheme::high_contrast_light() {
        ("high_contrast_light", theme)
    } else if dark {
        ("dark", CanvasTheme::dark())
    } else {
        ("light", CanvasTheme::light())
    };
    let mut overrides = String::new();
    for (field, color, default) in [
        ("background", theme.background, stock.background),
        ("grid", theme.grid, stock.grid),
        ("grid_major", theme.grid_major, stock.grid_major),
        ("text", theme.text, stock.text),
        ("surface", theme.surface, stock.surface),
        ("accent", theme.accent, stock.accent),
        ("structural", theme.structural, stock.structural),
        ("reference", theme.reference, stock.reference),
    ] {
        if color != default {
            let [r, g, b, a] = color.to_array();
            overrides.push_str(&format!(
                "    theme.{field} = egui::Color32::from_rgba_premultiplied({r}, {g}, {b}, {a});\n"
            ));
        }
    }
    let mutable = if overrides.is_empty() { "" } else { "mut " };
    let overlay = match canvas.debug_overlay() {
        value if value == DebugOverlayOptions::hud() => "DebugOverlayOptions::hud()".to_owned(),
        value if value == DebugOverlayOptions::all() => "DebugOverlayOptions::all()".to_owned(),
        DebugOverlayOptions::Active(l) => {
            let mut code =
                String::from("{\n        let mut layers = DebugOverlayLayers::default();\n");
            for (name, on) in [
                ("stats_hud", l.stats_hud),
                ("spatial_bounds", l.spatial_bounds),
                ("hit_rects", l.hit_rects),
                ("label_obstacles", l.label_obstacles),
                ("port_anchors", l.port_anchors),
                ("lod_badges", l.lod_badges),
            ] {
                if on {
                    code.push_str(&format!("        layers.{name} = true;\n"));
                }
            }
            code + "        DebugOverlayOptions::Active(layers)\n    }"
        }
        _ => "DebugOverlayOptions::Off".to_owned(),
    };
    format!(
        r#"{{
    use jellyflow::*;
    use jellyflow_egui::{{CanvasTheme, FlowCanvasState}};

    let mut profile = CanvasProfile::{base}();
    profile.motion = MotionProfile::for_preset(MotionPreset::{motion:?});
    let mut scene: SceneSettings = profile.scene;
    scene.zoom_measurement_policy = ZoomMeasurementPolicy::{measurement:?};
    scene.side_anchor_fan_out = SideAnchorFanOutPolicy::{fan};
    scene.edge_crossings = EdgeCrossingPolicy::{gaps};
    scene.edge_lod_policy = EdgeLodPolicy::{lod};
    scene.offscreen_indicators = OffscreenIndicatorPolicy::{indicators};
    profile.scene = scene;

    let {mutable}theme = CanvasTheme::{constructor}();
{overrides}    let mut canvas = FlowCanvasState::new(profile);
    canvas.appearance.theme = theme;
    canvas.set_debug_overlay({overlay});
    canvas
}}"#,
        motion = profile.motion.preset,
        measurement = s.zoom_measurement_policy,
        fan = if s.side_anchor_fan_out == SideAnchorFanOutPolicy::Off {
            "Off"
        } else {
            "balanced()"
        },
        gaps = if s.edge_crossings == EdgeCrossingPolicy::Off {
            "Off"
        } else {
            "subtle()"
        },
        lod = if s.edge_lod_policy == EdgeLodPolicy::Full {
            "Full"
        } else {
            "adaptive()"
        },
        indicators = if s.offscreen_indicators == OffscreenIndicatorPolicy::Off {
            "Off"
        } else {
            "standard()"
        },
    )
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod capture;
