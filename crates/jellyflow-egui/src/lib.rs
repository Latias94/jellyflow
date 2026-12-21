//! Immediate-mode canvas rendering and input for Jellyflow graphs.

#![forbid(unsafe_code)]

mod canvas;
mod ime;
mod input;
mod node;
mod paint;
mod theme;

pub use canvas::{ExternalDragPayload, ExternalDrop, FlowCanvasResponse, FlowCanvasState};
pub use ime::{ImeState, ime_state};
pub use jellyflow::{
    self, AxisInputPolicy, CanvasPaintLayer, CanvasPart, CanvasProfile,
    DEFAULT_VIEWPORT_SETTLE_DELAY_SECS, DropCommitOutcome, DropRequest, EmphasisMode, GesturePhase,
    GridStyle, HitDetail, HostPartId, InputPreset, MiniMapPlacement, RevealOptions, RevealOutcome,
    RevealPlan, RevealRestore, RevealTarget, RevealZoomPolicy, StrokeCap, ToolMode, ViewEdgeId,
    ViewportSettled, WheelSource,
};
pub use node::{
    CanvasCallbacks, CanvasLayerPainter, CanvasPaintContext, DragPreviewHandler, DropHandler,
    DropPreviewContext, DropPreviewPainter, EdgeHalo, EdgeHoverActionContext, EdgeLabelContext,
    EdgeSpliceResolver, EdgeStyle, EdgeStyleResolver, EdgeStyleTarget, FlowCanvasCallbacks,
    FlowCanvasCallbacksWithMinimap, LabelSizeResolver, MiniMapNodeStyle, MiniMapNodeTarget,
    MiniMapOverlayPainter, MiniMapPaintContext, MiniMapStyleResolver, NodeAdornment,
    NodeAdornmentContext, NodeAdornments, NodeHoverChromeContext, NodeRenderContext, NodeRenderer,
    ScreenOverlay, ScreenOverlaySizeResolver, SelectionOverlayContext,
};
pub use theme::{
    BackgroundPattern, BackgroundVignette, CanvasAppearance, CanvasBackground, CanvasChromeStyle,
    CanvasTheme, MiniMapShadow, MiniMapStyle,
};
