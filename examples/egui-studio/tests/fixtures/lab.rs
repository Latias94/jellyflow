{
    use jellyflow::*;
    use jellyflow_egui::{CanvasAppearance, CanvasTheme, FlowCanvasState};

    let mut profile = CanvasProfile::mindmap();
    profile.motion = MotionProfile::for_preset(MotionPreset::Instant);
    let mut scene: SceneSettings = profile.scene;
    scene.zoom_measurement_policy = ZoomMeasurementPolicy::Live;
    scene.side_anchor_fan_out = SideAnchorFanOutPolicy::balanced();
    scene.edge_crossings = EdgeCrossingPolicy::subtle();
    scene.edge_lod_policy = EdgeLodPolicy::adaptive();
    scene.offscreen_indicators = OffscreenIndicatorPolicy::standard();
    scene.resize_handle_style = ResizeHandleStyle::EdgeHitOnly;
    profile.scene = scene;
    profile.connection.node_handle_trigger = ConnectTriggerMode::ClickEmitOrDrag;
    profile.frame_budget = FrameBudgetPolicy {
        max_dirty_routes_per_frame: Some(16),
        crossing_budget: CrossingBudgetPolicy::MinZoom(0.65),
    };

    let theme = CanvasTheme::high_contrast_light();
    let chrome = CanvasChromeStyle::egui_defaults()
        .with_connect_handle_visual_style(ConnectHandleVisualStyle::AlwaysPlus)
        .with_connect_handle_hover_glyph(ConnectHandleGlyph::DirectionalArrow);
    let appearance = CanvasAppearance::default()
        .with_comfortable_hit_targets()
        .with_theme(theme)
        .with_chrome(chrome);
    let mut canvas = FlowCanvasState::new(profile).with_appearance(appearance);
    canvas.set_debug_overlay(DebugOverlayOptions::hud());
    canvas
}
