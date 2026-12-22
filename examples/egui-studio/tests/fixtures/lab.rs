{
    use jellyflow::*;
    use jellyflow_egui::{CanvasTheme, FlowCanvasState};

    let mut profile = CanvasProfile::mindmap();
    profile.motion = MotionProfile::for_preset(MotionPreset::Instant);
    let mut scene: SceneSettings = profile.scene;
    scene.zoom_measurement_policy = ZoomMeasurementPolicy::Live;
    scene.side_anchor_fan_out = SideAnchorFanOutPolicy::balanced();
    scene.edge_crossings = EdgeCrossingPolicy::subtle();
    scene.edge_lod_policy = EdgeLodPolicy::adaptive();
    scene.offscreen_indicators = OffscreenIndicatorPolicy::standard();
    profile.scene = scene;

    let theme = CanvasTheme::high_contrast_light();
    let mut canvas = FlowCanvasState::new(profile);
    canvas.appearance.theme = theme;
    canvas.set_debug_overlay(DebugOverlayOptions::hud());
    canvas
}
