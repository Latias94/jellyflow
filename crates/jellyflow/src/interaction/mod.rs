mod connect;
mod container_fit;
mod drag;
mod drop_zone;
pub(crate) use drop_zone::DropProbeScratch;
mod external_drag;
mod group_resize;
mod keyboard;
mod label_drag;
mod pointer_move;
mod pointer_up;
mod resize_bend;
mod selection;
mod snap;
mod types;

use std::collections::{BTreeMap, BTreeSet};

use rustc_hash::FxHashSet;

use crate::geometry::{CanvasPoint, CanvasRect, CanvasSize, ViewDelta, ViewPoint};
use crate::ids::{EdgeId, NodeId, PortId};
use crate::input::{CanvasEffects, PointerSample};
use crate::model::{EdgeEndpoint, EdgeKind, EdgeRoute, HandlePosition, NodeSizing, PortDirection};
use crate::policy::{ConnectionDecision, ConnectionEndpoint};
use crate::profile::{CanvasProfile, ConnectTriggerMode};
use crate::routing::{EdgeEndpointPosition, bezier_edge_path, resolve_anchor_position};
use crate::scene::{HitPlan, HitTarget};
use crate::store::{ApplyOutcome, CommitError, EdgeFacts, GraphSource};
use crate::view::{CanvasView, LiveGeometry, Selection, SelectionMode};
use crate::viewport::{ViewportTransform, pan_viewport};

use self::connect::CycleReachCache;
pub use self::container_fit::fit_container_rect;
use self::container_fit::position_in_rect;
pub use self::drop_zone::{
    ChildDropZoneMode, CustomDropRegion, DragSubject, DropIntent, DropMergeMode, DropPolicy,
    DropPreview, DropRegionId, DropSideBadge, EdgeDropMode, SideBadgeOverflowPolicy,
    evaluate_drop_zone, evaluate_drop_zone_in_viewport,
};
pub use self::external_drag::ExternalDragSession;
pub(crate) use self::group_resize::group_resize_bounds_and_anchor;
use self::snap::{AlignmentSnapLocks, auto_pan_velocity};
pub use self::types::{
    AlignmentAxis, AlignmentGuide, CanvasEvent, CanvasKeyAction, CanvasPressAction, ChangeOrigin,
    ConnectionPreview, CursorHint, CustomPointerEvent, CustomPointerPhase, DropCommitOutcome,
    DropRequest, EdgeBendPreview, EdgeLabelDragPreview, ExternalDragPayload, GroupResizePreview,
    InteractionPresentation, NodeResizePreview, ResizeHandle, SpacingGuide, ToolMode, WireDrop,
};

#[derive(Debug, Clone, Copy, PartialEq)]
enum ConnectPhase {
    Pressed {
        start_view: ViewPoint,
        dragged: bool,
        trigger: ConnectTriggerMode,
    },
    ClickArmed,
}

#[derive(Debug, Clone)]
struct NodeDrag {
    snap_scratch: snap::DragSnapScratch,
    display_offsets: BTreeMap<NodeId, CanvasPoint>,
    primary_nodes: Vec<NodeId>,
    carry_members: bool,
    has_locked_selection: bool,
    origins: Vec<(NodeId, CanvasPoint)>,
    branch_excluded: FxHashSet<NodeId>,
    moving_nodes: FxHashSet<NodeId>,
    carried_followers: FxHashSet<NodeId>,
    start_canvas: CanvasPoint,
    delta: CanvasPoint,
    raw_delta: CanvasPoint,
    guides: Vec<AlignmentGuide>,
    spacing: Vec<SpacingGuide>,
    locks: AlignmentSnapLocks,
    drop_preview: Option<DropPreview>,
    container_overrides: crate::FxHashMap<NodeId, Option<NodeId>>,
    fitted_containers: BTreeMap<NodeId, CanvasRect>,
    fit_scratch: Option<Box<container_fit::FitScratch>>,
}

#[derive(Debug, Clone)]
struct ResizeState {
    node: NodeId,
    handle: ResizeHandle,
    start_canvas: CanvasPoint,
    initial_rect: CanvasRect,
    initial_sizing: NodeSizing,
    initial_origin: (f32, f32),
    initial_doc_pos: CanvasPoint,
    initial_view_anchor: CanvasPoint,
    current_rect: CanvasRect,
    current_pos: CanvasPoint,
    current_sizing: NodeSizing,
    guides: Vec<AlignmentGuide>,
    fitted_containers: BTreeMap<NodeId, CanvasRect>,
    fit_scratch: Option<Box<container_fit::FitScratch>>,
    snap_candidates: Vec<NodeId>,
}

#[derive(Debug, Clone, Copy)]
struct BendState {
    edge: EdgeId,
    initial_route: EdgeRoute,
    current_route: EdgeRoute,
    handle_pos: CanvasPoint,
    start_canvas: CanvasPoint,
}

#[derive(Debug, Clone)]
struct PanSamples([Option<(f64, ViewPoint)>; 12]);

impl PanSamples {
    fn new(sample: PointerSample) -> Self {
        let mut history = Self([None; 12]);
        history.record(sample, true);
        history
    }

