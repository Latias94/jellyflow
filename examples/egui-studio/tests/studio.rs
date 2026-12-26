#![forbid(unsafe_code)]

use egui::{Event, Key, Modifiers, Shape};
use egui_studio::{StudioApp, StudioTab};
use jellyflow::{
    CanvasPoint, ConnectHandleGlyph, ConnectHandleVisualStyle, ConnectTriggerMode,
    DebugOverlayOptions, EdgeCrossingPolicy, EdgeLodPolicy, FrameBudgetPolicy, MotionPreset,
    MotionProfile, OffscreenIndicatorPolicy, ResizeHandleStyle, SideAnchorFanOutPolicy,
    ZoomMeasurementPolicy,
};
use jellyflow_egui::CanvasTheme;

#[test]
fn hash_routing_maps_all_demo_scenes() {
    assert_eq!(StudioTab::from_hash(""), StudioTab::Mindmap);
    assert_eq!(StudioTab::from_hash("#mindmap"), StudioTab::Mindmap);
    assert_eq!(StudioTab::from_hash("#study"), StudioTab::Study);
    assert_eq!(StudioTab::from_hash("#shader"), StudioTab::Shader);
    assert_eq!(StudioTab::from_hash("#stress"), StudioTab::Stress);
    assert_eq!(StudioTab::from_hash("#unknown"), StudioTab::Mindmap);
}

fn app(ctx: &egui::Context) -> StudioApp {
    StudioApp::new(&eframe::CreationContext::_new_kittest(ctx.clone()))
}

#[test]
fn shader_scene_evaluates_pbr_preview_and_bypass_live() {
    let mut scene = app(&egui::Context::default()).shader;
    assert!(!scene.store.graph().nodes.is_empty());
    assert!(!scene.store.graph().edges.is_empty());
    let muted =
        scene
            .canvas
            .engine
            .set_nodes_muted(&mut scene.store, vec![scene.color_ramp_node], true);
    assert!(matches!(muted, jellyflow::ApplyOutcome::Applied(_)));
    assert!(scene.store.graph().nodes[&scene.color_ramp_node].muted);
    assert!(scene.store.undo());
    assert!(!scene.store.graph().nodes[&scene.color_ramp_node].muted);
}

#[test]
fn study_and_stress_scenes_initialize_cleanly() {
    let mut app = app(&egui::Context::default());
    assert!(app.study.store.graph().nodes.len() >= 10);
    app.stress.rebuild(500);
    assert_eq!(app.stress.store.graph().nodes.len(), 500);
}

#[test]
fn study_initial_settle_preserves_undo_and_redo() {
    for redo_pending in [false, true] {
        let ctx = egui::Context::default();
        let mut scene = app(&ctx).study;
        let node = scene
            .store
            .graph()
            .nodes
            .values()
            .find(|node| node.branch_parent.is_some())
            .unwrap()
            .id;
        let initial = CanvasPoint::new(840.0, 550.0);
        let input = |time| egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280., 720.),
            )),
            time: Some(time),
            ..Default::default()
        };
        scene.store.move_nodes([(node, initial)]).unwrap();
        scene.store.clear_history();
        ctx.run_ui(input(0.0), |ui| scene.ui_canvas(&ctx, ui))
            .textures_delta
            .clear();

        let edited = CanvasPoint::new(810.0, 530.0);
        assert!(scene.store.move_nodes([(node, edited)]).unwrap());
        if redo_pending {
            assert!(scene.store.undo());
        }
        let revisions = scene.store.revisions();
        ctx.run_ui(input(0.05), |ui| scene.ui_canvas(&ctx, ui))
            .textures_delta
            .clear();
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

struct Studio {
    app: StudioApp,
    ctx: egui::Context,
    time: f64,
}

impl Studio {
    fn new(tab: StudioTab) -> Self {
        let ctx = egui::Context::default();
        let mut app = app(&ctx);
        app.active_tab = tab;
        let mut studio = Self { app, ctx, time: 0. };
        for _ in 0..4 {
            studio.frame(vec![]);
        }
        studio
    }

