//! Immediate-mode canvas rendering and input for Jellyflow graphs.

#![forbid(unsafe_code)]

mod canvas;
mod input;
mod node;
mod paint;
mod theme;

pub use canvas::{ExternalDragPayload, ExternalDrop, FlowCanvasResponse, FlowCanvasState};
pub use jellyflow::{
    self, CanvasPaintLayer, CanvasProfile, DEFAULT_VIEWPORT_SETTLE_DELAY_SECS, DropCommitOutcome,
    DropRequest, EmphasisMode, GridStyle, InputPreset, MiniMapPlacement, RevealOptions, RevealPlan,
    RevealRestore, RevealTarget, RevealZoomPolicy, StrokeCap, ToolMode, ViewEdgeId,
    ViewportSettled,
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
