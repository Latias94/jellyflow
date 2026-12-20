mod canvas;
mod node;
mod paint;
mod source;

pub use canvas::{DragPreviewHandler, DropHandler, FlowCanvas, FlowCanvasEvent, TextSelectionHost};
pub use node::{
    CanvasLayerPainter, CanvasPaintContext, DropPreviewOverlay, DropPreviewRenderContext,
    DropPreviewRenderer, EdgeHalo, EdgeHoverActionContext, EdgeHoverActionRenderer,
    EdgeLabelRenderContext, EdgeLabelRenderer, EdgeStyle, EdgeStyleResolver, EdgeStyleTarget,
    ExternalDragPayload, MiniMapNodeStyle, MiniMapNodeTarget, MiniMapStyleResolver, NodeAdornment,
    NodeAdornmentContext, NodeAdornmentRenderer, NodeHoverChromeContext, NodeHoverChromeRenderer,
    NodeRenderContext, NodeRenderer, NodeViewCache, SelectionOverlayContext,
    SelectionOverlayRenderer, StrokeCap, canvas_layer_painter, drop_preview_renderer,
    edge_hover_action_renderer, edge_label_renderer, edge_style_resolver, minimap_style_resolver,
    node_adornment_renderer, node_hover_chrome_renderer, node_renderer, selection_overlay_renderer,
};
pub use source::{
    BackgroundPattern, BackgroundVignette, CanvasAppearance, CanvasBackground, CanvasChromeStyle,
    CanvasTheme, GridStyle, MiniMapPlacement, MiniMapShadow, MiniMapStyle,
};

pub use jellyflow::{
    CanvasPaintLayer as CoreCanvasPaintLayer, DEFAULT_VIEWPORT_SETTLE_DELAY_SECS, ViewportSettled,
};

/// Core paint layers, with aliases for the original GPUI insertion points.
/// Use [`CoreCanvasPaintLayer`] for type annotations.
#[allow(non_snake_case)]
pub mod CanvasPaintLayer {
    pub use jellyflow::CanvasPaintLayer::{
        AboveNodes as AboveForeground, BelowNodes as AboveBackdrop,
        CanvasBackdrop as BehindBackdrop, *,
    };
}