    fn frame(&mut self, events: Vec<Event>) -> egui::FullOutput {
        self.time += 0.05;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280., 800.),
            )),
            time: Some(self.time),
            events,
            focused: true,
            ..Default::default()
        };
        let mut output = self.ctx.run_ui(input, |ui| self.app.show(ui));
        output.textures_delta.clear();
        output
    }

    fn shortcut(&mut self, key: Key, modifiers: Modifiers) {
        self.frame(keys(key, modifiers));
    }

    fn click(&mut self, label: &str) -> egui::FullOutput {
        self.click_after_x(label, 980.)
    }

    fn click_after_x(&mut self, label: &str, min_x: f32) -> egui::FullOutput {
        let output = self.frame(vec![]);
        let pos = output
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.text() == label && t.pos.x > min_x => {
                    Some(t.visual_bounding_rect().center())
                }
                _ => None,
            })
            .min_by(|a, b| a.y.total_cmp(&b.y))
            .unwrap_or_else(|| panic!("missing control {label}"));
        let button = |pressed| Event::PointerButton {
            pos,
            pressed,
            button: egui::PointerButton::Primary,
            modifiers: Modifiers::NONE,
        };
        self.frame(vec![Event::PointerMoved(pos), button(true)]);
        self.frame(vec![button(false)])
    }
}

fn keys(key: Key, modifiers: Modifiers) -> Vec<Event> {
    [true, false]
        .map(|pressed| Event::Key {
            key,
            pressed,
            modifiers,
            physical_key: None,
            repeat: false,
        })
        .into()
}

#[test]
fn lab_shortcuts_respect_composition_and_text_focus() {
    let mut s = Studio::new(StudioTab::Mindmap);
    s.shortcut(Key::L, Modifiers::ALT);
    assert!(s.app.lab_open);
    s.shortcut(Key::F12, Modifiers::NONE);
    assert!(!s.app.lab_open);
    for overlay in [DebugOverlayOptions::hud(), DebugOverlayOptions::Off] {
        s.shortcut(Key::F12, Modifiers::SHIFT);
        assert!(!s.app.lab_open);
        assert_eq!(s.app.active_canvas().debug_overlay(), overlay);
    }
    let mut events = vec![Event::Ime(egui::ImeEvent::Preedit {
        text: "ni".into(),
        active_range_chars: None,
    })];
    events.extend(keys(Key::F12, Modifiers::NONE));
    s.frame(events);
    assert!(!s.app.lab_open);
    let mut s = Studio::new(StudioTab::Shader);
    s.shortcut(Key::F, Modifiers::COMMAND);
    assert!(s.ctx.text_edit_focused());
    s.shortcut(Key::L, Modifiers::ALT);
    s.shortcut(Key::F12, Modifiers::SHIFT);
    assert!(!s.app.lab_open);
    assert_eq!(
        s.app.shader.canvas.debug_overlay(),
        DebugOverlayOptions::Off
    );
}

#[test]
fn shader_inspector_and_lab_share_one_slot() {
    let mut s = Studio::new(StudioTab::Shader);
    let width = s.app.shader.canvas.engine.viewport_size().width;
    assert!(width > 980. && width < 1060.);
    for (label, lab) in [("Lab", true), ("Inspector", false)] {
        s.click(label);
        let output = s.frame(vec![]);
        assert_eq!(s.app.lab_open, lab);
        assert_eq!(s.app.shader.canvas.engine.viewport_size().width, width);
        let visible = |label| {
            output
                .shapes
                .iter()
                .any(|s| matches!(&s.shape, Shape::Text(t) if t.galley.text() == label))
        };
        assert_eq!(visible("Live PBR Preview"), !lab);
        assert_eq!(visible("Motion preset"), lab);
    }
}

