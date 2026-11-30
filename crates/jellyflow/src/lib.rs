//! Headless Rust node-graph engine.
//!
//! `jellyflow` owns portable graph documents, synchronous undo/redo storage, connection policy
//! evaluation, ephemeral view geometry and routing caches, spatial indexing, and a synchronous
//! renderer-neutral canvas interaction controller. It stays free of UI framework, windowing, and
//! platform dependencies.

#![deny(unsafe_code)]

pub mod geometry;
pub mod ids;
pub mod input;
pub mod interaction;
pub mod model;
pub mod policy;
pub mod routing;
pub mod scene;
pub mod spatial;
pub mod store;
pub mod view;
pub mod viewport;

pub use geometry::{CanvasPoint, CanvasRect, CanvasSize, ViewDelta, ViewPoint, ViewRect, ViewSize};
pub use ids::{EdgeId, GraphId, NodeId, PortId};
pub use input::{
    CanvasInputSession, ContextMenuRequest, InputBindings, InputPreset, ModifiersState,
    PointerButton, PointerCaptureEffect, SessionEffects, WheelMode,
};
pub use interaction::{
    AlignmentAxis, AlignmentGuide, CanvasController, CanvasKeyAction, CanvasPressAction,
    ConnectionPreview, EdgeBendPreview, InteractionConfig, InteractionOutput,
    InteractionPresentation, NodeResizePreview, ResizeHandle, WireDrop,
};
pub use model::{
    Edge, EdgeEndpoint, EdgeReconnectable, EdgeRoute, Graph, GraphValidationError, HandlePosition,
    Node, Port, PortCapacity, PortDirection,
};
pub use policy::{
    ConnectionDecision, ConnectionMode, ConnectionRejection, ConnectionValidator, GraphPolicy,
    evaluate_connection,
};
pub use routing::{
    DEFAULT_EDGE_INTERACTION_WIDTH, EdgeEndpointPosition, EdgeFlattenOptions, EdgeHitTestOptions,
    EdgePath, EdgePathAnchor, EdgePathLabel, EdgePathSample, EdgePathSegment, EdgePosition,
    FlattenedEdgePath, HandleBounds, PathCommand, bezier_edge_path, edge_path_contains_point,
    edge_path_distance, flatten_edge_path, handle_anchor_position, orthogonal_edge_path,
    resolve_edge_path, smoothstep_edge_path, straight_edge_path,
};
pub use scene::{
    BendHandleItem, CanvasHitTarget, EdgeLabelItem, EdgePaintItem, EdgePaintPlan, EdgePathRef,
    MiniMapNodeRect, MiniMapProjection, MiniMapScene, NodeLayer, NodeLayoutItem, ReconnectKnobItem,
    RenderLayoutOptions, RenderLayoutPlan, ResizeHandleItem, build_minimap_scene,
};
pub use spatial::HierarchicalSpatialIndex;
pub use store::{
    ChangeSummary, EdgeFacts, GraphChange, GraphClipboard, GraphSource, GraphStore,
    GraphTransaction, NodeFacts, PortFacts, StoreError,
};
pub use view::{
    CachedEdgeRoute, CanvasView, MeasuredPort, PortGeometry, Selection, SelectionMode, ViewState,
};
pub use viewport::{
    TranslateExtent, ViewportAnimator, ViewportConstraints, ViewportTransform, ViewportTransition,
    constrain_viewport, fit_viewport, pan_viewport, zoom_viewport,
};
