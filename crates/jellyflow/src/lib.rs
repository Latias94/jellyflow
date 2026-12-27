//! Headless Rust node-graph and spatial-knowledge canvas engine.
//!
//! `jellyflow` owns portable graph documents with tri-axis topology (ordered mindmap branches,
//! canvas containers, and node-anchored edges with optional typed ports), synchronous undo/redo
//! storage, connection policy evaluation, ephemeral view geometry / fold / hoist / outline /
//! routing caches, spatial indexing, headless layout motion interpolation, and a synchronous
//! renderer-neutral [`CanvasEngine`]. It stays free of UI framework, windowing, and
//! platform dependencies and compiles cleanly to WebAssembly (`wasm32-unknown-unknown`).

#![forbid(unsafe_code)]

#[doc(hidden)]
pub mod __private {
    pub type String = ::std::string::String;
    pub type Vec<T> = ::std::vec::Vec<T>;
}

pub mod animation;
pub mod edit_session;
pub mod engine;
pub mod export;
pub mod geometry;
pub mod grid;
pub mod hull;
pub mod ids;
pub(crate) mod input;
pub mod input_helpers;
pub(crate) mod interaction;
pub mod knockout;
pub mod model;
pub mod motion;
pub mod paint;
pub mod policy;
pub mod profile;
pub mod routing;
pub mod scene;
pub mod spatial;
pub mod store;
pub mod stroke;
pub mod swr_cache;
pub mod view;
pub mod viewport;
mod wire_drop;
pub use wire_drop::{WireDropPlan, WireDropPlanOptions, plan_wire_drop_creation};