#[test]
fn lab_controls_apply_live_copy_and_reset_without_leaking_across_tabs() {
    let mut s = Studio::new(StudioTab::Study);
    let original = s.app.study.canvas.appearance.theme.clone();
    let before = *s.app.study.canvas.engine.profile();
    s.click("Lab");
    assert!(s.app.lab_open);
    for label in [
        "Instant",
        "Always measure",
        "Balanced",
        "Subtle (10 px)",
        "Adaptive",
        "Standard",
        "High contrast (AAA)",
        "HUD",
        "Interaction",
        "Edge only",
        "Click or drag",
        "Always +",
        "Arrow",
        "Strict (16)",
    ] {
        s.click(label);
    }
    let canvas = &s.app.study.canvas;
    let p = canvas.engine.profile();
    assert_eq!(p.motion, MotionProfile::for_preset(MotionPreset::Instant));
    assert_eq!(p.scene.zoom_measurement_policy, ZoomMeasurementPolicy::Live);
    assert_eq!(
        p.scene.side_anchor_fan_out,
        SideAnchorFanOutPolicy::balanced()
    );
    assert_eq!(p.scene.edge_crossings, EdgeCrossingPolicy::subtle());
    assert_eq!(p.scene.edge_lod_policy, EdgeLodPolicy::adaptive());
    assert_eq!(
        p.scene.offscreen_indicators,
        OffscreenIndicatorPolicy::standard()
    );
    assert_eq!(p.scene.resize_handle_style, ResizeHandleStyle::EdgeHitOnly);
    assert_eq!(
        p.connection.node_handle_trigger,
        ConnectTriggerMode::ClickEmitOrDrag
    );
    assert_eq!(p.frame_budget, FrameBudgetPolicy::strict());
    assert_eq!(
        canvas.appearance.chrome.connect_handle_visual_style,
        ConnectHandleVisualStyle::AlwaysPlus
    );
    assert_eq!(
        canvas.appearance.chrome.connect_handle_hover_glyph,
        ConnectHandleGlyph::DirectionalArrow
    );
    assert_eq!(canvas.appearance.theme, CanvasTheme::high_contrast_light());
    assert_eq!(canvas.debug_overlay(), DebugOverlayOptions::hud());
    let output = s.click("Copy Rust");
    let snippet = s.app.lab_snippet();
    assert!(
        output
            .platform_output
            .commands
            .contains(&egui::OutputCommand::CopyText(snippet.clone()))
    );
    assert_eq!(
        snippet,
        include_str!("fixtures/lab.rs").replace("\r\n", "\n").trim()
    );
    let compiled = include!("fixtures/lab.rs");
    assert_eq!(compiled.debug_overlay(), s.app.study.canvas.debug_overlay());
    assert_eq!(compiled.appearance, s.app.study.canvas.appearance);
    assert_eq!(
        compiled.engine.profile().scene.minimap,
        s.app.study.canvas.engine.profile().scene.minimap
    );
    assert_eq!(
        compiled.appearance.theme,
        s.app.study.canvas.appearance.theme
    );
    assert_eq!(
        compiled.appearance.chrome.connect_handle_visual_style,
        s.app
            .study
            .canvas
            .appearance
            .chrome
            .connect_handle_visual_style
    );
    assert_eq!(
        compiled.appearance.chrome.connect_handle_hover_glyph,
        s.app
            .study
            .canvas
            .appearance
            .chrome
            .connect_handle_hover_glyph
    );
    assert_eq!(
        compiled.appearance.min_hit_sizes.adornment,
        jellyflow::ViewSize::new(28., 28.)
    );
    assert_eq!(
        compiled.engine.profile().motion,
        s.app.study.canvas.engine.profile().motion
    );
    assert_eq!(
        compiled.engine.profile().scene.resize_handle_style,
        s.app
            .study
            .canvas
            .engine
            .profile()
            .scene
            .resize_handle_style
    );
    assert_eq!(
        compiled.engine.profile().connection.node_handle_trigger,
        s.app
            .study
            .canvas
            .engine
            .profile()
            .connection
            .node_handle_trigger
    );
    assert_eq!(
        compiled.engine.profile().frame_budget,
        s.app.study.canvas.engine.profile().frame_budget
    );
    s.click("Scene");
    s.click("All");
    assert_eq!(
        s.app.study.canvas.debug_overlay(),
        DebugOverlayOptions::all()
    );
    for (label, field) in [
        ("Stats HUD", "stats_hud"),
        ("Hit rects", "hit_rects"),
        ("Port anchors", "port_anchors"),
        ("Spatial bounds", "spatial_bounds"),
        ("Label obstacles", "label_obstacles"),
        ("LOD badges", "lod_badges"),
    ] {
        s.click(label);
        let DebugOverlayOptions::Active(l) = s.app.study.canvas.debug_overlay() else {
            panic!("missing custom layers")
        };
        let flags = [
            l.stats_hud,
            l.hit_rects,
            l.port_anchors,
            l.spatial_bounds,
            l.label_obstacles,
            l.lod_badges,
        ];
        assert_eq!(flags.iter().filter(|&&v| v).count(), 5);
        assert!(
            !s.app
                .lab_snippet()
                .contains(&format!("layers.{field} = true"))
        );
        s.click(label);
        assert_eq!(
            s.app.study.canvas.debug_overlay(),
            DebugOverlayOptions::all()
        );
    }
    s.app.active_tab = StudioTab::Research;
    s.frame(vec![]);
    let research = s.app.active_canvas();
    assert_eq!(research.debug_overlay(), DebugOverlayOptions::Off);
    assert_eq!(
        research.engine.profile().scene.resize_handle_style,
        ResizeHandleStyle::CornersWithEdgeHit
    );
    assert_eq!(
        research.engine.profile().connection.node_handle_trigger,
        ConnectTriggerMode::DragOnly
    );
    assert_eq!(
        research.engine.profile().frame_budget,
        FrameBudgetPolicy::default()
    );
    assert_eq!(
        research.appearance.chrome.connect_handle_visual_style,
        ConnectHandleVisualStyle::Progressive
    );
    assert_eq!(
        research.appearance.chrome.connect_handle_hover_glyph,
        ConnectHandleGlyph::Plus
    );
    s.app.active_tab = StudioTab::Study;
    s.click("High contrast (AAA)");
    assert_eq!(s.app.study.canvas.appearance.theme, original);
    s.click("Reset Defaults");
    assert_eq!(s.app.study.canvas.debug_overlay(), DebugOverlayOptions::Off);
    assert_eq!(s.app.study.canvas.engine.profile().motion, before.motion);
    assert_eq!(s.app.study.canvas.engine.profile().scene, before.scene);
    assert_eq!(
        s.app
            .study
            .canvas
            .engine
            .profile()
            .connection
            .node_handle_trigger,
        before.connection.node_handle_trigger
    );
    assert_eq!(
        s.app.study.canvas.engine.profile().frame_budget,
        before.frame_budget
    );
    assert_eq!(
        s.app
            .study
            .canvas
            .appearance
            .chrome
            .connect_handle_visual_style,
        ConnectHandleVisualStyle::Progressive
    );
    assert_eq!(
        s.app
            .study
            .canvas
            .appearance
            .chrome
            .connect_handle_hover_glyph,
        ConnectHandleGlyph::Plus
    );
}

