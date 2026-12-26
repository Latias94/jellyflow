{
    use jellyflow::*;
    use jellyflow_egui::{CanvasAppearance, CanvasTheme, FlowCanvasState};

    let mut profile = CanvasProfile::mindmap();
    profile.motion = MotionProfile::for_preset(MotionPreset::Instant);
    let mut scene: SceneSettings = profile.scene;
    scene.minimap.placement = MiniMapPlacement::BottomRight;
    scene.minimap.size = ViewSize::new(160.0, 102.0);
    scene.minimap.min_viewport = ViewSize::new(420.0, 260.0);
    scene.minimap.insets = ViewInsets::new(8.0, 8.0, 8.0, 8.0);
    scene.minimap.inner_padding_px = 8.0;
    scene.summary_bracket_shape = SummaryBracketShape::SquareBracket;
    scene.zoom_measurement_policy = ZoomMeasurementPolicy::Live;
    scene.side_anchor_fan_out = SideAnchorFanOutPolicy::balanced();
    scene.edge_crossings = EdgeCrossingPolicy::subtle();
    scene.edge_lod_policy = EdgeLodPolicy::adaptive();
    scene.offscreen_indicators = OffscreenIndicatorPolicy::standard();
    scene.resize_handle_style = ResizeHandleStyle::EdgeHitOnly;
    profile.scene = scene;
    profile.connection.node_body_connect_modifier = NodeBodyConnectModifier::AltShift;
    profile.connection.node_handle_trigger = ConnectTriggerMode::ClickEmitOrDrag;
    profile.frame_budget = FrameBudgetPolicy::strict();

    let theme = CanvasTheme::high_contrast_light();
    let chrome = CanvasChromeStyle::egui_defaults()
        .with_connect_handle_visual_style(ConnectHandleVisualStyle::AlwaysPlus)
        .with_connect_handle_hover_glyph(ConnectHandleGlyph::DirectionalArrow);
    let mut appearance = CanvasAppearance::default()
        .with_comfortable_hit_targets()
        .with_theme(theme)
        .with_background(CanvasBackground::new(BackgroundPattern::Dots { spacing: 28.0, radius: 1.0, major_every: 0, major_radius: 1.5 }).with_fade_at_low_zoom(true))
        .with_edge_emphasis(EdgeEmphasisMode::Default)
        .with_edge_width(2.0)
        .with_minimap_style(CanvasTheme::floating_minimap_light())
        .with_chrome(chrome);
    appearance.minimap_show_edges = true;
    appearance.minimap_max_edges = Some(2000);
    let mut canvas = FlowCanvasState::new(profile).with_appearance(appearance);
    canvas.set_debug_overlay(DebugOverlayOptions::hud());
    canvas
}
