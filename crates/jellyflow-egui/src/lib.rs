//! Immediate-mode canvas rendering and input for Jellyflow graphs.

#![forbid(unsafe_code)]

mod canvas;
mod input;
mod node;
mod paint;
mod theme;

pub use canvas::{
    ExternalDragPayload, ExternalDrop, FlowCanvasResponse, FlowCanvasState, ViewportSettled,
};
pub use jellyflow::{
    self, CanvasProfile, DropCommitOutcome, DropRequest, EmphasisMode, InputPreset, RevealOptions,
    RevealPlan, RevealRestore, RevealTarget, RevealZoomPolicy, ToolMode, ViewEdgeId,
};
pub use node::{
    CanvasLayerPainter, CanvasPaintContext, CanvasPaintLayer, DragPreviewHandler, DropHandler,
    EdgeHalo, EdgeHoverActionContext, EdgeLabelContext, EdgeSpliceResolver, EdgeStyle,
    EdgeStyleResolver, EdgeStyleTarget, FlowCanvasCallbacks, LabelSizeResolver, MiniMapNodeStyle,
    MiniMapNodeTarget, MiniMapStyleResolver, NodeAdornment, NodeAdornmentContext, NodeAdornments,
    NodeHoverChromeContext, NodeRenderContext, NodeRenderer, ScreenOverlay,
    SelectionOverlayContext, StrokeCap,
};
pub use theme::{
    BackgroundPattern, BackgroundVignette, CanvasAppearance, CanvasBackground, CanvasChromeStyle,
    CanvasTheme, GridStyle, MiniMapPlacement, MiniMapShadow, MiniMapStyle,
};
