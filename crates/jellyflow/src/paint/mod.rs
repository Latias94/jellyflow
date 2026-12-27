//! Geometry in pane-local logical pixels. Adapters supply color, clipping and window offsets.
pub mod drop_preview;
pub mod edge_ink;
pub mod edge_label_pass;
pub mod gradient_bands;
pub mod interaction_overlay;
pub mod lasso;
pub mod palette;
pub mod ribbon_mesh;
pub mod style;
pub use palette::*;
/// Preview wires use the same connection kind as committed wires.
pub type ConnectionPreviewKind = crate::EdgeKind;
pub type EdgeInkStyle<C = Rgba8> = EdgeStyle<C>;
pub mod vignette;
mod visuals;
pub use visuals::{
    ExitingNodeStyle, IndicatorGeometry, MiniMapNodeInk, resolve_exiting_node_style,
    resolve_indicator_geometry, resolve_minimap_node_ink, rounded_rect_outline_into,
};

pub use crate::stroke::{EdgeEmphasisMode, EdgeEmphasisScale};
pub use crate::swr_cache::{RasterRequest, RasterSlot, SwrLookup, SwrRasterCache, SwrRequest};
pub use crate::{
    BackgroundPattern, BackgroundVignette, CanvasBackground, place_overlay_avoiding_panel,
};
use crate::{ViewPoint, ViewRect, ViewSize};
pub use drop_preview::{
    DropPreviewFrameInputs, DropPreviewLabels, DropPreviewPrimitive, DropPreviewScene,
    DropPreviewStyle, build_drop_preview_primitives,
};
pub use edge_ink::{
    EdgeInkInput, EdgeInkPalette, EdgeInkPlan, EdgeInkPlanOptions, ResolvedEdgeInk,
    resolve_edge_ink,
};
pub use edge_label_pass::{EdgeLabelFeedback, EdgeLabelPass, EdgeLabelPassScratch};
pub use gradient_bands::{GradientBand, GradientBandBuilder};
pub use interaction_overlay::{
    InteractionOverlayScene, OverlayLayer, OverlayPrimitive, build_interaction_overlay_primitives,
};
pub use lasso::{MAX_SCANLINES, walk_even_odd_scanlines};
pub use ribbon_mesh::{RibbonMeshBuilder, RibbonMeshOptions, RibbonVertex};
pub use style::{
    CanvasChromeStyle, ConnectHandleGlyph, ConnectHandleVisualStyle, ContainerHullOverride,
    ContainerHullStyle, EdgeHalo, EdgeStyle, EdgeStyleField, EdgeStyleTarget, LabelKnockout,
    MinHitSizes, MiniMapNodeStyle, MiniMapShadow, MiniMapStyle, NodeChromeHint,
    OffscreenIndicatorStyle, OverlayRenderHints, concentric_radius, concentric_radius_for_rect,
    resolve_container_hull, should_dim_edge_label,
};
pub use vignette::{VignetteTrapezoid, build_vignette_trapezoids};

fn centered(p: ViewPoint, size: ViewSize) -> ViewRect {
    ViewRect::new(
        ViewPoint::new(p.x - size.width * 0.5, p.y - size.height * 0.5),
        size,
    )
}
fn expanded(rect: ViewRect, pad: f32) -> ViewRect {
    ViewRect::new(
        ViewPoint::new(rect.left() - pad, rect.top() - pad),
        ViewSize::new(rect.size.width + 2. * pad, rect.size.height + 2. * pad),
    )
}