#[test]
fn lab_keeps_one_drawer_and_preserves_each_scene_when_switching() {
    let mut s = Studio::new(StudioTab::Research);
    let review_width = s.app.active_canvas().engine.viewport_size().width;
    s.shortcut(Key::F12, Modifiers::NONE);
    for (tab, preset) in [
        (StudioTab::Research, MotionPreset::Snappy),
        (StudioTab::Mindmap, MotionPreset::Fluid),
        (StudioTab::Shader, MotionPreset::Snappy),
        (StudioTab::Stress, MotionPreset::Snappy),
        (StudioTab::Study, MotionPreset::Fluid),
    ] {
        s.app.active_tab = tab;
        s.frame(vec![]);
        let canvas = s.app.active_canvas();
        assert_eq!(canvas.engine.profile().motion.preset, preset);
        assert!(canvas.engine.viewport_size().width > 980., "{tab:?}");
        assert_eq!(
            canvas.engine.profile().scene.edge_crossings,
            EdgeCrossingPolicy::Off
        );
        assert_eq!(
            canvas.engine.profile().scene.side_anchor_fan_out,
            SideAnchorFanOutPolicy::Off
        );
        s.click("Instant");
        s.click("High contrast (AAA)");
        let theme = if s.app.dark_mode {
            CanvasTheme::high_contrast_dark()
        } else {
            CanvasTheme::high_contrast_light()
        };
        assert_eq!(s.app.active_canvas().appearance.theme, theme);
        assert_eq!(
            s.app.active_canvas().engine.profile().motion.preset,
            MotionPreset::Instant
        );
    }
    s.app.active_tab = StudioTab::Research;
    s.app.research.follow_hash("#research/graph");
    s.frame(vec![]);
    assert_eq!(
        s.app.active_canvas().engine.profile().motion.preset,
        MotionPreset::Instant
    );
    assert_eq!(
        s.app.active_canvas().appearance.theme,
        CanvasTheme::high_contrast_light()
    );
    s.click("Reset Defaults");
    assert_eq!(
        s.app.active_canvas().appearance.theme.surface.background,
        egui::Color32::from_rgb(249, 250, 252)
    );
    s.app.research.follow_hash("#research/tree");
    s.shortcut(Key::F12, Modifiers::NONE);
    assert_eq!(
        s.app.active_canvas().engine.viewport_size().width,
        review_width
    );
}

