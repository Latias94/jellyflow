//! Immediate-mode canvas rendering and input for Jellyflow graphs.

#![forbid(unsafe_code)]

mod canvas;
mod ime;
mod input;
mod node;
mod paint;
mod theme;

/// The egui canvas state, also available under its original name [FlowCanvasState].
pub use canvas::FlowCanvasState as EguiCanvas;
pub use canvas::{ExternalDrop, FlowCanvasResponse, FlowCanvasState, KeyResolver};
pub use ime::{ImeState, ime_state};
pub use input::key_sample_from_event;
pub use jellyflow::{
    self, AxisInputPolicy, BackgroundPattern, CanvasA11yElement, CanvasA11yFormatter,
    CanvasChromeStyle, CanvasPaintLayer, CanvasPart, CanvasProfile, CanvasWake, ConnectHandleGlyph,
    ConnectHandleVisualStyle, ConnectTriggerMode, ContainerHullOverride, ContainerHullStyle,
    DEFAULT_VIEWPORT_SETTLE_DELAY_SECS, DropCommitOutcome, DropPreviewLabels, DropPreviewStyle,
    DropRequest, EdgeEmphasisMode, EdgeStyleTarget, EdgeVisualRole, EmphasisMode,
    ExternalDragPayload, FrameBudgetPolicy, GesturePhase, GridStyle, HitDetail, HostPartId,
    InputPreset, KeyBinding, KeyBindingOverride, KeyChord, KeySample, KeymapMode, KeymapOverrides,
    LabelKnockout, LayoutCoordinatePolicy, LogicalKey, MarqueeSelectionMode, MinHitSizes,
    MiniMapPlacement, ModifiersState, NodeBodyConnectModifier, NodeChromeHint,
    NodeConnectAnchorMode, NodeConnectHandleRolePolicy, NodeConnectHandleVisibility,
    OffscreenIndicatorClickPolicy, OffscreenIndicatorStyle, OverlayOwner, PopoverPlacement,
    RasterRequest, RasterSlot, ResizeHandleStyle, RevealOptions, RevealOutcome, RevealPlan,
    RevealRestore, RevealTarget, RevealZoomPolicy, StrokeCap, SwrLookup, SwrRasterCache,
    SwrRequest, ToolMode, ViewEdgeId, ViewportSettled, WheelSource, ZoomDetent, default_a11y_label,
};
pub use node::{
    CanvasCallbacks, CanvasLayerPainter, CanvasPaintContext, ContainerHullStyleResolver,
    DragPreviewHandler, DropHandler, DropPreviewContext, DropPreviewPainter, EdgeHalo,
    EdgeHoverActionContext, EdgeLabelContext, EdgeSpliceResolver, EdgeStyle, EdgeStyleResolver,
    FlowCanvasCallbacks, FlowCanvasCallbacksWithMinimap, LabelSizeResolver, MiniMapNodeStyle,
    MiniMapNodeTarget, MiniMapOverlayPainter, MiniMapPaintContext, MiniMapStyleResolver,
    NodeAdornment, NodeAdornmentContext, NodeAdornments, NodeHoverChromeContext, NodeRenderContext,
    NodeRenderer, ScreenOverlay, ScreenOverlaySizeResolver, SelectionOverlayContext,
};
pub use theme::{
    BackgroundVignette, CanvasAppearance, CanvasBackground, CanvasTheme, MiniMapShadow,
    MiniMapStyle,
};
