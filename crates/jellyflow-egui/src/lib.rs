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
pub use jellyflow::{self, CanvasProfile, EmphasisMode, InputPreset, ToolMode};
pub use node::{
    DropHook, EdgeHalo, EdgeHoverActionContext, EdgeLabelContext, EdgeSpliceResolver, EdgeStyle,
    EdgeStyleResolver, EdgeStyleTarget, FlowCanvasCallbacks, MiniMapNodeStyle, MiniMapNodeTarget,
    MiniMapStyleResolver, NodeHoverChromeContext, NodeRenderContext, NodeRenderer, ScreenOverlay,
    SelectionOverlayContext, StrokeCap,
};
pub use theme::{
    BackgroundPattern, BackgroundVignette, CanvasAppearance, CanvasBackground, CanvasChromeStyle,
    CanvasTheme, GridStyle, MiniMapPlacement, MiniMapShadow, MiniMapStyle,
};