pub use animation::{
    AnimationSource, LayoutAnimator, LayoutMotionCurve, LayoutPositionSource, LayoutSnapshot,
};
pub use edit_session::{EditPhase, EditReconcile, EditSession};
pub use engine::{
    CanvasDiagnostics, CanvasEngine, CanvasWake, DebugOverlayLayers, DebugOverlayOptions,
    FinishFrameStatus, FitGeometry, FrameProtocolCounters, FrameProtocolStatus, NeedsTickBreakdown,
    PaneId, PublishHitsOutcome, ViewStateMismatch, ViewportTimerAction,
};
pub use export::{
    LabelKnockoutScope, SvgEdgeStyle, SvgExportCallbacks, SvgExportOptions, SvgExportScope,
    SvgNodeOverride, SvgTextDirection, SvgTextMeasurer, export_svg, export_svg_with,
    export_svg_with_callbacks,
};
pub use geometry::{
    CanvasPoint, CanvasRect, CanvasSize, PopoverPlacement, ViewDelta, ViewInsets, ViewPoint,
    ViewRect, ViewSize, maximal_free_rects_into, place_overlay_avoiding_panel,
    place_popover_in_safe_area, semantic_zoom_size, subtract_disjoint_rects_into,
};
pub use grid::{
    BackgroundPattern, BackgroundVignette, CanvasBackground, GridAxisTicks, GridOctave, GridStyle,
    GridTick, MAX_GRID_TICKS, compute_grid_octaves, grid_axis_ticks,
};
pub use hull::{
    HullOptions, HullScratch, RoundedHull, compute_rounded_hull, compute_rounded_hull_with_scratch,
};
pub use ids::{DocumentKey, EdgeId, GraphId, NodeId, PortId, ViewEdgeId};
pub use input::{
    ArrowKeyMode, AxisInputPolicy, CanvasEffects, CanvasInput, ContextMenuRequest, EditEndReason,
    EndEditFocusPolicy, ExternalDragInput, FocusEffect, GesturePhase, HostShortcut,
    HostShortcutPolicy, InputBindings, InputContext, InputPreset, KeyBinding, KeyBindingOverride,
    KeyChord, KeySample, KeymapMode, KeymapOverrides, LogicalKey, ModifiersState, PanButtons,
    PasteRequest, PinchSample, PointerButton, PointerCaptureEffect, PointerSample,
    TabNavigationPolicy, WheelAction, WheelMode, WheelSample, WheelSource,
};
pub use input_helpers::{
    ClipboardOwnershipTracker, ClipboardPasteDecision, ClipboardShortcutAction,
    GraphClipboardOwnership, ImeState, NativeClipboardObservation, NativeClipboardState,
    PasteGestureScope, TouchGestureTranslator, TouchId, TouchPhase, resolve_clipboard_shortcut,
};
pub use interaction::ExternalDragSession;
pub use interaction::{
    AlignmentAxis, AlignmentGuide, CanvasEvent, CanvasKeyAction, ChangeOrigin, ChildDropZoneMode,
    ConnectionPreview, CursorHint, CustomDropRegion, CustomPointerEvent, CustomPointerPhase,
    DragSubject, DropCommitOutcome, DropIntent, DropMergeMode, DropPolicy, DropPreview,
    DropRegionId, DropRequest, DropSideBadge, EdgeBendPreview, EdgeDropMode, EdgeLabelDragPreview,
    ExternalDragPayload, GroupResizePreview, InteractionPresentation, NodeResizePreview,
    ResizeHandle, SideBadgeOverflowPolicy, SpacingGuide, ToolMode, WireDrop, evaluate_drop_zone,
    evaluate_drop_zone_in_viewport, fit_container_rect,
};
pub use knockout::{
    knockout_polyline_spans, knockout_polyline_spans_f64, visible_segment_intervals_outside_rects,
    walk_knockout_polyline_spans_with_scratch,
};
pub use model::{
    AxisSize, BranchAttachment, BranchAxes, BranchAxis, BranchConnectorStyle, BranchLayoutMode,
    BranchSide, BranchSummary, Edge, EdgeAnchor, EdgeEndpoint, EdgeKind, EdgeLabel,
    EdgeLabelPlacement, EdgeMarkerKind, EdgeReconnectable, EdgeRoute, FloatingStrategy, Graph,
    GraphValidationError, HandlePosition, Node, NodeExtent, NodeSizing, Port, PortCapacity,
    PortDirection, StructuralConnectorMode, SummaryBracketShape, node_bounds_checked,
};
pub use motion::{
    ExitGhostPolicy, MotionPreset, MotionProfile, OpticalMotionPolicy, ViewportSettleWake,
    exp_decay_factor,
};
pub use paint::palette::*;
pub use paint::{
    CanvasChromeStyle, ConnectHandleGlyph, ConnectHandleVisualStyle, ConnectionPreviewKind,
    ContainerHullOverride, ContainerHullStyle, DropPreviewFrameInputs, DropPreviewLabels,
    DropPreviewPrimitive, DropPreviewScene, DropPreviewStyle, EdgeHalo, EdgeInkInput,
    EdgeInkPalette, EdgeInkPlan, EdgeInkPlanOptions, EdgeInkStyle, EdgeLabelFeedback,
    EdgeLabelPass, EdgeLabelPassScratch, EdgeStyle, EdgeStyleField, EdgeStyleTarget,
    ExitingNodeStyle, GradientBand, GradientBandBuilder, IndicatorGeometry,
    InteractionOverlayScene, LabelKnockout, MinHitSizes, MiniMapNodeInk, MiniMapNodeStyle,
    MiniMapShadow, MiniMapStyle, NodeChromeHint, OffscreenIndicatorStyle, OverlayLayer,
    OverlayPrimitive, OverlayRenderHints, ResolvedEdgeInk, RibbonMeshBuilder, RibbonMeshOptions,
    RibbonVertex, VignetteTrapezoid, build_drop_preview_primitives,
    build_interaction_overlay_primitives, build_vignette_trapezoids, concentric_radius,
    concentric_radius_for_rect, resolve_container_hull, resolve_edge_ink,
    resolve_exiting_node_style, resolve_indicator_geometry, resolve_minimap_node_ink,
    rounded_rect_outline_into, should_dim_edge_label, walk_even_odd_scanlines,
};
pub use policy::{
    ConnectionDecision, ConnectionEndpoint, ConnectionMode, ConnectionRejection,
    ConnectionValidator, GraphPolicy, evaluate_connection, evaluate_port_connection,
};
pub use profile::{
    CameraSettings, CanvasProfile, CollapsedContainerSizing, ConnectTriggerMode, ConnectionPolicy,
    CrossingBudgetPolicy, EdgeCrossingPolicy, EdgeLodPolicy, EmptyWireDropPolicy,
    FrameBudgetPolicy, GestureSettings, InteractionSettings, LayoutCoordinatePolicy,
    MarqueeSelectionMode, MiniMapLayout, NodeBodyConnectModifier, NodeConnectAnchorMode,
    NodeConnectHandleRolePolicy, NodeConnectHandleVisibility, OffscreenIndicatorClickPolicy,
    OffscreenIndicatorPolicy, PastePlacement, ResizeHandleStyle, SceneSettings,
    SideAnchorFanOutPolicy, SideMask, TextDragPolicy, ZoomDetent,
};
pub use routing::{
    DEFAULT_EDGE_INTERACTION_WIDTH, DEFAULT_PARALLEL_EDGE_SPACING, EdgeEndpointPosition,
    EdgeFlattenOptions, EdgeHitTestOptions, EdgePath, EdgePathAnchor, EdgePathFlattenError,
    EdgePathLabel, EdgePathProjection, EdgePathSample, EdgePathSampleError, EdgePathSegment,
    EdgePosition, FlattenedEdgePath, ForkSpineSegments, HandleBounds, MarkerFillMode,
    MarkerGeometry, MarkerMetrics, MarkerPose, MarkerShape, MarkerShapeOptions, PathCommand,
    SharedTrunkPart, bezier_edge_path, commands_conservative_bounds, edge_path_contains_point,
    edge_path_distance, flatten_commands, flatten_commands_into, flatten_edge_path,
    flattened_edge_distance, fork_spine_edge_path, fork_spine_segments, handle_anchor_position,
    marker_metrics, mindmap_branch_edge_path, orthogonal_edge_path, polyline_edge_path,
    resolve_anchor_position, resolve_edge_marker_poses, resolve_edge_path, resolve_edge_path_ex,
    resolve_floating_anchor, resolve_marker_shape, rounded_polyline_edge_path,
    sample_polyline_marker_pose, sample_polyline_marker_pose_with_tangent, smoothstep_edge_path,
    straight_edge_path,
};
pub use rustc_hash::{FxHashMap, FxHashSet};
pub use scene::{
    AdornmentPlacement, AdornmentRole, BendHandleItem, CanvasA11yElement, CanvasA11yFormatter,
    CanvasHitTarget, CanvasPaintLayer, CanvasPart, DebugHitCircle, DebugLodBadge,
    DebugOverlayScene, DynamicPath, EdgeCorridorCache, EdgeCrossingGap, EdgeLabelCandidate,
    EdgeLabelItem, EdgePaintItem, EdgePaintPlan, EdgePathRef, EdgePathView, ExitGhostReason,
    ExitingEdgeItem, ExitingNodeItem, ExitingTrunkItem, FrameHits, FramePlan, FrameStats,
    HitDetail, HitPlan, HitTarget, HostPartId, IndicatorOverride, MeasurementDelta,
    MiniMapNodeRect, MiniMapOptions, MiniMapPlacement, MiniMapProjection, MiniMapScene, MountPlan,
    NodeConnectHandleItem, NodeLayer, NodeLayoutItem, NodeLod, NodeMeasurement, NodeMeasurementRef,
    OffscreenIndicatorItem, OverlayId, OverlayKind, OverlayObstacle, OverlayObstacleKind,
    OverlayOwner, OverlayPlacementMemory, OverlayPlacementOptions, OverlayPlacementOutcome,
    OverlayPlacementRequest, PlacedOverlay, PlacementScratch, PortMeasurement, PortMeasurementRef,
    ReconnectKnobItem, RenderLayoutOptions, RenderLayoutPlan, ResizeHandleItem,
    SharedTrunkPaintItem, SummaryBracketPaintItem, TrunkFamily, TrunkGeometryKind, TrunkGroupKey,
    ZoomMeasurementPolicy, build_minimap_scene, build_minimap_scene_into, clip_hit_rect,
    default_a11y_label, minimap_accent_bar_rect, minimap_node_display_rect, minimap_top_rim_rect,
    place_offscreen_indicators, place_overlay_avoiding_obstacles, resolve_edge_label_rect,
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
    DEFAULT_ANIMATED_DASH_PATTERN, DEFAULT_AS_CHILD_STUB_PX, EdgeEmphasisMode, EdgeEmphasisScale,
    EdgeStrokeInterval, EdgeStrokePrepareOptions, EdgeVisualOptions, EdgeVisualRole,
    EdgeVisualSpec, MAX_HALO_WIDTH_PX, MAX_STROKE_WIDTH_PX, MAX_VISIBLE_DASHES,
    MeasuredScreenCubic, PreparedEdgeStroke, RibbonJoin, RibbonJoinGroup, RibbonSection,
    ScreenCubic, StrokeCap, StrokeCapPolicy, StrokeSample, StrokeWalkScratch,
    TrunkStyleAccumulator, build_bridge_path_into, clip_segment_to_rect_f64, crossing_coverage,
    expand_knockout_rects, expand_knockout_rects_into, flatten_edge_path_to_screen_into,
    for_each_shaft_segment, halo_fade_boundaries, halo_per_side_spread_px,
    halo_total_extra_width_px, knockout_margin_px, marker_stroke_width_cap,
    prepare_crossing_fades_into, prepare_edge_stroke_into, resolve_crossing_arc_gaps,
    resolve_crossing_arc_gaps_into, resolve_edge_stroke_interval,
    resolve_edge_stroke_interval_with_cap, resolve_edge_visual_spec, resolve_edge_visual_state,
    resolve_marker_stroke_width, resolve_path_crossing_gaps_into,
    resolve_summary_bracket_visual_state, ribbon_outer_arc_steps, ribbon_outline_polygon,
    ribbon_outline_polygon_into, sanitize_dash_pattern, sanitize_dash_pattern_min,
    segments_intersect_rect, segments_intersect_rect_with_gaps_scratch, solve_ribbon_inner_joins,
    solve_ribbon_inner_joins_with_scratch, solve_ribbon_joins_with_fringe,
    solve_ribbon_joins_with_scratch, solve_ribbon_sections, solve_ribbon_sections_with_caps,
    solve_ribbon_sections_with_scratch, solve_ribbon_sections_with_stops, solve_strip_with_caps,
    solve_strip_with_scratch, tapered_stroke_outlines, visible_segment_intervals_outside_rects_f64,
    walk_tapered_stroke_outlines_into, walk_visible_stroke_runs,
    walk_visible_stroke_runs_with_gaps, walk_visible_stroke_runs_with_scratch,
};
pub use swr_cache::{RasterRequest, RasterSlot, SwrLookup, SwrRasterCache, SwrRequest};
pub use view::{
    CachedEdgeRoute, CachedStructuralRoute, CanvasView, DerivedEdgeRoute, EdgePaintOrderItem,
    EmphasisMode, MeasuredPort, MeasurementKind, NodeEmphasis, OutlineOptions, OutlineRow,
    PortGeometry, Selection, SelectionMode, SubgraphReach, SyncKind, ViewRevisions, ViewState,
};
pub use viewport::{
    CameraCurve, DEFAULT_VIEWPORT_SETTLE_DELAY_SECS, FocusOptions, PanInertia,
    RevealGeometrySource, RevealOptions, RevealOutcome, RevealPlan, RevealRestore,
    RevealReturnStack, RevealTarget, RevealZoomPolicy, TranslateExtent, ViewportAnchor,
    ViewportAnimator, ViewportBookmark, ViewportConstraints, ViewportHistory, ViewportMetrics,
    ViewportMotionKind, ViewportSettleAction, ViewportSettleTracker, ViewportSettled,
    ViewportTransform, ViewportTransition, ZoomRange, constrain_viewport, fit_viewport,
    fit_viewport_avoiding_panel, fit_viewport_avoiding_panels, fit_viewport_with_insets,
    pan_viewport, quantize_zoom_levels, quantize_zoom_step, reveal_delta, zoom_viewport,
};

/// Canvas-space displacement for each successive graph clipboard paste.
pub const DEFAULT_PASTE_OFFSET: CanvasPoint = CanvasPoint::new(24.0, 24.0);
