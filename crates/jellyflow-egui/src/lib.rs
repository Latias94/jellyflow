//! Immediate-mode canvas rendering and input for Jellyflow graphs.

#![forbid(unsafe_code)]

mod canvas;
mod input;
mod node;
mod paint;
mod theme;

pub use canvas::{
    ExternalDragPayload, ExternalDrop, FlowCanvasResponse, FlowCanvasState,
    dissolve_node_in_target, hovered_edge_in_plan, set_nodes_locked_in_target,
    set_nodes_muted_in_target,
};
pub use jellyflow::{self, EmphasisMode, InputPreset, ToolMode};
pub use node::{
    EdgeHoverActionContext, EdgeLabelContext, EdgeSpliceResolver, EdgeStyle, EdgeStyleResolver,
    EdgeStyleTarget, FlowCanvasCallbacks, MiniMapNodeStyle, MiniMapNodeTarget,
    MiniMapStyleResolver, NodeHoverChromeContext, NodeRenderContext, NodeRenderer, ScreenOverlay,
    SelectionOverlayContext,
};
pub use theme::{CanvasAppearance, CanvasTheme, GridStyle, MiniMapPlacement};
