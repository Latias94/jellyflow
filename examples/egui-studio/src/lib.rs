//! Dual-target Native Desktop + WebAssembly studio showcasing `jellyflow` + `jellyflow-egui`
//! across mindmap, study, research, shader and stress scenes.

#![forbid(unsafe_code)]

mod mindmap;
pub mod research;
mod shader;
mod stress;
mod study;

use egui::{CentralPanel, Context, Key, Panel, RichText, Ui, Visuals};
use mindmap::MindmapScene;
use research::{ResearchArchetype, ResearchScene};
use shader::ShaderScene;
use stress::StressScene;
use study::StudyScene;

fn fold_tooltip(ui: &Ui, view: &jellyflow::CanvasView, id: jellyflow::NodeId, rect: egui::Rect) {
    let label = if view.is_collapsed(id) {
        format!(
            "Expand branch · +{} hidden",
            view.collapsed_descendant_count(id).max(1)
        )
    } else {
        format!("Collapse branch · {} items", view.descendants(id).len())
    };
    egui::Tooltip::always_open(
        ui.ctx().clone(),
        ui.layer_id(),
        ui.make_persistent_id(("fold-tip", id)),
        rect,
    )
    .show(|ui| {
        ui.label(label);
    });
}

fn fold_mark(
    p: &egui::Painter,
    rect: egui::Rect,
    accent: egui::Color32,
    hidden: Option<usize>,
    hovered: bool,
) -> egui::Shape {
    use egui::{Color32, Shape, Stroke, vec2};
    let center = rect.center();
    let mut shapes = Vec::new();
    if hovered {
        shapes.push(Shape::rect_filled(
            rect.expand(3.),
            40,
            accent.gamma_multiply(0.2),
        ));
    }
    if let Some(count) = hidden {
        shapes.push(Shape::rect_filled(rect, 40, accent));
        let label = format!("+{}", count.max(1));
        let size = (rect.height() * 0.63).min(rect.width() * 1.42 / label.len() as f32);
        let g = p.layout_no_wrap(label, egui::FontId::proportional(size), Color32::WHITE);
        shapes.push(Shape::galley(center - g.size() * 0.5, g, Color32::WHITE));
    } else {
        let radius = rect.height() * 0.45;
        let arm = vec2(radius * 0.49, 0.);
        shapes.push(Shape::circle_filled(center, radius, Color32::WHITE));
        shapes.push(Shape::circle_stroke(
            center,
            radius,
            Stroke::new(if hovered { 1.8 } else { 1.2 }, accent),
        ));
        shapes.push(Shape::line_segment(
            [center - arm, center + arm],
            Stroke::new(1.6, accent),
        ));
    }
    Shape::Vec(shapes)
}

#[derive(Clone, Copy)]
struct CanvasMenu {
    request: jellyflow::ContextMenuRequest,
    pos: egui::Pos2,
    document: jellyflow::DocumentKey,
    revisions: Option<jellyflow::GraphRevisions>,
}

impl CanvasMenu {
    fn open(
        source: &impl jellyflow::GraphSource,
        request: jellyflow::ContextMenuRequest,
        pos: egui::Pos2,
    ) -> Self {
        Self {
            request,
            pos,
            document: source.document_key(),
            revisions: source.revisions(),
        }
    }

    fn valid(&self, source: &impl jellyflow::GraphSource) -> bool {
        use jellyflow::HitTarget::*;
        self.document == source.document_key()
            && self.revisions == source.revisions()
            && match self.request.target {
                Node(id)
                | Resize(id, _)
                | Connect(id, _)
                | NodeAdornment(id, _)
                | StructuralBranch(id)
                | DropBadge(id, _) => source.node(id).is_some(),
                Edge(id) | Bend(id) | Reconnect(id, _) => source.edge(id).is_some(),
                _ => true,
            }
    }

    fn before_canvas(menu: &mut Option<Self>, ctx: &Context, source: &impl jellyflow::GraphSource) {
        if let Some(open) = menu
            && (ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape))
                || !open.valid(source))
        {
            *menu = None;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StudioTab {
    Mindmap,
    Study,
    Research,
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
            "study" => Self::Study,
            "research" => Self::Research,
            path if path
                .strip_prefix("research/")
                .and_then(ResearchArchetype::from_slug)
                .is_some() =>
            {
                Self::Research
            }
            "shader" => Self::Shader,
            "stress" => Self::Stress,
            _ => Self::Mindmap,
        }
    }

    pub const fn hash(self) -> &'static str {
        match self {
            Self::Mindmap => "#mindmap",
            Self::Study => "#study",
            Self::Research => "#research",
            Self::Shader => "#shader",
            Self::Stress => "#stress",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Mindmap => "Mindmap Studio",
            Self::Study => "Study Workspace",
            Self::Research => "Research",
            Self::Shader => "PBR Shader Graph",
            Self::Stress => "5,000-Node Stress",
        }
    }
}