    fn record(&mut self, sample: PointerSample, moved: bool) {
        let time = sample.timestamp_secs;
        if !time.is_finite() || self.0[11].is_some_and(|(last, _)| time < last) {
            self.0.fill(None);
            return;
        }
        if let Some((last, pos)) = &mut self.0[11]
            && time == *last
        {
            *pos = sample.view_pos;
        } else if moved {
            self.0.rotate_left(1);
            self.0[11] = Some((time, sample.view_pos));
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum PointerStep {
    Move,
    Camera,
    Release,
}

// Only the final segment can move while the pointer is stationary. Keep its
// intersections separate so retracting the tip leaves older cuts intact.
#[derive(Debug, Clone, Default)]
struct CutTip {
    edges: Vec<EdgeId>,
    branches: Vec<NodeId>,
}

#[derive(Debug, Clone)]
enum InteractionMode {
    Idle,
    PendingClick {
        node: NodeId,
        start_view: ViewPoint,
        start_canvas: CanvasPoint,
        selection_mode: SelectionMode,
        deferred_toggle_deselect: bool,
        draggable: bool,
        carry_members: bool,
        display_offsets: BTreeMap<NodeId, CanvasPoint>,
    },
    SuppressedClick,
    DraggingNodes(Box<NodeDrag>),
    PendingResize {
        start_view: ViewPoint,
        state: ResizeState,
    },
    ResizingNode(ResizeState),
    PendingGroupResize {
        start_view: ViewPoint,
        state: Box<group_resize::GroupResizeState>,
    },
    ResizingGroup(Box<group_resize::GroupResizeState>),
    PendingBend {
        start_view: ViewPoint,
        state: BendState,
    },
    BendingEdge(BendState),
    PendingLabelDrag {
        start_view: ViewPoint,
        state: label_drag::LabelDragState,
    },
    DraggingEdgeLabel(label_drag::LabelDragState),
    Panning {
        last_view: ViewPoint,
        samples: PanSamples,
    },
    PendingMarquee {
        start_view: ViewPoint,
        start_canvas: CanvasPoint,
        selection_mode: SelectionMode,
        baseline: Selection,
        container: Option<NodeId>,
    },
    Marquee {
        start_canvas: CanvasPoint,
        current_canvas: CanvasPoint,
        selection_mode: SelectionMode,
        baseline: Selection,
    },
    PendingLasso {
        start_view: ViewPoint,
        start_canvas: CanvasPoint,
        selection_mode: SelectionMode,
        baseline: Selection,
        container: Option<NodeId>,
    },
    Lassoing {
        points: Vec<CanvasPoint>,
        selection_mode: SelectionMode,
        baseline: Selection,
    },
    CuttingEdges {
        polyline: Vec<CanvasPoint>,
        tip: CutTip,
        hit_edges: BTreeSet<EdgeId>,
        hit_branches: BTreeSet<NodeId>,
    },
    Connecting {
        origin_handle_side: Option<HandlePosition>,
        from: ConnectionEndpoint,
        from_direction: Option<PortDirection>,
        kind: EdgeKind,
        reverse_preview: bool,
        phase: ConnectPhase,
        current_canvas: CanvasPoint,
        reconnecting: Option<(EdgeId, EdgeEndpoint)>,
        snapped_target: Option<(ConnectionEndpoint, ConnectionDecision)>,
        cycle_cache: Option<CycleReachCache>,
    },
    ExternalDragging {
        payload_id: String,
        drop_preview: Option<DropPreview>,
    },
}

impl InteractionMode {
    fn mutates_document(&self) -> bool {
        matches!(
            self,
            Self::DraggingNodes(_)
                | Self::ResizingNode(_)
                | Self::PendingResize { .. }
                | Self::PendingGroupResize { .. }
                | Self::ResizingGroup(_)
                | Self::BendingEdge(_)
                | Self::PendingBend { .. }
                | Self::PendingLabelDrag { .. }
                | Self::DraggingEdgeLabel(_)
                | Self::CuttingEdges { .. }
                | Self::Connecting { .. }
                | Self::ExternalDragging { .. }
        )
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct InteractionOutput {
    pub batch: crate::ChangeBatch,
    pub released_positions: rustc_hash::FxHashMap<NodeId, CanvasPoint>,
}
/// Synchronous, renderer-neutral canvas interaction state machine.
#[derive(Debug, Clone)]
pub(crate) struct CanvasController {
    pub output: InteractionOutput,
    pub profile: CanvasProfile,
    pub tool_mode: ToolMode,
    mode: InteractionMode,
    pan_residual: [f64; 2],
    last_sample: Option<(PointerSample, ViewportTransform, u64)>,
    hovered_target: HitTarget,
    hovered_part: Option<crate::CanvasPart>,
    hover_changed: bool,
    hovered_node: Option<NodeId>,
    hovered_backdrop_interior: bool,
    hovered_chrome_cursor: Option<CursorHint>,
    hovered_edge: Option<EdgeId>,
    hovered_port: Option<PortId>,
    hovered_pointer_pos: Option<ViewPoint>,
    hovered_connect_side: Option<(NodeId, HandlePosition)>,
    connect_side_changed: bool,
    bend_route_scratch: Option<crate::view::CachedEdgeRoute>,
    connect_candidates: Vec<NodeId>,
    snap_stamp: Option<(
        crate::DocumentKey,
        crate::GraphRevisions,
        crate::GraphPolicy,
        u64,
    )>,
    selection_scratch: selection::SelectionScratch,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct GestureHits<'a> {
    pub options: crate::RenderLayoutOptions,
    pub pointer_occluded: bool,
    pub plan: Option<&'a HitPlan>,
    pub layout: Option<&'a LiveGeometry>,
}

fn safe_drop_rect(
    view: &CanvasView,
    size: crate::ViewSize,
    insets: crate::ViewInsets,
) -> Option<CanvasRect> {
    crate::ViewportMetrics::new(view.viewport, size, insets)
        .effective_safe_view_rect()?
        .to_canvas_rect(view.viewport)
}

impl Default for CanvasController {
    fn default() -> Self {
        Self::new(CanvasProfile::default())
    }
}

impl CanvasController {
    pub fn new(profile: CanvasProfile) -> Self {
        Self {
            output: Default::default(),
            profile,
            tool_mode: ToolMode::Select,
            mode: InteractionMode::Idle,
            pan_residual: [0.; 2],
            last_sample: None,
            hovered_target: HitTarget::Background,
            hovered_part: None,
            hover_changed: false,
            hovered_node: None,
            hovered_backdrop_interior: false,
            hovered_chrome_cursor: None,
            hovered_edge: None,
            hovered_port: None,
            hovered_pointer_pos: None,
            hovered_connect_side: None,
            connect_side_changed: false,
            bend_route_scratch: None,
            connect_candidates: Vec::new(),
            snap_stamp: None,
            selection_scratch: selection::SelectionScratch::default(),
        }
    }

    pub fn is_idle(&self) -> bool {
        matches!(self.mode, InteractionMode::Idle)
    }

    /// A press may span several spring steps before crossing the drag threshold.
    /// Sample again until activation, then keep this display offset out of the document delta.
    pub(crate) fn prepare_drop_takeover(
        &mut self,
        animator: &crate::LayoutAnimator,
        view: &CanvasView,
    ) {
        let InteractionMode::PendingClick {
            display_offsets, ..
        } = &mut self.mode
        else {
            return;
        };
        display_offsets.clear();
        display_offsets.extend(
            animator.visual_node_ids().filter_map(|id| {
                Some((id, animator.drop_position(id)? - view.view_resting_pos(id)?))
            }),
        );
    }

    pub(crate) fn drag_delta_for(&self, id: NodeId) -> Option<CanvasPoint> {
        match &self.mode {
            InteractionMode::DraggingNodes(d) if d.moving_nodes.contains(&id) => {
                Some(d.display_delta(id))
            }
            _ => None,
        }
    }

    pub(crate) fn active_drop(&self) -> Option<(DropPreview, &[NodeId])> {
        match &self.mode {
            InteractionMode::DraggingNodes(state) => {
                Some((state.drop_preview?, &state.primary_nodes))
            }
            InteractionMode::ExternalDragging { drop_preview, .. } => Some(((*drop_preview)?, &[])),
            _ => None,
        }
    }

    pub(crate) fn dragging_locked_nodes(&self, view: &CanvasView) -> bool {
        matches!(&self.mode, InteractionMode::DraggingNodes(drag)
            if drag.moving_nodes.iter().any(|&id| view.locks_node_coordinates(id)))
    }

    pub fn has_drop_preview(&self) -> bool {
        matches!(
            self.mode,
            InteractionMode::DraggingNodes(_) | InteractionMode::ExternalDragging { .. }
        )
    }

    pub(crate) fn primary_hidden(&self, view: &CanvasView) -> bool {
        let hidden = |id| !view.is_node_effectively_visible(id);
        match &self.mode {
            InteractionMode::PendingClick { node, .. } => hidden(*node),
            InteractionMode::DraggingNodes(drag) => drag.primary_nodes.iter().copied().any(hidden),
            InteractionMode::PendingResize { state, .. } | InteractionMode::ResizingNode(state) => {
                hidden(state.node)
            }
            InteractionMode::PendingGroupResize { state, .. }
            | InteractionMode::ResizingGroup(state) => state.member_ids().any(hidden),
            _ => false,
        }
    }

    pub fn queries_layout_geometry(&self) -> bool {
        self.has_drop_preview()
            || matches!(
                self.mode,
                InteractionMode::PendingClick { .. }
                    | InteractionMode::CuttingEdges { .. }
                    | InteractionMode::PendingLabelDrag { .. }
                    | InteractionMode::DraggingEdgeLabel(_)
                    | InteractionMode::PendingMarquee { .. }
                    | InteractionMode::Marquee { .. }
                    | InteractionMode::PendingLasso { .. }
                    | InteractionMode::Lassoing { .. }
            )
    }

    pub(crate) fn has_document_gesture(&self) -> bool {
        self.mode.mutates_document()
    }

    pub fn is_panning(&self) -> bool {
        matches!(self.mode, InteractionMode::Panning { .. })
    }

    pub fn is_pointer_captured(&self) -> bool {
        !matches!(
            self.mode,
            InteractionMode::Idle
                | InteractionMode::ExternalDragging { .. }
                | InteractionMode::Connecting {
                    phase: ConnectPhase::ClickArmed,
                    ..
                }
        )
    }

    pub fn cursor_hint(&self) -> CursorHint {
        match &self.mode {
            InteractionMode::SuppressedClick
            | InteractionMode::Connecting {
                snapped_target: Some((_, ConnectionDecision::Rejected(_))),
                ..
            } => CursorHint::NotAllowed,
            InteractionMode::PendingClick { .. } => CursorHint::Pointer,
            InteractionMode::PendingBend { .. } | InteractionMode::PendingLabelDrag { .. } => {
                CursorHint::Grab
            }
            InteractionMode::Panning { .. }
            | InteractionMode::BendingEdge(_)
            | InteractionMode::DraggingEdgeLabel(_) => CursorHint::Grabbing,
            InteractionMode::DraggingNodes(_) => CursorHint::Move,
            InteractionMode::ResizingNode(state) | InteractionMode::PendingResize { state, .. } => {
                state.handle.cursor_hint()
            }
            InteractionMode::ResizingGroup(state)
            | InteractionMode::PendingGroupResize { state, .. } => {
                state.preview.handle.cursor_hint()
            }
            InteractionMode::Marquee { .. }
            | InteractionMode::Lassoing { .. }
            | InteractionMode::CuttingEdges { .. }
            | InteractionMode::Connecting { .. } => CursorHint::Crosshair,
            InteractionMode::ExternalDragging {
                drop_preview: Some(drop_preview),
                ..
            } => match drop_preview.intent {
                DropIntent::Canvas { .. } => CursorHint::Crosshair,
                _ => CursorHint::Pointer,
            },
            _ if matches!(self.hovered_target, HitTarget::OffscreenIndicator(_)) => {
                CursorHint::Pointer
            }
            _ => match self.tool_mode {
                ToolMode::Hand => CursorHint::Grab,
                ToolMode::Connect | ToolMode::Lasso | ToolMode::Cut => CursorHint::Crosshair,
                ToolMode::Custom | ToolMode::Passthrough => CursorHint::Default,
                ToolMode::Select => self.hovered_chrome_cursor.unwrap_or_else(|| {
                    if self.hovered_port.is_some() {
                        CursorHint::Crosshair
                    } else if (self.hovered_node.is_some() && !self.hovered_backdrop_interior)
                        || self.hovered_edge.is_some()
                    {
                        CursorHint::Pointer
                    } else {
                        CursorHint::Default
                    }
                }),
            },
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn on_hover<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &CanvasView,
        part: crate::CanvasPart,
        pos: ViewPoint,
        hover_bridge: Option<NodeId>,
        hover_edge: Option<EdgeId>,
        plan: Option<&crate::HitPlan>,
    ) -> CanvasEffects {
        if !self.is_idle() {
            return self.idle_output();
        }
        let target = part.precise_target();
        let policy = source.policy();
        let (node, edge, port, chrome_cursor) = match target {
            HitTarget::Background if matches!(part, crate::CanvasPart::Host(_)) => {
                (None, None, None, Some(CursorHint::Pointer))
            }
            HitTarget::Node(node) => {
                let interactive = source
                    .node(node)
                    .is_some_and(|n| view.can_drag_node(&policy, &n) || policy.node_selectable(&n));
                let cursor = (!interactive).then_some(CursorHint::Default);
                (hover_bridge.or(Some(node)), None, None, cursor)
            }
            HitTarget::SummaryBracket(node)
                if !source
                    .node(node)
                    .is_some_and(|n| policy.node_selectable(&n)) =>
            {
                (None, None, None, Some(CursorHint::Default))
            }
            HitTarget::SummaryBracket(node) | HitTarget::NodeAdornment(node, _) => {
                (Some(node), None, None, Some(CursorHint::Pointer))
            }
            HitTarget::DropBadge(node, _) => (Some(node), None, None, None),
            HitTarget::Port(port) => (
                source.port(port).map(|facts| facts.node),
                None,
                Some(port),
                None,
            ),
            HitTarget::StructuralBranch(_) => (
                hover_bridge,
                None,
                None,
                Some(
                    if matches!(part, crate::CanvasPart::BranchReconnectKnob(_)) {
                        CursorHint::Crosshair
                    } else {
                        CursorHint::Pointer
                    },
                ),
            ),
            HitTarget::EdgeLabel(edge, _)
                if self.profile.scene.draggable_edge_labels
                    && source
                        .edge(edge)
                        .is_some_and(|e| policy.edge_label_draggable(&e)) =>
            {
                (hover_bridge, Some(edge), None, Some(CursorHint::Grab))
            }
            HitTarget::Edge(edge) | HitTarget::EdgeLabel(edge, _) => {
                let interactive = source
                    .edge(edge)
                    .is_some_and(|e| policy.edge_selectable(&e));
                let cursor = (!interactive).then_some(CursorHint::Default);
                (hover_bridge, Some(edge), None, cursor)
            }
            HitTarget::Resize(node, handle) => (Some(node), None, None, Some(handle.cursor_hint())),
            HitTarget::GroupResize(handle) => (None, None, None, Some(handle.cursor_hint())),
            HitTarget::Bend(edge) => (None, Some(edge), None, Some(CursorHint::Grab)),
            HitTarget::Reconnect(edge, _) => (None, Some(edge), None, Some(CursorHint::Crosshair)),
            HitTarget::Connect(node, _) => (Some(node), None, None, Some(CursorHint::Crosshair)),
            HitTarget::Overlay(_) => (hover_bridge, hover_edge, None, None),
            HitTarget::Background => (hover_bridge, None, None, None),
            HitTarget::OffscreenIndicator(_) => (None, None, None, Some(CursorHint::Pointer)),
            HitTarget::MiniMap | HitTarget::Occluder => (None, None, None, None),
        };
        // The bridge affects hover ownership only. Keep the original part for dispatch.
        let edge = if matches!(part, crate::CanvasPart::Host(_)) {
            edge
        } else {
            edge.or(hover_edge)
        };
        let interior = chrome_cursor.is_none()
            && port.is_none()
            && node.is_some_and(|node| {
                source
                    .node(node)
                    .is_some_and(|node| node.is_container || node.z_index < 0)
                    && view.node_rect(source, node).is_some_and(|rect| {
                        let rect = view.active_bounds(node, plan.map(crate::HitPlan::hulls), rect);
                        !self
                            .profile
                            .gestures
                            .hits_container_drag_handle(rect, pos, view.viewport)
                    })
            });
        let prev_connect_side = self.hovered_connect_side;
        self.hovered_pointer_pos = pos.is_finite().then_some(pos);
        let next_connect_side = if self.profile.connection.show_node_connect_handles {
            let selected = &view.selection().nodes;
            let single_selected = selected.first().copied().filter(|_| selected.len() == 1);
            let candidate = match self.profile.connection.node_connect_handle_visibility {
                crate::NodeConnectHandleVisibility::SelectedOnly => single_selected,
                crate::NodeConnectHandleVisibility::HoveredOrSelected
                | crate::NodeConnectHandleVisibility::NearestSideOnHover => node
                    .filter(|&id| source.node(id).is_some_and(|facts| facts.z_index >= 0))
                    .or(single_selected),
            };
            candidate.and_then(|cid| {
                crate::scene::nearest_connect_handle_side(
                    view,
                    source,
                    &self.profile,
                    plan?,
                    cid,
                    pos,
                )
                .map(|side| (cid, side))
            })
        } else {
            None
        };
        let connect_side_changed = prev_connect_side != next_connect_side;
        self.hovered_connect_side = next_connect_side;
        self.connect_side_changed |= connect_side_changed;
        let chrome_changed = self.hovered_part != Some(part)
            || self.hovered_target != target
            || self.hovered_backdrop_interior != interior
            || self.hovered_chrome_cursor != chrome_cursor
            || connect_side_changed;
        let changed = self.set_hover(target, node, edge, port);
        self.hovered_part = Some(part);
        self.hovered_backdrop_interior = interior;
        self.hovered_chrome_cursor = chrome_cursor;
        CanvasEffects {
            redraw: changed || chrome_changed,
            ..self.idle_output()
        }
    }

    pub(crate) fn take_connect_side_changed(&mut self) -> bool {
        std::mem::take(&mut self.connect_side_changed)
    }

    pub(crate) fn optical_hover(&self) -> (Option<NodeId>, Option<crate::ViewEdgeId>) {
        (
            self.hovered_node,
            self.hovered_edge
                .map(crate::ViewEdgeId::Authored)
                .or_else(|| {
                    self.hovered_structural_branch()
                        .map(crate::ViewEdgeId::Structural)
                }),
        )
    }

    pub(crate) fn hovered_structural_branch(&self) -> Option<NodeId> {
        match self.hovered_target {
            HitTarget::StructuralBranch(child) => Some(child),
            _ => None,
        }
    }

    pub(crate) fn clear_hover(&mut self) -> bool {
        let side_cleared = self.clear_connect_hover();
        let hover_cleared = self.set_hover(HitTarget::Background, None, None, None);
        side_cleared || hover_cleared
    }

    pub(crate) fn clear_connect_handle_hover(&mut self) -> bool {
        self.hovered_pointer_pos = None;
        let side_cleared = self.hovered_connect_side.take().is_some();
        self.connect_side_changed = false;
        let handle_cleared = if matches!(self.hovered_target, HitTarget::Connect(..))
            || matches!(
                self.hovered_part,
                Some(crate::CanvasPart::NodeConnectHandle { .. })
            ) {
            self.set_hover(HitTarget::Background, None, None, None) || true
        } else {
            false
        };
        side_cleared || handle_cleared
    }

    fn clear_connect_hover(&mut self) -> bool {
        self.hovered_pointer_pos = None;
        let side_cleared = self.hovered_connect_side.take().is_some();
        self.connect_side_changed |= side_cleared;
        side_cleared
    }

    fn set_hover(
        &mut self,
        target: HitTarget,
        node: Option<NodeId>,
        edge: Option<EdgeId>,
        port: Option<PortId>,
    ) -> bool {
        let previous_branch = self.hovered_structural_branch();
        self.hovered_target = target;
        self.hovered_part = None;
        let changed = self.hovered_node != node
            || self.hovered_edge != edge
            || self.hovered_port != port
            || previous_branch != self.hovered_structural_branch();
        self.hover_changed |= changed;
        self.hovered_node = node;
        self.hovered_backdrop_interior = false;
        self.hovered_chrome_cursor = None;
        self.hovered_edge = edge;
        self.hovered_port = port;
        changed
    }

    pub fn prune_hover<S: GraphSource + ?Sized>(&mut self, source: &S, view: &CanvasView) {
        if let HitTarget::StructuralBranch(child) = self.hovered_target
            && view.structural_route(child).is_none()
        {
            self.clear_hover();
        }
        let visible = self.visible_hover(source, view);
        if visible != (self.hovered_node, self.hovered_edge, self.hovered_port) {
            self.clear_connect_hover();
            self.set_hover(HitTarget::Background, visible.0, visible.1, visible.2);
        } else if self
            .hovered_connect_side
            .is_some_and(|(node, _)| !view.is_node_effectively_visible(node))
        {
            self.clear_connect_hover();
        }
    }

    fn visible_hover<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        view: &CanvasView,
    ) -> (Option<NodeId>, Option<EdgeId>, Option<PortId>) {
        let node = self
            .hovered_node
            .filter(|&id| view.is_node_effectively_visible(id));
        let edge = self.hovered_edge.filter(|&id| {
            source
                .edge(id)
                .is_some_and(|edge| edge_effectively_visible(view, &edge))
        });
        let port = self.hovered_port.filter(|&id| {
            source
                .port(id)
                .is_some_and(|port| view.is_node_effectively_visible(port.node))
        });
        (node, edge, port)
    }

    // Sync and HUD occlusion can clear hover between inputs. Report the final state
    // once on the next dispatch, including a move directly between two branches.
    pub(crate) fn flush_hover(&mut self, effects: &mut CanvasEffects) {
        if std::mem::take(&mut self.hover_changed) {
            effects.redraw = true;
            effects.events.push(CanvasEvent::HoverChanged {
                node: self.hovered_node,
                edge: self.hovered_edge,
                structural_branch: self.hovered_structural_branch(),
                port: self.hovered_port,
            });
        }
    }

    pub(crate) fn clear_occluded_targets(&mut self) {
        match &mut self.mode {
            InteractionMode::DraggingNodes(state) => state.clear_drop(),
            InteractionMode::Connecting { snapped_target, .. } => *snapped_target = None,
            _ => {}
        }
    }

    pub fn on_pointer_leave(&mut self) -> CanvasEffects {
        let target_changed =
            self.hovered_target != HitTarget::Background || self.hovered_part.is_some();
        let changed = self.clear_hover();
        CanvasEffects {
            redraw: changed || target_changed,
            ..self.idle_output()
        }
    }

    pub fn cancel(&mut self) -> CanvasEffects {
        let redraw = !self.is_idle();
        self.mode = InteractionMode::Idle;
        self.pan_residual = [0.; 2];
        self.last_sample = None;
        CanvasEffects {
            redraw,
            ..self.idle_output()
        }
    }

    fn reject_read_only(&mut self) -> CanvasEffects {
        let mut effects = self.cancel();
        effects
            .apply_outcomes
            .push(ApplyOutcome::Rejected(CommitError::ReadOnly));
        effects
            .events
            .push(CanvasEvent::MutationRejected(CommitError::ReadOnly));
        effects.consumed = true;
        effects
    }

    fn track_pointer(&mut self, sample: PointerSample, view: &CanvasView) {
        self.last_sample = Some((sample, view.viewport, view.scene_rev()));
    }

    fn was_sampled(&self, sample: PointerSample, view: &CanvasView) -> bool {
        self.last_sample
            .is_some_and(|(last, transform, scene_rev)| {
                transform == view.viewport
                    && scene_rev == view.scene_rev()
                    && last.view_pos == sample.view_pos
                    && last.button == sample.button
                    && last.modifiers == sample.modifiers
                    && last.viewport_size == sample.viewport_size
                    && last.click_count == sample.click_count
            })
    }

    fn panned_viewport(
        &self,
        view: &CanvasView,
        delta: ViewDelta,
        size: crate::ViewSize,
    ) -> Option<ViewportTransform> {
        pan_viewport(
            view.viewport,
            delta,
            self.profile.camera.constraints.for_viewport(size),
        )
        .filter(|next| *next != view.viewport)
    }

    /// Only gestures that already own a world-space preview follow camera changes.
    pub(crate) fn follows_camera(&self) -> bool {
        matches!(
            self.mode,
            InteractionMode::DraggingNodes(_)
                | InteractionMode::ResizingNode(_)
                | InteractionMode::ResizingGroup(_)
                | InteractionMode::BendingEdge(_)
                | InteractionMode::DraggingEdgeLabel(_)
                | InteractionMode::Marquee { .. }
                | InteractionMode::Lassoing { .. }
                | InteractionMode::CuttingEdges { .. }
                | InteractionMode::ExternalDragging { .. }
                | InteractionMode::Connecting {
                    phase: ConnectPhase::Pressed { dragged: true, .. } | ConnectPhase::ClickArmed,
                    ..
                }
        )
    }

    fn auto_pan_step(
        &self,
        sample: PointerSample,
        dt_secs: f32,
        branch: bool,
    ) -> Option<ViewDelta> {
        if !branch && !self.follows_camera() {
            return None;
        }
        let v = auto_pan_velocity(
            sample.view_pos,
            sample.viewport_size,
            self.profile.gestures,
            self.profile.camera.safe_insets,
        );
        (!v.is_zero()).then_some(ViewDelta::new(v.x * dt_secs, v.y * dt_secs))
    }

    pub fn auto_pan_active(&self, view: &CanvasView, sample: PointerSample) -> bool {
        self.auto_pan_active_for(view, sample, false)
    }
    pub(crate) fn auto_pan_active_for(
        &self,
        view: &CanvasView,
        sample: PointerSample,
        branch: bool,
    ) -> bool {
        self.auto_pan_step(sample, 1.0, branch)
            .and_then(|delta| self.panned_viewport(view, delta, sample.viewport_size))
            .is_some()
    }

    pub(crate) fn auto_pan_viewport(
        &mut self,
        view: &CanvasView,
        dt_secs: f32,
        sample: PointerSample,
        branch: bool,
    ) -> Option<ViewportTransform> {
        let Some(step) = self.auto_pan_step(sample, dt_secs, branch) else {
            self.pan_residual = [0.; 2];
            return None;
        };
        let current = view.viewport;
        let advance = |old: f32, delta: f32, residual: f64| {
            if delta == 0. {
                return (old, 0.);
            }
            let requested = f64::from(delta) / f64::from(current.zoom) + residual;
            let new = (f64::from(old) + requested) as f32;
            (new, requested - (f64::from(new) - f64::from(old)))
        };
        let (x, rx) = advance(current.pan.x, step.x, self.pan_residual[0]);
        let (y, ry) = advance(current.pan.y, step.y, self.pan_residual[1]);
        let Some(next) =
            ViewportTransform::new(CanvasPoint::new(x, y), current.zoom).and_then(|v| {
                crate::viewport::constrain_viewport(
                    v,
                    self.profile
                        .camera
                        .constraints
                        .for_viewport(sample.viewport_size),
                )
            })
        else {
            self.pan_residual = [0.; 2];
            return None;
        };
        self.pan_residual = [
            if next.pan.x == x { rx } else { 0. },
            if next.pan.y == y { ry } else { 0. },
        ];
        (next != current).then_some(next)
    }

    pub fn visual_rect(&self, node: NodeId, rect: CanvasRect) -> Option<CanvasRect> {
        match &self.mode {
            InteractionMode::ResizingNode(state) if state.node == node => Some(state.current_rect),
            InteractionMode::DraggingNodes(state) => {
                state.fitted_containers.get(&node).copied().or_else(|| {
                    state
                        .moving_nodes
                        .contains(&node)
                        .then(|| rect.translated(state.display_delta(node)).unwrap_or(rect))
                })
            }
            InteractionMode::ResizingNode(state) => state.fitted_containers.get(&node).copied(),
            InteractionMode::ResizingGroup(state) => state.preview.nodes.get(&node).copied(),
            _ => None,
        }
    }

    pub fn has_visual_override(&self, node: NodeId) -> bool {
        match &self.mode {
            InteractionMode::DraggingNodes(state) => {
                state.moving_nodes.contains(&node) || state.fitted_containers.contains_key(&node)
            }
            InteractionMode::ResizingNode(state) => {
                state.node == node || state.fitted_containers.contains_key(&node)
            }
            InteractionMode::ResizingGroup(state) => state.preview.nodes.contains_key(&node),
            _ => false,
        }
    }

    pub fn visual_node_ids(&self) -> impl Iterator<Item = NodeId> + '_ {
        let (dragged, resized, fitted) = match &self.mode {
            InteractionMode::DraggingNodes(state) => (
                Some(&state.moving_nodes),
                None,
                Some(&state.fitted_containers),
            ),
            InteractionMode::ResizingNode(state) => {
                (None, Some(state.node), Some(&state.fitted_containers))
            }
            InteractionMode::ResizingGroup(state) => (None, None, Some(&state.preview.nodes)),
            _ => (None, None, None),
        };
        dragged
            .into_iter()
            .flatten()
            .copied()
            .chain(resized)
            .chain(fitted.into_iter().flat_map(|rects| rects.keys().copied()))
    }

    pub fn has_live_node_geometry(&self) -> bool {
        matches!(
            self.mode,
            InteractionMode::DraggingNodes(_)
                | InteractionMode::ResizingNode(_)
                | InteractionMode::ResizingGroup(_)
        )
    }

    pub fn has_modifier_sensitive_gesture(&self) -> bool {
        matches!(
            self.mode,
            InteractionMode::DraggingNodes(_)
                | InteractionMode::ResizingNode(_)
                | InteractionMode::ResizingGroup(_)
                | InteractionMode::BendingEdge(_)
                | InteractionMode::DraggingEdgeLabel(_)
                | InteractionMode::PendingMarquee { .. }
                | InteractionMode::PendingLasso { .. }
                | InteractionMode::Marquee { .. }
                | InteractionMode::Lassoing { .. }
                | InteractionMode::Connecting {
                    phase: ConnectPhase::ClickArmed | ConnectPhase::Pressed { dragged: true, .. },
                    ..
                }
                | InteractionMode::ExternalDragging { .. }
        )
    }

    pub(crate) fn active_handle(&self) -> Option<HitTarget> {
        match &self.mode {
            InteractionMode::Connecting {
                reconnecting: Some((edge, endpoint)),
                ..
            } => Some(HitTarget::Reconnect(*edge, *endpoint)),
            InteractionMode::PendingBend { state, .. } => Some(HitTarget::Bend(state.edge)),
            InteractionMode::PendingResize { state, .. } => {
                Some(HitTarget::Resize(state.node, state.handle))
            }
            InteractionMode::PendingGroupResize { state, .. } => {
                Some(HitTarget::GroupResize(state.preview.handle))
            }
            InteractionMode::ResizingNode(state) => {
                Some(HitTarget::Resize(state.node, state.handle))
            }
            InteractionMode::ResizingGroup(state) => {
                Some(HitTarget::GroupResize(state.preview.handle))
            }
            InteractionMode::BendingEdge(state) => Some(HitTarget::Bend(state.edge)),
            _ => None,
        }
    }

    pub(crate) const fn hovered_part(&self) -> Option<crate::CanvasPart> {
        self.hovered_part
    }

    /// Projects active interaction state into render-ready overlays.
    pub fn populate_presentation_into<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        view: &CanvasView,
        out: &mut InteractionPresentation,
    ) {
        let previous_wire = out.connection_preview.take();
        let payload = out.external_payload_id.take();
        let previous_group_resize = out.group_resize.take();
        out.clear();
        let (hovered_node, hovered_edge, hovered_port) = self.visible_hover(source, view);
        *out = InteractionPresentation {
            gesture_active: !self.is_idle()
                && !matches!(
                    self.mode,
                    InteractionMode::ExternalDragging {
                        drop_preview: None,
                        ..
                    }
                ),
            pressed_handle: self.active_handle(),
            hovered_target: self.hovered_target,
            hovered_part: self.hovered_part,
            hovered_node,
            hovered_edge,
            hovered_structural_branch: self
                .hovered_structural_branch()
                .filter(|&id| view.structural_route(id).is_some()),
            hovered_port,
            hovered_adornment: match self.hovered_target {
                HitTarget::NodeAdornment(node, slot) if hovered_node == Some(node) => {
                    Some((node, slot))
                }
                _ => None,
            },
            pointer_view_pos: self.hovered_pointer_pos,
            settled_zoom: view.viewport().zoom,
            zoom_scale_ratio: 1.0,
            cursor: self.cursor_hint(),
            ..std::mem::take(out)
        };
        let fitted = match &self.mode {
            InteractionMode::DraggingEdgeLabel(state) => {
                out.dragging_edge_label = state.preview;
                None
            }
            InteractionMode::ResizingGroup(state) => {
                let mut preview = previous_group_resize.unwrap_or_else(|| {
                    crate::GroupResizePreview::new(
                        state.preview.handle,
                        state.preview.bounds,
                        BTreeMap::new(),
                        Vec::new(),
                    )
                });
                preview.handle = state.preview.handle;
                preview.bounds = state.preview.bounds;
                preview
                    .nodes
                    .retain(|id, _| state.preview.nodes.contains_key(id));
                for (&id, &rect) in &state.preview.nodes {
                    if let Some(slot) = preview.nodes.get_mut(&id) {
                        *slot = rect;
                    } else {
                        preview.nodes.insert(id, rect);
                    }
                }
                preview.guides.clone_from(&state.preview.guides);
                out.group_resize = Some(preview);
                out.alignment_guides.clone_from(&state.preview.guides);
                None
            }
            InteractionMode::DraggingNodes(state) => {
                out.drag_roots.extend(&state.primary_nodes);
                out.dragging_nodes.extend(
                    state
                        .moving_nodes
                        .iter()
                        .copied()
                        .filter(|id| !state.fitted_containers.contains_key(id)),
                );
                // A single moving card can express its entire display offset as a translation.
                out.drag_delta = match state.origins.as_slice() {
                    [(id, _)] => state.display_delta(*id),
                    _ => state.delta,
                };
                for &id in state.display_offsets.keys() {
                    if state.origins.len() > 1
                        && out.dragging_nodes.contains(&id)
                        && let Some(rest) = view.view_resting_pos(id)
                    {
                        out.node_visual_overrides
                            .insert(id, rest + state.display_delta(id));
                    }
                }
                out.alignment_guides.clone_from(&state.guides);
                out.spacing_guides.clone_from(&state.spacing);
                out.drop_preview = state.drop_preview;
                Some(&state.fitted_containers)
            }
            InteractionMode::ResizingNode(state) => {
                out.resizing_node = Some(
                    NodeResizePreview::new(
                        state.node,
                        state.current_rect,
                        state.current_pos,
                        state.current_sizing,
                    )
                    .with_handle(state.handle),
                );
                out.alignment_guides.clone_from(&state.guides);
                Some(&state.fitted_containers)
            }
            _ => None,
        };
        if let Some(fitted) = fitted {
            for (&id, &rect) in fitted {
                if let Some((_, origin, _)) = view.visible_node_geometry(id) {
                    out.node_visual_overrides
                        .insert(id, position_in_rect(rect, origin));
                    out.node_size_overrides.insert(id, rect.size);
                }
            }
        }
        match &self.mode {
            InteractionMode::BendingEdge(state) => {
                out.bending_edge = Some(EdgeBendPreview {
                    edge: state.edge,
                    route: state.current_route,
                    handle_pos: state.handle_pos,
                });
            }
            InteractionMode::Marquee {
                start_canvas,
                current_canvas,
                ..
            } => {
                out.marquee_contains_mode = self
                    .profile
                    .interaction
                    .marquee_selection_mode
                    .contains(start_canvas.x, current_canvas.x);
                out.marquee_rect = CanvasRect::from_points(*start_canvas, *current_canvas);
            }
            InteractionMode::Lassoing { points, .. } => {
                out.lasso_polygon.clone_from(points);
            }
            InteractionMode::CuttingEdges {
                polyline,
                tip,
                hit_edges,
                hit_branches,
            } => {
                out.cut_polyline.clone_from(polyline);
                out.cut_edges.extend(&tip.edges);
                out.cut_structural_branches.extend(&tip.branches);
                out.cut_edges.extend(hit_edges);
                out.cut_structural_branches.extend(hit_branches);
            }
            InteractionMode::ExternalDragging {
                payload_id,
                drop_preview,
            } => {
                out.drop_preview = *drop_preview;
                out.external_payload_id = drop_preview.map(|_| {
                    let mut id = payload.unwrap_or_default();
                    id.clone_from(payload_id);
                    id
                });
            }
            _ => {}
        }
        if self.is_connecting() {
            out.connection_preview = previous_wire;
            self.refresh_connection_preview(source, view, out);
        }
    }

    /// Reprojects the wire after the engine adds live layout-animation geometry.
    pub fn refresh_connection_preview<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        view: &CanvasView,
        presentation: &mut InteractionPresentation,
    ) {
        let InteractionMode::Connecting {
            from,
            kind,
            reverse_preview,
            current_canvas,
            reconnecting,
            snapped_target,
            ..
        } = &self.mode
        else {
            return;
        };
        let waiting_for_drag = matches!(
            self.mode,
            InteractionMode::Connecting {
                phase: ConnectPhase::Pressed {
                    trigger: ConnectTriggerMode::ClickEmitOrDrag,
                    dragged: false,
                    ..
                },
                ..
            }
        ) || matches!(
            self.mode,
            InteractionMode::Connecting {
                origin_handle_side: None,
                reconnecting: None,
                from,
                phase: ConnectPhase::Pressed {
                    trigger: ConnectTriggerMode::DragOnly,
                    dragged: false,
                    ..
                },
                ..
            } if from.anchor.port_id().is_none()
        );
        let target_ep = snapped_target.as_ref().map(|(ep, _)| *ep);
        let cursor_rect = CanvasRect::new(*current_canvas, CanvasSize::new(1.0, 1.0));
        let target_rect = target_ep
            .and_then(|ep| view.effective_node_rect(ep.node, presentation))
            .unwrap_or(cursor_rect);
        let start_anchor =
            resolve_endpoint_position(source, view, presentation, *from, target_rect);
        let end_anchor = target_ep
            .and_then(|ep| {
                let from_rect = view
                    .effective_node_rect(from.node, presentation)
                    .unwrap_or(cursor_rect);
                resolve_endpoint_position(source, view, presentation, ep, from_rect)
            })
            .or_else(|| {
                start_anchor.map(|anchor| EdgeEndpointPosition {
                    point: *current_canvas,
                    position: anchor.position.opposite(),
                })
            });
        let path = start_anchor
            .zip(end_anchor)
            .filter(|_| !waiting_for_drag)
            .and_then(|(start, end)| {
                let (source, target) = if *reverse_preview {
                    (end, start)
                } else {
                    (start, end)
                };
                presentation
                    .connection_preview
                    .take()
                    .and_then(|preview| preview.path)
                    .and_then(|path| {
                        crate::view::live_path::refill_path(
                            path,
                            EdgeRoute::bezier_with_curvature(0.25),
                            crate::EdgePosition { source, target },
                        )
                    })
                    .or_else(|| bezier_edge_path(source, target, 0.25))
            });
        presentation.connection_preview = Some(ConnectionPreview {
            from: *from,
            from_position: start_anchor,
            reconnecting_edge: reconnecting.map(|(edge, _)| edge),
            target: snapped_target.clone(),
            kind: *kind,
            cursor_canvas: end_anchor.map_or(*current_canvas, |anchor| anchor.point),
            path,
        });
    }

    fn idle_output(&self) -> CanvasEffects {
        CanvasEffects {
            cursor: Some(self.cursor_hint()),
            ..CanvasEffects::default()
        }
    }
}

fn resolve_endpoint_position<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    presentation: &InteractionPresentation,
    ep: ConnectionEndpoint,
    other_rect: CanvasRect,
) -> Option<EdgeEndpointPosition> {
    let rect = view.effective_node_rect(ep.node, presentation)?;
    let port = ep.anchor.port_id();
    let measured = port.and_then(|id| view.port_geometry_for_rect(id, ep.node, rect));
    let side = port
        .and_then(|id| source.port(id))
        .map_or(HandlePosition::Right, |port| port.resolved_side());
    resolve_anchor_position(
        rect,
        ep.anchor,
        other_rect,
        measured.map(|port| port.anchor),
        side,
    )
}

fn edge_effectively_visible(view: &CanvasView, edge: &EdgeFacts<'_>) -> bool {
    view.resolve_effective_edge_endpoints(edge).is_some()
}
#[cfg(test)]
mod stage_two {
    use super::*;
    use crate::*;
    fn sample(x: f32, y: f32) -> PointerSample {
        PointerSample::new(
            ViewPoint::new(x, y),
            PointerButton::Left,
            ModifiersState::default(),
            ViewSize::new(800., 600.),
            1.,
            1,
        )
    }
    fn fixture() -> (Graph, NodeId, NodeId, EdgeId) {
        let mut g: Graph = Graph::new();
        let mut card = |x| {
            g.add_node(
                Node::new("card", CanvasPoint::new(x, 100.), ())
                    .with_fixed_size(CanvasSize::new(100., 60.)),
            )
        };
        let a = card(100.);
        let b = card(500.);
        let id = g.add_edge(Edge::between_nodes(a, b));
        (g, a, b, id)
    }
    #[test]
    fn direction_change_cancels_armed_wire() {
        let (mut g, a, _, _) = fixture();
        let port = g.add_port(Port::new(a, "pin", PortDirection::In));
        let mut view = CanvasView::new();
        view.sync_graph(&g);
        let mut c = CanvasController::default();
        c.begin_programmatic_port_connect(
            &g,
            &view,
            port,
            CanvasPoint::new(100., 130.),
            &g.policy(),
        );
        assert!(c.is_connecting());
        g.ports.get_mut(&port).unwrap().direction = PortDirection::Out;
        view.sync_graph(&g);
        assert!(!c.reconcile_remote_gesture(&g, &mut view, &Default::default(), None, true, false));
    }
    #[test]
    fn overflow_keeps_all_waypoints() {
        let (mut g, a, b, id) = fixture();
        g.edges.get_mut(&id).unwrap().waypoints =
            vec![CanvasPoint::new(1., 3.), CanvasPoint::new(f32::MAX, 1.)];
        let changes = super::drag::shifted_bent_edge_changes(
            &g,
            &[a, b].into_iter().collect(),
            CanvasPoint::new(f32::MAX, 0.),
        );
        assert!(changes.iter().all(|c| !matches!(
            c,
            GraphChange::SetEdgeRoute {
                waypoints: Some(_),
                ..
            }
        )));
    }
    #[test]
    fn rejected_magnetic_reconnect_never_becomes_empty_drop() {
        let (mut g, _, b, id) = fixture();
        let occupied = g.add_port(Port::new(b, "occupied", PortDirection::In));
        g.edges.get_mut(&id).unwrap().target_anchor = EdgeAnchor::Port(occupied);
        let other = g.add_node(
            Node::new("peer", CanvasPoint::new(350., 300.), ())
                .with_fixed_size(CanvasSize::new(100., 60.)),
        );
        let port = g.add_port(Port::new(other, "pin", PortDirection::In));
        let mut view = CanvasView::new();
        view.sync_graph(&g);
        let mut c = CanvasController::default();
        c.profile.connection.port_trigger = ConnectTriggerMode::ClickOrDrag;
        c.profile.connection.empty_wire_drop = EmptyWireDropPolicy::Disconnect;
        c.profile.connection.acquire_radius_px = 24.;
        let press = sample(500., 130.);
        c.on_port_pointer_down(&g, &mut view, occupied, press, &g.policy(), None);
        c.on_pointer_up(
            &g,
            &mut view,
            press,
            &g.policy(),
            None,
            GestureHits::default(),
        );
        assert!(
            matches!(c.mode,InteractionMode::Connecting {reconnecting:Some((edge,EdgeEndpoint::Target)),phase:ConnectPhase::ClickArmed,..} if edge==id)
        );
        let validator = |_: ConnectionEndpoint, to: ConnectionEndpoint, _: EdgeKind| {
            assert_eq!(to.anchor, EdgeAnchor::Port(port));
            Err("blocked".to_owned())
        };
        let fx = c.finish_click_connect_background(
            &g,
            &view,
            sample(334., 330.),
            &g.policy(),
            Some(&validator),
            GestureHits::default(),
        );
        assert!(c.output.batch.is_empty());
        assert!(
            fx.events
                .iter()
                .any(|x| matches!(x, CanvasEvent::MutationRejected(_)))
        );
    }
    #[test]
    fn remote_route_change_invalidates_bend_on_sync_and_release() {
        for reconcile in [true, false] {
            let (mut g, _, _, id) = fixture();
            let initial = EdgeRoute::orthogonal();
            g.edges.get_mut(&id).unwrap().route = initial;
            let mut view = CanvasView::new();
            view.sync_graph(&g);
            let mut c = CanvasController::default();
            let policy = g.policy().with_bendable(true);
            c.on_edge_bend_pointer_down(&g, &mut view, id, sample(350., 130.), &policy);
            let InteractionMode::PendingBend { mut state, .. } = c.mode else {
                panic!()
            };
            state.current_route = initial.with_center(Some(CanvasPoint::new(330., 200.)));
            c.mode = InteractionMode::BendingEdge(state);
            g.edges.get_mut(&id).unwrap().route = EdgeRoute::Straight;
            view.sync_graph(&g);
            if reconcile {
                assert!(!c.reconcile_remote_gesture(
                    &g,
                    &mut view,
                    &Default::default(),
                    None,
                    true,
                    false
                ));
            } else {
                c.on_pointer_up(
                    &g,
                    &mut view,
                    sample(330., 200.),
                    &policy,
                    None,
                    GestureHits::default(),
                );
                assert!(c.output.batch.is_empty());
                assert!(c.is_idle());
            }
        }
    }
}
