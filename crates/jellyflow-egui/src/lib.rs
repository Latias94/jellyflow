//! Immediate-mode canvas rendering and input for Jellyflow graphs.

#![forbid(unsafe_code)]

mod canvas;
mod input;
mod node;
mod paint;
mod theme;

pub use canvas::{ExternalDragPayload, ExternalDrop, FlowCanvasResponse, FlowCanvasState};
pub use jellyflow::{
    self, CanvasPaintLayer as CoreCanvasPaintLayer, CanvasProfile,
    DEFAULT_VIEWPORT_SETTLE_DELAY_SECS, DropCommitOutcome, DropRequest, EmphasisMode, GridStyle,
    InputPreset, MiniMapPlacement, RevealOptions, RevealPlan, RevealRestore, RevealTarget,
    RevealZoomPolicy, StrokeCap, ToolMode, ViewEdgeId, ViewportSettled,
};
pub use node::{
    CanvasLayerPainter, CanvasPaintContext, DragPreviewHandler, DropHandler, EdgeHalo,
    EdgeHoverActionContext, EdgeLabelContext, EdgeSpliceResolver, EdgeStyle, EdgeStyleResolver,
    EdgeStyleTarget, FlowCanvasCallbacks, LabelSizeResolver, MiniMapNodeStyle, MiniMapNodeTarget,
    MiniMapStyleResolver, NodeAdornment, NodeAdornmentContext, NodeAdornments,
    NodeHoverChromeContext, NodeRenderContext, NodeRenderer, ScreenOverlay,
    SelectionOverlayContext,
};
pub use theme::{
    BackgroundPattern, BackgroundVignette, CanvasAppearance, CanvasBackground, CanvasChromeStyle,
    CanvasTheme, MiniMapShadow, MiniMapStyle,
};

/// Core layer variants with aliases for the original egui callback names.
/// Use [`CoreCanvasPaintLayer`] for type annotations.
#[allow(non_snake_case)]
pub mod CanvasPaintLayer {
    pub use jellyflow::CanvasPaintLayer::*;
    pub use jellyflow::CanvasPaintLayer::{
        AboveNodes as AboveForeground, BelowNodes as AboveBackdrop,
        CanvasBackdrop as BehindBackdrop,
    };
}
