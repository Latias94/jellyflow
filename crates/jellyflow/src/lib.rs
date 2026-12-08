//! Headless Rust node-graph and spatial-knowledge canvas engine.
//!
//! `jellyflow` owns portable graph documents with tri-axis topology (ordered mindmap branches,
//! canvas containers, and node-anchored edges with optional typed ports), synchronous undo/redo
//! storage, connection policy evaluation, ephemeral view geometry / fold / hoist / outline /
//! routing caches, spatial indexing, headless layout motion interpolation, and a synchronous
//! renderer-neutral canvas interaction controller. It stays free of UI framework, windowing, and
//! platform dependencies and compiles cleanly to WebAssembly (`wasm32-unknown-unknown`).

#![forbid(unsafe_code)]

pub mod animation;
pub mod engine;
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

pub use animation::{LayoutAnimator, LayoutSnapshot};
pub use engine::CanvasEngine;
pub use geometry::{CanvasPoint, CanvasRect, CanvasSize, ViewDelta, ViewPoint, ViewRect, ViewSize};
pub use ids::{EdgeId, GraphId, NodeId, PortId};
pub use input::{
    CanvasInputSession, ContextMenuRequest, InputBindings, InputPreset, ModifiersState,
    PointerButton, PointerCaptureEffect, SessionEffects, WheelMode,
};
pub use interaction::{
    AlignmentAxis, AlignmentGuide, CanvasController, CanvasEvent, CanvasKeyAction,
    CanvasPressAction, ChangeOrigin, ConnectionPreview, CursorHint, DropIntent, DropMergeMode,
    DropPreview, DropZoneConfig, EdgeBendPreview, InteractionConfig, InteractionOutput,
    InteractionPresentation, NodeResizePreview, ResizeHandle, ToolMode, WireDrop,
    evaluate_drop_zone, evaluate_drop_zone_with_modifiers,
};
pub use model::{
    AxisSize, BranchSide, Edge, EdgeAnchor, EdgeEndpoint, EdgeKind, EdgeMarkerKind,
    EdgeReconnectable, EdgeRoute, FloatingStrategy, Graph, GraphValidationError, HandlePosition,
    Node, NodeExtent, NodeSizing, Port, PortCapacity, PortDirection,
};
pub use policy::{
    ConnectionDecision, ConnectionEndpoint, ConnectionMode, ConnectionRejection,
    ConnectionValidator, GraphPolicy, evaluate_connection, evaluate_port_connection,
};
pub use routing::{
    DEFAULT_EDGE_INTERACTION_WIDTH, DEFAULT_PARALLEL_EDGE_SPACING, EdgeEndpointPosition,
    EdgeFlattenOptions, EdgeHitTestOptions, EdgePath, EdgePathAnchor, EdgePathLabel,
    EdgePathSample, EdgePathSegment, EdgePosition, FlattenedEdgePath, HandleBounds, PathCommand,
    bezier_edge_path, edge_path_contains_point, edge_path_distance, flatten_edge_path,
    flattened_edge_distance, handle_anchor_position, mindmap_branch_edge_path,
    orthogonal_edge_path, polyline_edge_path, resolve_anchor_position, resolve_edge_path,
    resolve_edge_path_ex, resolve_floating_anchor, smoothstep_edge_path, straight_edge_path,
};
pub use scene::{
    BendHandleItem, CanvasHitTarget, EdgeLabelItem, EdgePaintItem, EdgePaintPlan, EdgePathRef,
    MiniMapNodeRect, MiniMapOptions, MiniMapProjection, MiniMapScene, NodeLayer, NodeLayoutItem,
    NodeLod, ReconnectKnobItem, RenderLayoutOptions, RenderLayoutPlan, ResizeHandleItem,
    build_minimap_scene,
};
pub use spatial::HierarchicalSpatialIndex;
pub use store::{
    ChangeApplyReport, ChangeBatch, ChangeSummary, EdgeFacts, GraphChange, GraphClipboard,
    GraphCommandTarget, GraphDelta, GraphRevisions, GraphSource, GraphStore, GraphTransaction,
    NodeFacts, PortFacts, StoreError,
};
pub use view::{
    CachedEdgeRoute, CanvasView, EmphasisMode, MeasuredPort, MeasurementKind, NodeEmphasis,
    OutlineRow, PortGeometry, Selection, SelectionMode, SubgraphReach, ViewState,
};
pub use viewport::{
    TranslateExtent, ViewportAnimator, ViewportBookmark, ViewportConstraints, ViewportHistory,
    ViewportTransform, ViewportTransition, constrain_viewport, fit_viewport, pan_viewport,
    zoom_viewport,
};