pub struct StudioApp {
    pub active_tab: StudioTab,
    pub dark_mode: bool,
    pub mindmap: MindmapScene,
    pub study: StudyScene,
    pub research: ResearchScene,
    pub shader: ShaderScene,
    pub stress: StressScene,
    last_hash: String,
    embed_mode: bool,
}

impl StudioApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let initial_hash = read_location_hash();
        let active_tab = StudioTab::from_hash(&initial_hash);
        let dark_mode = matches!(active_tab, StudioTab::Shader | StudioTab::Stress);
        apply_visuals(&cc.egui_ctx, dark_mode);
        let embed_mode = cfg!(target_arch = "wasm32");

        Self {
            active_tab,
            dark_mode,
            mindmap: MindmapScene::new(),
            study: StudyScene::new(false),
            research: ResearchScene::new(&initial_hash),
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
        self.sync_visuals(ctx);
        if sync_browser_hash {
            write_location_hash(tab.hash());
            self.last_hash = tab.hash().to_owned();
        }
    }

    fn sync_visuals(&mut self, ctx: &Context) {
        self.dark_mode = match self.active_tab {
            StudioTab::Mindmap => self.mindmap.editor.dark,
            StudioTab::Study => self.study.dark,
            StudioTab::Research => false,
            StudioTab::Shader | StudioTab::Stress => true,
        };
        if ctx.global_style().visuals.dark_mode != self.dark_mode {
            apply_visuals(ctx, self.dark_mode);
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
                if target == StudioTab::Research {
                    self.research.follow_hash(&current);
                }
                self.switch_tab(&ctx, target, false);
            }
        }

        self.sync_visuals(&ctx);

        if self.active_tab == StudioTab::Shader
            && ctx.input(|i| i.modifiers.command && i.key_pressed(Key::F))
        {
            self.shader.status =
                "Tip: type in the Find box in the toolbar to emphasize shader nodes.".to_owned();
        }

        Panel::top("jellyflow-studio-top").show(ui, |ui| {
            ui.add_space(2.0);
            if !self.embed_mode {
                ui.horizontal_wrapped(|ui| {
                    ui.strong(RichText::new("Jellyflow Studio").size(15.0));
                    ui.separator();
                    for tab in [
                        StudioTab::Mindmap,
                        StudioTab::Study,
                        StudioTab::Research,
                        StudioTab::Shader,
                        StudioTab::Stress,
                    ] {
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
                StudioTab::Mindmap => self.mindmap.ui_toolbar(ui),
                StudioTab::Study => self.study.ui_toolbar(ui),
                StudioTab::Research => {
                    if let Some(hash) = self.research.ui_toolbar(ui) {
                        write_location_hash(&hash);
                        self.last_hash = hash;
                    }
                }
                StudioTab::Shader => self.shader.ui_toolbar(ui),
                StudioTab::Stress => self.stress.ui_toolbar(ui),
            }
            ui.add_space(2.0);
        });

        self.sync_visuals(&ctx);
        Panel::bottom("jellyflow-studio-status").show(ui, |ui| {
            ui.horizontal(|ui| {
                let status = match self.active_tab {
                    StudioTab::Mindmap => &self.mindmap.editor.status,
                    StudioTab::Study => &self.study.status,
                    StudioTab::Research => self.research.status(),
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
                StudioTab::Mindmap => self.mindmap.ui_canvas(&ctx, ui),
                StudioTab::Study => self.study.ui_canvas(&ctx, ui),
                StudioTab::Research => self.research.ui_canvas(ui),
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
fn clipboard_round_trip(cut: bool, mut step: impl FnMut(Vec<egui::Event>) -> egui::FullOutput) {
    use egui::{Event, Modifiers, OutputCommand};
    let key = |key, pressed| Event::Key {
        key,
        pressed,
        modifiers: Modifiers::COMMAND,
        physical_key: None,
        repeat: false,
    };
    let mut os = String::from("external");
    let (shortcut, echo) = if cut {
        (Key::X, Event::Cut)
    } else {
        (Key::C, Event::Copy)
    };
    let output = step(vec![key(shortcut, true), echo, key(shortcut, false)]);
    for command in output.platform_output.commands {
        if let OutputCommand::CopyText(text) = command {
            os = text;
        }
    }
    assert!(!os.is_empty() && os != "external");
    step(vec![
        key(Key::V, true),
        Event::Paste(os),
        key(Key::V, false),
    ]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_routing_maps_all_demo_scenes() {
        assert_eq!(StudioTab::from_hash(""), StudioTab::Mindmap);
        assert_eq!(StudioTab::from_hash("#mindmap"), StudioTab::Mindmap);
        assert_eq!(StudioTab::from_hash("#study"), StudioTab::Study);
        assert_eq!(StudioTab::from_hash("#shader"), StudioTab::Shader);
        assert_eq!(StudioTab::from_hash("#stress"), StudioTab::Stress);
        assert_eq!(StudioTab::from_hash("#unknown"), StudioTab::Mindmap);
    }

    #[test]
    fn shader_scene_evaluates_pbr_preview_and_bypass_live() {
        let mut scene = ShaderScene::new();
        assert!(!scene.store.graph().nodes.is_empty());
        assert!(!scene.store.graph().edges.is_empty());
        let muted = scene.canvas.engine.set_nodes_muted(
            &mut scene.store,
            vec![scene.color_ramp_node],
            true,
        );
        assert!(matches!(muted, jellyflow::ApplyOutcome::Applied(_)));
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

    fn run_headless_ui(ctx: &egui::Context, time: f64, f: impl FnMut(&mut egui::Ui)) {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 720.0),
            )),
            time: Some(time),
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw, f);
        out.textures_delta.clear();
    }

    #[test]
    fn study_outline_right_and_bilateral_have_zero_overlap_and_unclipped_frame() {
        let mut scene = StudyScene::new(false);
        let ctx = egui::Context::default();
        for step in 0..3 {
            run_headless_ui(&ctx, step as f64 * 0.05, |ui| {
                scene.ui_canvas(&ctx, ui);
            });
        }

        for mode in [
            study::StudyLayoutMode::Outline,
            study::StudyLayoutMode::Right,
            study::StudyLayoutMode::Bilateral,
        ] {
            scene.apply_layout(mode);
            let mut card_rects = Vec::new();
            let mut frame_rect = None;
            let mut member_rects = Vec::new();
            for (&id, node) in &scene.store.graph().nodes {
                let sz = scene
                    .canvas
                    .engine
                    .view()
                    .node_size(id)
                    .expect("card should have canonical measured size");
                let r = egui::Rect::from_min_size(
                    egui::pos2(node.pos.x, node.pos.y),
                    egui::vec2(sz.width, sz.height),
                );
                if node.data.is_frame {
                    frame_rect = Some(r);
                } else {
                    if node.container.is_some() {
                        member_rects.push((node.data.title.clone(), r));
                    }
                    card_rects.push((node.data.title.clone(), r));
                }
            }
            for i in 0..card_rects.len() {
                for j in (i + 1)..card_rects.len() {
                    let (ref a_name, a) = card_rects[i];
                    let (ref b_name, b) = card_rects[j];
                    assert!(
                        !a.intersects(b),
                        "{mode:?} layout overlapped `{a_name}` {a:?} and `{b_name}` {b:?}"
                    );
                }
            }
            let frame = frame_rect.expect("Synthesis Frame must exist");
            for (name, m) in member_rects {
                assert!(
                    frame.contains_rect(m),
                    "{mode:?} Synthesis Frame {frame:?} clipped member `{name}` {m:?}"
                );
            }
        }
    }

    #[test]
    fn study_initial_settle_preserves_undo_and_redo() {
        for redo_pending in [false, true] {
            let mut scene = StudyScene::new(false);
            let ctx = egui::Context::default();
            let node = scene
                .store
                .graph()
                .nodes
                .values()
                .find(|node| node.branch_parent.is_some())
                .unwrap()
                .id;
            let initial = jellyflow::CanvasPoint::new(840.0, 550.0);
            scene.store.move_nodes([(node, initial)]).unwrap();
            scene.store.clear_history();
            run_headless_ui(&ctx, 0.0, |ui| scene.ui_canvas(&ctx, ui));

            let edited = jellyflow::CanvasPoint::new(810.0, 530.0);
            assert!(scene.store.move_nodes([(node, edited)]).unwrap());
            if redo_pending {
                assert!(scene.store.undo());
            }
            let revisions = scene.store.revisions();
            run_headless_ui(&ctx, 0.05, |ui| scene.ui_canvas(&ctx, ui));
            assert_eq!(scene.store.revisions(), revisions);
            if redo_pending {
                assert!(!scene.store.can_undo());
                assert!(scene.store.redo());
                assert_eq!(scene.store.graph().nodes[&node].pos, edited);
            } else {
                assert!(scene.store.undo());
                assert_eq!(scene.store.graph().nodes[&node].pos, initial);
                assert!(!scene.store.can_undo());
            }
        }
    }

    #[test]
    fn shader_shoal_layout_is_idempotent_and_repacks_after_scramble() {
        let mut scene = ShaderScene::new();
        let ctx = egui::Context::default();
        for step in 0..3 {
            run_headless_ui(&ctx, step as f64 * 0.05, |ui| {
                scene.ui_canvas(&ctx, ui);
            });
        }

        // Initial settle already aligns with Shoal DAG; clicking Auto Layout again must be a no-op
        // even after `fit_view` changes zoom!
        assert!(
            !scene.run_shoal_layout(true),
            "Shoal DAG pass must be idempotent with zero frame width jump"
        );

        // Scrambling moves nodes; Auto Layout packs them back and becomes idempotent again.
        scene.scramble_nodes();
        assert!(
            scene.run_shoal_layout(true),
            "Shoal DAG must re-pack after scramble"
        );
        assert!(
            !scene.run_shoal_layout(true),
            "Shoal DAG must be idempotent immediately after re-packing"
        );
    }

    #[test]
    fn stress_scene_fit_all_and_zoom_presets_keep_nodes_visible() {
        let mut scene = StressScene::new(5_000);
        let ctx = egui::Context::default();
        for step in 0..3 {
            run_headless_ui(&ctx, step as f64 * 0.05, |ui| {
                scene.ui_canvas(ui);
            });
        }
        // Fit All on 5,000 nodes should not clamp out at min_zoom=0.10.
        assert!(
            scene.canvas.engine.viewport().zoom < 0.10,
            "5000-node Fit All should zoom out past 10%, got {}",
            scene.canvas.engine.viewport().zoom
        );

        // 100% Full LOD preset centers on Cluster #0 with plenty of visible cards (never blank).
        scene.canvas.reduce_motion = true;
        scene.set_zoom_preset(1.0);
        run_headless_ui(&ctx, 0.25, |ui| {
            scene.ui_canvas(ui);
        });
        let vp = scene.canvas.engine.viewport();
        assert!((vp.zoom - 1.0).abs() < 1e-3);
        let visible_count = scene
            .store
            .graph()
            .nodes
            .values()
            .filter(|n| {
                vp.screen_point_for_canvas(n.pos)
                    .is_some_and(|s| s.x >= -150.0 && s.x <= 1280.0 && s.y >= -60.0 && s.y <= 720.0)
            })
            .count();
        assert!(
            visible_count >= 20,
            "100% Full LOD preset must center on Cluster #0 with >=20 visible cards, got {visible_count}"
        );
    }

    #[test]
    fn study_external_drop_handles_child_sibling_merge_and_frame_atomically() {
        let mut scene = StudyScene::new(false);
        let ctx = egui::Context::default();
        for step in 0..3 {
            run_headless_ui(&ctx, step as f64 * 0.05, |ui| {
                scene.ui_canvas(&ctx, ui);
            });
        }
        let base_nodes = scene.store.graph().nodes.len();
        let base_edges = scene.store.graph().edges.len();

        let root_id = scene
            .store
            .graph()
            .nodes
            .values()
            .find(|n| !n.data.is_frame && n.branch_parent.is_none() && n.container.is_none())
            .expect("root study card")
            .id;
        let frame_id = scene
            .store
            .graph()
            .nodes
            .values()
            .find(|n| n.data.is_frame)
            .expect("Synthesis Frame")
            .id;

        // 1. Drop AsChild -> adds a child and reflows in 1 atomic Undo step.
        scene.apply_test_excerpt(jellyflow::DropIntent::AsChild {
            parent: root_id,
            side: jellyflow::BranchSide::Right,
        });
        assert_eq!(scene.store.graph().nodes.len(), base_nodes + 1);
        assert_eq!(scene.store.graph().edges.len(), base_edges);
        assert!(scene.store.undo());
        assert_eq!(scene.store.graph().nodes.len(), base_nodes);
        assert_eq!(scene.store.graph().edges.len(), base_edges);

        // 2. Drop InsertSibling -> inserts sibling card cleanly and reverts in 1 atomic Undo.
        scene.apply_test_excerpt(jellyflow::DropIntent::InsertSibling {
            side: None,
            parent: Some(root_id),
            before_node: None,
            after_node: None,
            sibling_order: 50,
            indicator_start: jellyflow::CanvasPoint::default(),
            indicator_end: jellyflow::CanvasPoint::default(),
        });
        assert_eq!(scene.store.graph().nodes.len(), base_nodes + 1);
        assert!(scene.store.undo());
        assert_eq!(scene.store.graph().nodes.len(), base_nodes);

        // 3. Drop MergeInto -> appends note text into target card and reverts in 1 Undo.
        let orig_excerpt = scene.store.graph().nodes[&root_id].data.excerpt.clone();
        scene.apply_test_excerpt(jellyflow::DropIntent::MergeInto { target: root_id });
        assert!(
            scene.store.graph().nodes[&root_id].data.excerpt.len() > orig_excerpt.len(),
            "MergeInto must append note into target excerpt"
        );
        assert!(scene.store.undo());
        assert_eq!(
            scene.store.graph().nodes[&root_id].data.excerpt,
            orig_excerpt
        );

        // 4. Drop InsideContainer -> adds card inside Synthesis Frame and expands frame in 1 Undo.
        let frame_w_before = scene.store.graph().nodes[&frame_id]
            .sizing
            .width
            .fixed_value()
            .unwrap_or(0.0);
        scene.apply_test_excerpt(jellyflow::DropIntent::InsideContainer {
            container: frame_id,
        });
        assert_eq!(scene.store.graph().nodes.len(), base_nodes + 1);
        let frame_w_after = scene.store.graph().nodes[&frame_id]
            .sizing
            .width
            .fixed_value()
            .unwrap_or(0.0);
        assert!(
            frame_w_after > frame_w_before,
            "dropping a 3rd card into Synthesis Frame must expand frame width ({frame_w_before} -> {frame_w_after})"
        );
        assert!(scene.store.undo());
        assert_eq!(scene.store.graph().nodes.len(), base_nodes);
    }

    #[test]
    fn study_external_sibling_insert_normalizes_adjacent_orders_in_one_undo() {
        let mut scene = StudyScene::new(false);
        let ctx = egui::Context::default();
        for frame in 0..2 {
            run_headless_ui(&ctx, f64::from(frame) * 0.05, |ui| {
                scene.ui_canvas(&ctx, ui)
            });
        }
        let graph = scene.store.graph();
        let parent = graph
            .nodes
            .values()
            .find(|node| node.data.title == "Tri-Axis Topology")
            .unwrap()
            .id;
        let mut siblings: Vec<_> = graph
            .nodes
            .values()
            .filter(|node| node.branch_parent == Some(parent))
            .map(|node| (node.sibling_order, node.id))
            .collect();
        siblings.sort_unstable();
        let [(0, before), (1, after)] = siblings.as_slice() else {
            panic!("expected the seed's adjacent sibling orders");
        };
        let (before, after) = (*before, *after);
        let edges = graph.edges.len();
        let at = jellyflow::CanvasPoint::default();
        scene.apply_test_excerpt(jellyflow::DropIntent::InsertSibling {
            side: None,
            parent: Some(parent),
            before_node: Some(before),
            after_node: Some(after),
            sibling_order: 0,
            indicator_start: at,
            indicator_end: at,
        });
        let graph = scene.store.graph();
        let inserted = graph
            .nodes
            .values()
            .find(|node| {
                node.branch_parent == Some(parent) && node.id != before && node.id != after
            })
            .unwrap()
            .id;
        assert_eq!(
            [before, inserted, after].map(|id| graph.nodes[&id].sibling_order),
            [0, 10, 20]
        );
        assert_eq!(graph.nodes[&inserted].branch_parent, Some(parent));
        assert!(
            graph
                .edges
                .values()
                .all(|edge| edge.kind == jellyflow::EdgeKind::Reference)
        );
        assert_eq!(graph.edges.len(), edges);
        assert!(scene.store.undo());
        assert!(!scene.store.can_undo());
        assert!(!scene.store.graph().nodes.contains_key(&inserted));
        assert_eq!(
            [before, after].map(|id| scene.store.graph().nodes[&id].sibling_order),
            [0, 1]
        );
        assert_eq!(scene.store.graph().edges.len(), edges);
        assert!(scene.store.redo());
        assert_eq!(
            [before, inserted, after].map(|id| scene.store.graph().nodes[&id].sibling_order),
            [0, 10, 20]
        );
    }
}
