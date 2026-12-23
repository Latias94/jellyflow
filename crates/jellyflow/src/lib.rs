//! Headless Rust node-graph and spatial-knowledge canvas engine.
//!
//! `jellyflow` owns portable graph documents with tri-axis topology (ordered mindmap branches,
//! canvas containers, and node-anchored edges with optional typed ports), synchronous undo/redo
//! storage, connection policy evaluation, ephemeral view geometry / fold / hoist / outline /
//! routing caches, spatial indexing, headless layout motion interpolation, and a synchronous
//! renderer-neutral [`CanvasEngine`]. It stays free of UI framework, windowing, and
//! platform dependencies and compiles cleanly to WebAssembly (`wasm32-unknown-unknown`).

#![forbid(unsafe_code)]

pub mod animation;
pub mod edit_session;
pub mod engine;
pub mod export;
pub mod geometry;
pub mod grid;
pub mod hull;
pub mod ids;
pub(crate) mod input;
pub(crate) mod interaction;
pub mod knockout;
pub mod model;
pub mod motion;
pub mod policy;
pub mod profile;
pub mod routing;
pub mod scene;
pub mod spatial;
pub mod store;
pub mod stroke;
pub mod view;
pub mod viewport;

pub use animation::{
    AnimationSource, LayoutAnimator, LayoutMotionCurve, LayoutPositionSource, LayoutSnapshot,
};
pub use edit_session::{EditPhase, EditReconcile, EditSession};
pub use engine::{
    CanvasDiagnostics, CanvasEngine, CanvasWake, DebugOverlayLayers, DebugOverlayOptions,
    FinishFrameStatus, NeedsTickBreakdown, PaneId, PublishHitsOutcome, ViewStateMismatch,
    ViewportTimerAction,
};
pub use export::{
    SvgEdgeStyle, SvgExportCallbacks, SvgExportOptions, SvgExportScope, SvgNodeOverride,
    SvgTextDirection, SvgTextMeasurer, export_svg, export_svg_with, export_svg_with_callbacks,
};
pub use geometry::{
    CanvasPoint, CanvasRect, CanvasSize, PopoverPlacement, ViewDelta, ViewInsets, ViewPoint,
    ViewRect, ViewSize, place_popover_in_safe_area,
};
pub use grid::{
    GridAxisTicks, GridOctave, GridStyle, GridTick, MAX_GRID_TICKS, compute_grid_octaves,
    grid_axis_ticks,
};
pub use hull::{HullOptions, RoundedHull, compute_rounded_hull};
pub use ids::{DocumentKey, EdgeId, GraphId, NodeId, PortId, ViewEdgeId};
pub use input::{
    AxisInputPolicy, CanvasEffects, CanvasInput, ContextMenuRequest, ExternalDragInput,
    FocusEffect, GesturePhase, HostShortcut, HostShortcutPolicy, InputBindings, InputContext,
    InputPreset, KeyBinding, KeySample, LogicalKey, ModifiersState, PanButtons, PasteRequest,
    PinchSample, PointerButton, PointerCaptureEffect, PointerSample, WheelAction, WheelMode,
    WheelSample, WheelSource,
};
pub use interaction::ExternalDragSession;
pub use interaction::{
    AlignmentAxis, AlignmentGuide, CanvasEvent, CanvasKeyAction, ChangeOrigin, ChildDropZoneMode,
    ConnectionPreview, CursorHint, CustomPointerEvent, CustomPointerPhase, DragSubject,
    DropCommitOutcome, DropIntent, DropMergeMode, DropPolicy, DropPreview, DropRequest,
    DropSideBadge, EdgeBendPreview, EdgeDropMode, EdgeLabelDragPreview, ExternalDragPayload,
    GroupResizePreview, InteractionPresentation, NodeResizePreview, ResizeHandle,
    SideBadgeOverflowPolicy, SpacingGuide, ToolMode, WireDrop, evaluate_drop_zone,
    evaluate_drop_zone_in_viewport, fit_container_rect,
};
pub use knockout::{
    knockout_polyline_spans, knockout_polyline_spans_f64, visible_segment_intervals_outside_rects,
};
pub use model::{
    AxisSize, BranchAttachment, BranchAxes, BranchAxis, BranchConnectorStyle, BranchLayoutMode,
    BranchSide, BranchSummary, Edge, EdgeAnchor, EdgeEndpoint, EdgeKind, EdgeLabel,
    EdgeLabelPlacement, EdgeMarkerKind, EdgeReconnectable, EdgeRoute, FloatingStrategy, Graph,
    GraphValidationError, HandlePosition, Node, NodeExtent, NodeSizing, Port, PortCapacity,
    PortDirection, StructuralConnectorMode, node_bounds_checked,
};
pub use motion::{
    ExitGhostPolicy, MotionPreset, MotionProfile, OpticalMotionPolicy, ViewportSettleWake,
    exp_decay_factor,
};
pub use policy::{
    ConnectionDecision, ConnectionEndpoint, ConnectionMode, ConnectionRejection,
    ConnectionValidator, GraphPolicy, evaluate_connection, evaluate_port_connection,
};
pub use profile::{
    CameraSettings, CanvasProfile, CollapsedContainerSizing, ConnectTriggerMode, ConnectionPolicy,
    EdgeLodPolicy, EmptyWireDropPolicy, GestureSettings, InteractionSettings,
    LayoutCoordinatePolicy, NodeConnectAnchorMode, NodeConnectHandleRolePolicy,
    NodeConnectHandleVisibility, OffscreenIndicatorClickPolicy, PastePlacement, SceneSettings,
    SideMask, TextDragPolicy,
};
pub use routing::{
    DEFAULT_EDGE_INTERACTION_WIDTH, DEFAULT_PARALLEL_EDGE_SPACING, EdgeEndpointPosition,
    EdgeFlattenOptions, EdgeHitTestOptions, EdgePath, EdgePathAnchor, EdgePathFlattenError,
    EdgePathLabel, EdgePathProjection, EdgePathSample, EdgePathSampleError, EdgePathSegment,
    EdgePosition, FlattenedEdgePath, ForkSpineSegments, HandleBounds, MarkerMetrics, MarkerPose,
    PathCommand, bezier_edge_path, edge_path_contains_point, edge_path_distance, flatten_edge_path,
    flattened_edge_distance, fork_spine_edge_path, fork_spine_segments, handle_anchor_position,
    marker_metrics, mindmap_branch_edge_path, orthogonal_edge_path, polyline_edge_path,
    resolve_anchor_position, resolve_edge_path, resolve_edge_path_ex, resolve_floating_anchor,
    rounded_polyline_edge_path, sample_polyline_marker_pose,
    sample_polyline_marker_pose_with_tangent, smoothstep_edge_path, straight_edge_path,
};
pub use rustc_hash::{FxHashMap, FxHashSet};
pub use scene::{
    AdornmentPlacement, BendHandleItem, CanvasHitTarget, CanvasPart, EdgeLabelItem, EdgePaintItem,
    EdgePaintPlan, EdgePathRef, EdgePathView, ExitGhostReason, ExitingEdgeItem, ExitingNodeItem,
    ForkTrunkPaintItem, FrameHits, FramePlan, FrameStats, HitDetail, HitPlan, HitTarget,
    HostPartId, MeasurementDelta, MiniMapNodeRect, MiniMapOptions, MiniMapProjection, MiniMapScene,
    MountPlan, NodeConnectHandleItem, NodeLayer, NodeLayoutItem, NodeLod, NodeMeasurement,
    NodeMeasurementRef, OverlayId, PortMeasurement, PortMeasurementRef, ReconnectKnobItem,
    RenderLayoutOptions, RenderLayoutPlan, ResizeHandleItem, SummaryBracketPaintItem,
    ZoomMeasurementPolicy, build_minimap_scene, build_minimap_scene_into,
    place_offscreen_indicators,
};
pub use scene::{
    CanvasPaintLayer, EdgeLabelCandidate, MiniMapPlacement, clip_hit_rect, resolve_edge_label_rect,
    resolve_edge_label_rects, resolve_minimap_panel_rect,
};
pub use spatial::{HierarchicalSpatialIndex, LabelLayoutScratch, SpatialQueryScratch};
pub use store::{
    AlignAxis, ApplyOutcome, ChangeBatch, ChangeReceipt, ChangeSummary, CommitError,
    ContainerPadding, ContentDelta, DistributeAxis, DocumentStamp, EdgeFacts, GraphChange,
    GraphClipboard, GraphCommandTarget, GraphDelta, GraphFragment, GraphIndexCapabilities,
    GraphRevisions, GraphSource, GraphStore, GraphTransaction, GroupContainerPlan, MatchSizeAxis,
    MatchSizeTarget, MergeSelfLoopPolicy, MergeTopologyOptions, MergeTopologyReport, NodeFacts,
    PasteOutcome, PasteReceipt, PortFacts, ReadOnly, ResolvedSpliceAnchors, RevisionDelta,
    SpliceAnchorPolicy, SpliceExpectation, StoreError, TransactionSource, UndoOutcome,
    UngroupContainerPlan, bring_nodes_to_front_changes, build_splice_changes,
    commit_resolved_splice_drop, commit_splice_drop, container_padding_all, container_padding_ltrb,
    container_padding_trbl, plan_align_nodes, plan_distribute_nodes, plan_group_into_container,
    plan_match_size, plan_ungroup_container, plan_ungroup_container_details,
    resolve_edge_route_update, resolve_splice_anchors, resolve_splice_ports,
    send_nodes_to_back_changes, verify_splice_commit,
};
pub use stroke::ribbon::RibbonScratch;
pub use stroke::{
    DEFAULT_ANIMATED_DASH_PATTERN, DEFAULT_AS_CHILD_STUB_PX, EdgeStrokeInterval, EdgeVisualOptions,
    EdgeVisualRole, EdgeVisualSpec, ForkWingAccumulator, ForkWingStyle, MAX_HALO_WIDTH_PX,
    MAX_STROKE_WIDTH_PX, MAX_VISIBLE_DASHES, RibbonJoin, RibbonJoinGroup, RibbonSection, StrokeCap,
    StrokeSample, clip_segment_to_rect_f64, expand_knockout_rects, knockout_margin_px,
    marker_stroke_width_cap, resolve_edge_stroke_interval, resolve_edge_stroke_interval_with_cap,
    resolve_edge_visual_spec, resolve_edge_visual_state, resolve_marker_stroke_width,
    resolve_summary_bracket_visual_state, ribbon_outer_arc_steps, ribbon_outline_polygon,
    sanitize_dash_pattern, sanitize_dash_pattern_min, segments_intersect_rect,
    solve_ribbon_inner_joins, solve_ribbon_joins_with_fringe, solve_ribbon_sections,
    visible_segment_intervals_outside_rects_f64, walk_visible_stroke_runs,
};
pub use view::{
    CachedEdgeRoute, CachedStructuralRoute, CanvasView, DerivedEdgeRoute, EmphasisMode,
    MeasuredPort, MeasurementKind, NodeEmphasis, OutlineOptions, OutlineRow, PortGeometry,
    Selection, SelectionMode, SubgraphReach, SyncKind, ViewRevisions, ViewState,
};
pub use viewport::{
    CameraCurve, FocusOptions, PanInertia, RevealGeometrySource, RevealOptions, RevealOutcome,
    RevealPlan, RevealRestore, RevealReturnStack, RevealTarget, RevealZoomPolicy, TranslateExtent,
    ViewportAnchor, ViewportAnimator, ViewportBookmark, ViewportConstraints, ViewportHistory,
    ViewportMetrics, ViewportTransform, ViewportTransition, ZoomRange, constrain_viewport,
    fit_viewport, fit_viewport_avoiding_panel, fit_viewport_with_insets, pan_viewport,
    quantize_zoom_levels, quantize_zoom_step, reveal_delta, zoom_viewport,
};
pub use viewport::{
    DEFAULT_VIEWPORT_SETTLE_DELAY_SECS, ViewportMotionKind, ViewportSettleAction,
    ViewportSettleTracker, ViewportSettled,
};