#[test]
fn research_drawers_refit_an_untouched_view_and_preserve_manual_navigation() {
    let mut s = Studio::new(StudioTab::Research);
    let fitted = s.app.active_canvas().engine.viewport();
    s.click_after_x("Outline & Review", 0.);
    s.frame(vec![]);
    let wide = s.app.active_canvas().engine.viewport_size().width;
    assert_ne!(s.app.active_canvas().engine.viewport(), fitted);
    let canvas = s.app.active_canvas();
    assert!(canvas.set_zoom(1.3, None));
    canvas.pan_by(jellyflow::ViewDelta::new(75., -30.), None);
    let manual = canvas.engine.viewport();
    for lab in [true, false] {
        for open in [true, false] {
            if lab {
                s.shortcut(Key::F12, Modifiers::NONE);
            } else {
                s.click_after_x("Outline & Review", 0.);
            }
            s.frame(vec![]);
            let engine = &s.app.active_canvas().engine;
            assert_eq!(engine.viewport_size().width < wide, open);
            assert_eq!(engine.viewport(), manual);
        }
    }
}

#[test]
fn idle_lab_reports_the_settled_canvas_without_polling() {
    let mut s = Studio::new(StudioTab::Research);
    s.app.research.follow_hash("#research/graph");
    s.shortcut(Key::F12, Modifiers::NONE);
    for _ in 0..8 {
        s.frame(vec![]);
    }
    let output = s.frame(vec![]);
    assert!(s.app.active_canvas().wake_demand().is_idle());
    assert!(
        output.viewport_output[&egui::ViewportId::ROOT]
            .repaint_delay
            .as_secs_f32()
            > 1.
    );
    for text in [
        "24 / 0 / 24",
        "23 / 0 / 23",
        "idle",
        "Spatial cells",
        "Protocol",
        "0 / 0 / 0",
        "Copy Rust",
        "Reset Defaults",
    ] {
        let (rect, clip) = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.text() == text => {
                    Some((t.visual_bounding_rect(), s.clip_rect))
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing {text}"));
        assert!(
            clip.contains_rect(rect),
            "clipped {text} at {rect:?} within {clip:?}"
        );
    }
}

#[test]
fn lab_v018_tactile_and_budget_variants_apply_per_tab_and_emit_snippets() {
    let mut s = Studio::new(StudioTab::Mindmap);
    s.click("Lab");
    s.click("Interaction");

    s.click("8-handle");
    s.click("Dot only");
    s.click("No glyph");
    s.click("64 / defer");

    let mindmap = s.app.active_canvas();
    assert_eq!(
        mindmap.engine.profile().scene.resize_handle_style,
        ResizeHandleStyle::EightHandles
    );
    assert_eq!(
        mindmap.appearance.chrome.connect_handle_visual_style,
        ConnectHandleVisualStyle::DotOnly
    );
    assert_eq!(
        mindmap.appearance.chrome.connect_handle_hover_glyph,
        ConnectHandleGlyph::None
    );
    assert_eq!(
        mindmap.engine.profile().frame_budget,
        FrameBudgetPolicy::balanced()
    );

    let snippet = s.app.lab_snippet();
    assert!(snippet.contains("ResizeHandleStyle::EightHandles"));
    assert!(snippet.contains("ConnectHandleVisualStyle::DotOnly"));
    assert!(snippet.contains("ConnectHandleGlyph::None"));
    assert!(snippet.contains("profile.frame_budget = FrameBudgetPolicy::balanced();"));
    assert!(snippet.contains(".with_comfortable_hit_targets()"));

    // Must not leak into Stress tab.
    s.app.active_tab = StudioTab::Stress;
    s.frame(vec![]);
    let stress = &s.app.stress.canvas;
    assert_eq!(
        stress.engine.profile().scene.resize_handle_style,
        ResizeHandleStyle::CornersWithEdgeHit
    );
    assert_eq!(
        stress.engine.profile().frame_budget,
        FrameBudgetPolicy::default()
    );
    let default_snippet = s.app.lab_snippet();
    assert!(!default_snippet.contains("resize_handle_style"));
    assert!(!default_snippet.contains("frame_budget"));
    assert!(!default_snippet.contains("node_handle_trigger"));
    assert!(!default_snippet.contains("with_chrome"));
    assert!(default_snippet.contains(".with_comfortable_hit_targets()"));

    // Switching back to Mindmap restores Mindmap settings; Reset Defaults clears them.
    s.app.active_tab = StudioTab::Mindmap;
    s.frame(vec![]);
    assert_eq!(
        s.app
            .active_canvas()
            .engine
            .profile()
            .scene
            .resize_handle_style,
        ResizeHandleStyle::EightHandles
    );
    s.click("Reset Defaults");
    let mindmap = s.app.active_canvas();
    assert_eq!(
        mindmap.engine.profile().scene.resize_handle_style,
        ResizeHandleStyle::CornersWithEdgeHit
    );
    assert_eq!(
        mindmap.engine.profile().frame_budget,
        FrameBudgetPolicy::default()
    );
    assert_eq!(
        mindmap.appearance.chrome.connect_handle_visual_style,
        ConnectHandleVisualStyle::Progressive
    );
    assert_eq!(
        mindmap.appearance.chrome.connect_handle_hover_glyph,
        ConnectHandleGlyph::Plus
    );
}

#[test]
fn stress_card_grid_reflow_uses_stamped_layout_atomically() {
    let mut s = Studio::new(StudioTab::Stress);
    s.app.stress.rebuild(200);
    s.frame(vec![]);
    let before: Vec<_> = s
        .app
        .stress
        .store
        .graph()
        .nodes
        .iter()
        .map(|(&id, n)| (id, n.pos))
        .collect();
    assert!(s.app.stress.reflow_card_grid());
    let after: Vec<_> = s
        .app
        .stress
        .store
        .graph()
        .nodes
        .iter()
        .map(|(&id, n)| (id, n.pos))
        .collect();
    assert_ne!(before, after);
    assert!(s.app.stress.store.undo());
    let undone: Vec<_> = s
        .app
        .stress
        .store
        .graph()
        .nodes
        .iter()
        .map(|(&id, n)| (id, n.pos))
        .collect();
    assert_eq!(before, undone);
}

#[test]
fn lab_connect_handles_and_body_drag_connect_controls_isolate_per_tab_and_emit_snippets() {
    use jellyflow::{NodeBodyConnectModifier, NodeConnectHandleVisibility};

    let mut s = Studio::new(StudioTab::Study);
    s.app.lab_open = true;
    s.frame(vec![]);
    s.click("Interaction");

    // Defaults: Study has Nearest + AltShift; Shader has Hidden + Disabled.
    assert!(
        s.app
            .study
            .canvas
            .engine
            .profile()
            .connection
            .show_node_connect_handles
    );
    assert_eq!(
        s.app
            .study
            .canvas
            .engine
            .profile()
            .connection
            .node_connect_handle_visibility,
        NodeConnectHandleVisibility::NearestSideOnHover
    );
    assert_eq!(
        s.app
            .study
            .canvas
            .engine
            .profile()
            .connection
            .node_body_connect_modifier,
        NodeBodyConnectModifier::AltShift
    );

    // Toggle Study to All 4 + Alt body drag-connect and verify live state + Copy Rust snippet.
    s.click("All 4");
    s.click("Alt");
    let conn = s.app.study.canvas.engine.profile().connection;
    assert!(conn.show_node_connect_handles);
    assert_eq!(
        conn.node_connect_handle_visibility,
        NodeConnectHandleVisibility::HoveredOrSelected
    );
    assert_eq!(
        conn.node_body_connect_modifier,
        NodeBodyConnectModifier::Alt
    );
    let snippet_all = s.app.lab_snippet();
    assert!(snippet_all.contains("NodeConnectHandleVisibility::HoveredOrSelected"));
    assert!(snippet_all.contains("NodeBodyConnectModifier::Alt"));

    // Toggle Study to Hidden + Off and verify live state + snippet.
    s.click("Hidden");
    s.click("Off");
    let conn = s.app.study.canvas.engine.profile().connection;
    assert!(!conn.show_node_connect_handles);
    assert_eq!(
        conn.node_body_connect_modifier,
        NodeBodyConnectModifier::Disabled
    );
    let snippet_hidden = s.app.lab_snippet();
    assert!(snippet_hidden.contains("show_node_connect_handles = false"));
    assert!(!snippet_hidden.contains("node_body_connect_modifier"));

    // Switching to Research / Shader must not leak Study's handle or modifier choices.
    s.app.active_tab = StudioTab::Research;
    s.frame(vec![]);
    assert!(
        !s.app
            .active_canvas()
            .engine
            .profile()
            .connection
            .show_node_connect_handles
    );
    assert_eq!(
        s.app
            .active_canvas()
            .engine
            .profile()
            .connection
            .node_body_connect_modifier,
        NodeBodyConnectModifier::Disabled
    );

    // Switching back to Study preserves Hidden + Off until Reset Defaults restores Nearest + AltShift.
    s.app.active_tab = StudioTab::Study;
    s.frame(vec![]);
    assert!(
        !s.app
            .study
            .canvas
            .engine
            .profile()
            .connection
            .show_node_connect_handles
    );
    s.click("Reset Defaults");
    let restored = s.app.study.canvas.engine.profile().connection;
    assert!(restored.show_node_connect_handles);
    assert_eq!(
        restored.node_connect_handle_visibility,
        NodeConnectHandleVisibility::NearestSideOnHover
    );
    assert_eq!(
        restored.node_body_connect_modifier,
        NodeBodyConnectModifier::AltShift
    );
}

#[test]
fn default_appearance_preserves_live_and_restored_minimap_placement() {
    use jellyflow::{CanvasProfile, GraphStore, MiniMapPlacement, ViewPoint};
    use jellyflow_egui::{FlowCanvasCallbacks, FlowCanvasState, NodeRenderContext};
    let mut profile = CanvasProfile::default();
    profile.scene.minimap.placement = MiniMapPlacement::TopLeft;
    let json = serde_json::to_string(&profile.scene).unwrap();
    for scene in [profile.scene, serde_json::from_str(&json).unwrap()] {
        profile.scene = scene;
        let ctx = egui::Context::default();
        let mut canvas = FlowCanvasState::new(profile);
        let mut graph = jellyflow::Graph::new();
        graph.add_node(
            jellyflow::Node::new("Topic", CanvasPoint::new(120., 80.), ())
                .with_fixed_size(jellyflow::CanvasSize::new(100., 50.)),
        );
        let mut store = GraphStore::new(graph);
        let mut render = |canvas: &mut FlowCanvasState| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(800., 600.),
                    )),
                    ..Default::default()
                },
                |ui| {
                    let mut node =
                        |_: &mut egui::Ui, _: &GraphStore, _: &mut NodeRenderContext<'_>| {};
                    canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut node));
                },
            );
            output.textures_delta.clear();
        };
        render(&mut canvas);
        assert_eq!(
            canvas.engine.profile().scene.minimap.placement,
            MiniMapPlacement::TopLeft
        );
        assert_eq!(
            canvas.minimap_bounds().unwrap().origin,
            ViewPoint::new(scene.minimap.insets.left, scene.minimap.insets.top)
        );
        let mut hidden = scene;
        hidden.minimap.placement = MiniMapPlacement::Hidden;
        canvas.set_scene_settings(hidden);
        assert!(canvas.engine.minimap_panel_rect().is_none());
        render(&mut canvas);
        assert!(canvas.minimap_bounds().is_none());
    }
}
