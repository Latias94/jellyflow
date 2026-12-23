//! Live, per-tab presentation settings. The document and camera stay with the scene.
use super::{ResearchArchetype, StudioApp, StudioTab, study};
use egui::{Button, Color32, Context, Frame, Key, Modifiers, Panel, RichText, Ui};
use jellyflow::{
    CanvasChromeStyle, CanvasDiagnostics, CanvasWake, ConnectHandleGlyph, ConnectHandleVisualStyle,
    ConnectTriggerMode, CrossingBudgetPolicy, DebugOverlayLayers, DebugOverlayOptions,
    EdgeCrossingPolicy, EdgeLodPolicy, FrameBudgetPolicy, MotionPreset, MotionProfile,
    NodeBodyConnectModifier, NodeConnectHandleVisibility, OffscreenIndicatorPolicy,
    ResizeHandleStyle, SideAnchorFanOutPolicy, ZoomMeasurementPolicy,
};
use jellyflow_egui::{CanvasTheme, FlowCanvasState};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum LabSection {
    #[default]
    Scene,
    HandlesAndBudget,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum ConnectHandlesPreset {
    #[default]
    Nearest,
    AllFour,
    Selected,
    Hidden,
}

impl ConnectHandlesPreset {
    const fn defaults(tab: StudioTab) -> Self {
        match tab {
            StudioTab::Study | StudioTab::Mindmap => Self::Nearest,
            StudioTab::Research | StudioTab::Shader | StudioTab::Stress => Self::Hidden,
        }
    }

    const fn show_and_visibility(self) -> (bool, NodeConnectHandleVisibility) {
        match self {
            Self::Nearest => (true, NodeConnectHandleVisibility::NearestSideOnHover),
            Self::AllFour => (true, NodeConnectHandleVisibility::HoveredOrSelected),
            Self::Selected => (true, NodeConnectHandleVisibility::SelectedOnly),
            Self::Hidden => (false, NodeConnectHandleVisibility::NearestSideOnHover),
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum FrameBudgetPreset {
    #[default]
    Unbounded,
    Balanced,
    Strict,
}

impl FrameBudgetPreset {
    const fn policy(self) -> FrameBudgetPolicy {
        match self {
            Self::Unbounded => FrameBudgetPolicy::unbounded(),
            Self::Balanced => FrameBudgetPolicy::balanced(),
            Self::Strict => FrameBudgetPolicy::strict(),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Settings {
    motion: MotionPreset,
    measurement: ZoomMeasurementPolicy,
    fan_out: SideAnchorFanOutPolicy,
    crossings: EdgeCrossingPolicy,
    lod: EdgeLodPolicy,
    indicators: OffscreenIndicatorPolicy,
    resize_handles: ResizeHandleStyle,
    connect_handles: ConnectHandlesPreset,
    body_connect: NodeBodyConnectModifier,
    connect_trigger: ConnectTriggerMode,
    connect_style: ConnectHandleVisualStyle,
    connect_glyph: ConnectHandleGlyph,
    frame_budget: FrameBudgetPreset,
    contrast: bool,
    overlay: DebugOverlayOptions,
}

impl Settings {
    fn defaults(tab: StudioTab) -> Self {
        let motion = match tab {
            StudioTab::Mindmap | StudioTab::Study => MotionPreset::Fluid,
            _ => MotionPreset::Snappy,
        };
        let body_connect = match tab {
            StudioTab::Mindmap | StudioTab::Study => NodeBodyConnectModifier::AltShift,
            _ => NodeBodyConnectModifier::Disabled,
        };
        Self {
            motion,
            measurement: ZoomMeasurementPolicy::default(),
            fan_out: SideAnchorFanOutPolicy::default(),
            crossings: EdgeCrossingPolicy::default(),
            lod: EdgeLodPolicy::default(),
            indicators: OffscreenIndicatorPolicy::default(),
            resize_handles: ResizeHandleStyle::default(),
            connect_handles: ConnectHandlesPreset::defaults(tab),
            body_connect,
            connect_trigger: ConnectTriggerMode::DragOnly,
            connect_style: ConnectHandleVisualStyle::default(),
            connect_glyph: ConnectHandleGlyph::default(),
            frame_budget: FrameBudgetPreset::default(),
            contrast: false,
            overlay: DebugOverlayOptions::default(),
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
        canvas.set_resize_handle_style(self.resize_handles);
        let (show_handles, visibility) = self.connect_handles.show_and_visibility();
        canvas.set_show_node_connect_handles(show_handles);
        if show_handles {
            canvas.set_node_connect_handle_visibility(visibility);
        }
        canvas.set_node_body_connect_modifier(self.body_connect);
        canvas.set_connect_trigger_mode(self.connect_trigger);
        canvas.set_frame_budget_policy(self.frame_budget.policy());
        if canvas.engine.profile().motion.preset != self.motion {
            canvas.set_motion_profile(MotionProfile::for_preset(self.motion));
        }
        canvas.set_debug_overlay(self.overlay);
        canvas.appearance.theme = match (self.contrast, dark) {
            (false, _) => normal,
            (true, true) => CanvasTheme::high_contrast_dark(),
            (true, false) => CanvasTheme::high_contrast_light(),
        };
        canvas.appearance.chrome.connect_handle_visual_style = self.connect_style;
        canvas.appearance.chrome.connect_handle_hover_glyph = self.connect_glyph;
    }
}

#[derive(Default)]
pub(super) struct Lab {
    tabs: [Option<Settings>; 5],
    section: LabSection,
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
        let section = &mut self.section;
        segments(
            ui,
            section,
            [
                ("Scene", LabSection::Scene),
                ("Interaction", LabSection::HandlesAndBudget),
            ],
        );
        ui.add_space(2.);
        let active_section = *section;
        let settings = self.settings(tab);
        let before = *settings;
        let mut copy = false;
        egui::ScrollArea::vertical()
            .id_salt("lab-settings")
            .show(ui, |ui| {
                match active_section {
                    LabSection::Scene => settings.scene_controls(ui),
                    LabSection::HandlesAndBudget => settings.tactile_controls(ui),
                }
                readout(ui, diagnostics, wake, zoom);
                ui.add_space(3.);
                ui.columns(2, |cols| {
                    let size = [cols[0].available_width(), 26.];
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
                .frame(
                    Frame::side_top_panel(ui.style()).inner_margin(egui::Margin::symmetric(12, 8)),
                )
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
                    ui.add_space(2.);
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
                    if ui.add_sized([width, 21.], button).clicked() {
                        *value = choice;
                    }
                }
            });
        });
}

impl Settings {
    fn scene_controls(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 1.5;
        ui.spacing_mut().interact_size.y = 16.;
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

    fn tactile_controls(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 3.;
        ui.spacing_mut().interact_size.y = 18.;
        ui.strong("Resize handles")
            .on_hover_text("SceneSettings::resize_handle_style via set_resize_handle_style");
        segments(
            ui,
            &mut self.resize_handles,
            [
                ("Corners", ResizeHandleStyle::CornersWithEdgeHit),
                ("Edge only", ResizeHandleStyle::EdgeHitOnly),
                ("8-handle", ResizeHandleStyle::EightHandles),
            ],
        );
        ui.strong("Connect handles").on_hover_text(
            "ConnectionPolicy::show_node_connect_handles & node_connect_handle_visibility",
        );
        segments(
            ui,
            &mut self.connect_handles,
            [
                ("Nearest", ConnectHandlesPreset::Nearest),
                ("All 4", ConnectHandlesPreset::AllFour),
                ("Selected", ConnectHandlesPreset::Selected),
                ("Hidden", ConnectHandlesPreset::Hidden),
            ],
        );
        ui.strong("Body drag-connect")
            .on_hover_text("ConnectionPolicy::node_body_connect_modifier — drag from any card body with zero handles");
        segments(
            ui,
            &mut self.body_connect,
            [
                ("Off", NodeBodyConnectModifier::Disabled),
                ("Alt+Shift", NodeBodyConnectModifier::AltShift),
                ("Alt", NodeBodyConnectModifier::Alt),
            ],
        );
        ui.strong("Connect trigger")
            .on_hover_text("ConnectionPolicy::node_handle_trigger via set_connect_trigger_mode");
        segments(
            ui,
            &mut self.connect_trigger,
            [
                ("Drag only", ConnectTriggerMode::DragOnly),
                ("Click or drag", ConnectTriggerMode::ClickEmitOrDrag),
            ],
        );
        if self.connect_trigger == ConnectTriggerMode::ClickEmitOrDrag {
            ui.label(
                RichText::new("Short clicks emit ConnectHandleClicked; drags wire normally.")
                    .small()
                    .weak(),
            );
        }
        ui.strong("Connect visuals")
            .on_hover_text("CanvasChromeStyle::connect_handle_visual_style");
        segments(
            ui,
            &mut self.connect_style,
            [
                ("Progressive", ConnectHandleVisualStyle::Progressive),
                ("Always +", ConnectHandleVisualStyle::AlwaysPlus),
                ("Dot only", ConnectHandleVisualStyle::DotOnly),
            ],
        );
        ui.strong("Connect glyph")
            .on_hover_text("CanvasChromeStyle::connect_handle_hover_glyph");
        segments(
            ui,
            &mut self.connect_glyph,
            [
                ("Plus", ConnectHandleGlyph::Plus),
                ("Arrow", ConnectHandleGlyph::DirectionalArrow),
                ("No glyph", ConnectHandleGlyph::None),
            ],
        );
        ui.separator();
        ui.strong("Frame budget")
            .on_hover_text("FrameBudgetPolicy via set_frame_budget_policy");
        segments(
            ui,
            &mut self.frame_budget,
            [
                ("Unbounded", FrameBudgetPreset::Unbounded),
                ("64 / defer", FrameBudgetPreset::Balanced),
                ("Strict (16)", FrameBudgetPreset::Strict),
            ],
        );
        ui.add_space(4.);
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
        .inner_margin(6)
        .corner_radius(8)
        .fill(ui.visuals().faint_bg_color)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.;
            ui.spacing_mut().interact_size.y = 14.;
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
                (
                    "Protocol",
                    format!(
                        "{} / {} / {}",
                        d.frame_protocol.unpublished_hit_frames,
                        d.frame_protocol.missed_drop_label_publishes,
                        d.frame_protocol.stale_mounts_discarded,
                    ),
                    "FrameProtocolCounters: unpublished hits / missed drop labels / stale mounts",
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
    let resize_line = if s.resize_handle_style == ResizeHandleStyle::default() {
        String::new()
    } else {
        format!(
            "    scene.resize_handle_style = ResizeHandleStyle::{:?};\n",
            s.resize_handle_style
        )
    };
    let mut connect_lines = String::new();
    let base_profile = match base {
        "mindmap" => jellyflow::CanvasProfile::mindmap(),
        "mindmap_derived" => jellyflow::CanvasProfile::mindmap_derived(),
        "shader_graph" => jellyflow::CanvasProfile::shader_graph(),
        "workflow" => jellyflow::CanvasProfile::workflow(),
        _ => jellyflow::CanvasProfile::spatial_hypertext(),
    };
    if profile.connection.show_node_connect_handles
        != base_profile.connection.show_node_connect_handles
    {
        connect_lines.push_str(&format!(
            "    profile.connection.show_node_connect_handles = {};\n",
            profile.connection.show_node_connect_handles
        ));
    }
    if profile.connection.show_node_connect_handles
        && profile.connection.node_connect_handle_visibility
            != base_profile.connection.node_connect_handle_visibility
    {
        connect_lines.push_str(&format!(
            "    profile.connection.node_connect_handle_visibility = NodeConnectHandleVisibility::{:?};\n",
            profile.connection.node_connect_handle_visibility
        ));
    }
    if profile.connection.node_body_connect_modifier
        != base_profile.connection.node_body_connect_modifier
    {
        connect_lines.push_str(&format!(
            "    profile.connection.node_body_connect_modifier = NodeBodyConnectModifier::{:?};\n",
            profile.connection.node_body_connect_modifier
        ));
    }
    if profile.connection.node_handle_trigger != base_profile.connection.node_handle_trigger {
        connect_lines.push_str(&format!(
            "    profile.connection.node_handle_trigger = ConnectTriggerMode::{:?};\n",
            profile.connection.node_handle_trigger
        ));
    }
    let budget_block = if profile.frame_budget == FrameBudgetPolicy::unbounded() {
        String::new()
    } else if profile.frame_budget == FrameBudgetPolicy::balanced() {
        "    profile.frame_budget = FrameBudgetPolicy::balanced();\n".to_owned()
    } else if profile.frame_budget == FrameBudgetPolicy::strict() {
        "    profile.frame_budget = FrameBudgetPolicy::strict();\n".to_owned()
    } else {
        let crossing = match profile.frame_budget.crossing_budget {
            CrossingBudgetPolicy::Always => "CrossingBudgetPolicy::Always".to_owned(),
            CrossingBudgetPolicy::DeferDuringCameraMotion => {
                "CrossingBudgetPolicy::DeferDuringCameraMotion".to_owned()
            }
            CrossingBudgetPolicy::MinZoom(z) => format!("CrossingBudgetPolicy::MinZoom({z:?})"),
        };
        format!(
            "    profile.frame_budget = FrameBudgetPolicy {{\n        max_dirty_routes_per_frame: {:?},\n        crossing_budget: {crossing},\n    }};\n",
            profile.frame_budget.max_dirty_routes_per_frame
        )
    };
    let default_chrome = CanvasChromeStyle::egui_defaults();
    let chrome = canvas.appearance.chrome;
    let custom_chrome = chrome.connect_handle_visual_style
        != default_chrome.connect_handle_visual_style
        || chrome.connect_handle_hover_glyph != default_chrome.connect_handle_hover_glyph;
    let mut chrome_block = String::new();
    if custom_chrome {
        chrome_block.push_str("    let chrome = CanvasChromeStyle::egui_defaults()");
        if chrome.connect_handle_visual_style != default_chrome.connect_handle_visual_style {
            chrome_block.push_str(&format!(
                "\n        .with_connect_handle_visual_style(ConnectHandleVisualStyle::{:?})",
                chrome.connect_handle_visual_style
            ));
        }
        if chrome.connect_handle_hover_glyph != default_chrome.connect_handle_hover_glyph {
            chrome_block.push_str(&format!(
                "\n        .with_connect_handle_hover_glyph(ConnectHandleGlyph::{:?})",
                chrome.connect_handle_hover_glyph
            ));
        }
        chrome_block.push_str(";\n");
    }
    let comfortable = canvas.appearance.adornment_min_hit_size == egui::Vec2::splat(28.0)
        && canvas.appearance.edge_label_min_hit_size == egui::Vec2::splat(28.0)
        && canvas.appearance.host_part_min_hit_size == egui::Vec2::splat(28.0);
    let mut appearance_chain = String::from("    let appearance = CanvasAppearance::default()");
    if comfortable {
        appearance_chain.push_str("\n        .with_comfortable_hit_targets()");
    }
    appearance_chain.push_str("\n        .with_theme(theme)");
    if custom_chrome {
        appearance_chain.push_str("\n        .with_chrome(chrome)");
    }
    appearance_chain.push_str(";\n");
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
    use jellyflow_egui::{{CanvasAppearance, CanvasTheme, FlowCanvasState}};

    let mut profile = CanvasProfile::{base}();
    profile.motion = MotionProfile::for_preset(MotionPreset::{motion:?});
    let mut scene: SceneSettings = profile.scene;
    scene.zoom_measurement_policy = ZoomMeasurementPolicy::{measurement:?};
    scene.side_anchor_fan_out = SideAnchorFanOutPolicy::{fan};
    scene.edge_crossings = EdgeCrossingPolicy::{gaps};
    scene.edge_lod_policy = EdgeLodPolicy::{lod};
    scene.offscreen_indicators = OffscreenIndicatorPolicy::{indicators};
{resize_line}    profile.scene = scene;
{connect_lines}{budget_block}
    let {mutable}theme = CanvasTheme::{constructor}();
{overrides}{chrome_block}{appearance_chain}    let mut canvas = FlowCanvasState::new(profile).with_appearance(appearance);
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