/// Canvas-space displacement for each successive graph clipboard paste.
pub const DEFAULT_PASTE_OFFSET: CanvasPoint = CanvasPoint::new(24.0, 24.0);

pub use input::{ArrowKeyMode, EditEndReason, EndEditFocusPolicy, TabNavigationPolicy};
pub use profile::{EdgeCrossingPolicy, OffscreenIndicatorPolicy, SideAnchorFanOutPolicy};
pub use scene::{
    BranchA11yContext, CanvasA11yFormatter, CanvasA11ySummary, DebugHitCircle, DebugLodBadge,
    DebugOverlayScene, DefaultCanvasA11yFormatter, MiniMapA11ySummary, NodeA11yContext,
    PortA11yContext, SelectionA11yContext, format_canvas_a11y_label, format_node_a11y_label,
    format_node_item_a11y_label, format_selection_announcement, format_selection_announcement_for,
};
pub use scene::{EdgeCrossingGap, OffscreenIndicatorItem};
pub use stroke::{resolve_crossing_arc_gaps, walk_visible_stroke_runs_with_gaps};

// Shared geometry and backend-neutral paint primitives.
pub mod input_helpers;
pub mod paint;
pub mod swr_cache;
pub use geometry::place_overlay_avoiding_panel;
pub use grid::{BackgroundPattern, BackgroundVignette};
pub use hull::{HullScratch, compute_rounded_hull_with_scratch};
pub use input_helpers::{
    ClipboardOwnershipTracker, ClipboardPasteDecision, GraphClipboardOwnership, ImeState,
    NativeClipboardObservation, NativeClipboardState, PasteGestureScope,
};
pub use knockout::walk_knockout_polyline_spans_with_scratch;
pub use paint::{
    CanvasChromeStyle, GradientBand, GradientBandBuilder, RibbonMeshBuilder, RibbonMeshOptions,
    RibbonVertex, VignetteTrapezoid, build_vignette_trapezoids, walk_even_odd_scanlines,
};
pub use routing::{
    MarkerFillMode, MarkerGeometry, MarkerShape, MarkerShapeOptions, flatten_commands,
    flatten_commands_into, resolve_marker_shape,
};
pub use stroke::{
    MeasuredScreenCubic, ScreenCubic, StrokeCapPolicy, StrokeWalkScratch,
    expand_knockout_rects_into, flatten_edge_path_to_screen_into, for_each_shaft_segment,
    resolve_crossing_arc_gaps_into, ribbon_outline_polygon_into,
    segments_intersect_rect_with_gaps_scratch, solve_ribbon_inner_joins_with_scratch,
    solve_ribbon_joins_with_scratch, solve_ribbon_sections_with_caps,
    solve_ribbon_sections_with_scratch, solve_strip_with_caps, solve_strip_with_scratch,
    walk_visible_stroke_runs_with_scratch,
};
pub use swr_cache::{SwrLookup, SwrRasterCache};
