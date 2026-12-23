//! Geometry in pane-local logical pixels. Adapters supply color, clipping and window offsets.
pub mod drop_preview;
pub mod edge_ink;
pub mod edge_label_pass;
pub mod gradient_bands;
pub mod interaction_overlay;
pub mod lasso;
pub mod ribbon_mesh;
pub mod style;
pub mod vignette;

pub use crate::swr_cache::{RasterRequest, RasterSlot, SwrLookup, SwrRasterCache, SwrRequest};
pub use crate::{
    BackgroundPattern, BackgroundVignette, CanvasBackground, place_overlay_avoiding_panel,
};
use crate::{ViewPoint, ViewRect, ViewSize};
pub use drop_preview::{
    DropPreviewLabels, DropPreviewOptions, DropPreviewPrimitive, DropPreviewScene,
    build_drop_preview_primitives,
};
pub use edge_ink::{EdgeInkInput, EdgeInkPalette, ResolvedEdgeInk, resolve_edge_ink};
pub use edge_label_pass::{EdgeLabelFeedback, EdgeLabelPass, EdgeLabelPassScratch};
pub use gradient_bands::{GradientBand, GradientBandBuilder};
pub use interaction_overlay::{
    InteractionOverlayScene, OverlayLayer, OverlayPrimitive, build_interaction_overlay_primitives,
};
pub use lasso::{MAX_SCANLINES, walk_even_odd_scanlines};
pub use ribbon_mesh::{RibbonMeshBuilder, RibbonMeshOptions, RibbonVertex};
pub use style::{
    CanvasChromeStyle, ConnectHandleGlyph, ConnectHandleVisualStyle, EdgeHalo, EdgeStyle,
    EdgeStyleTarget, MiniMapNodeStyle, MiniMapShadow, MiniMapStyle, OverlayRenderHints,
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
