use std::collections::{BTreeMap, BTreeSet};

use crate::geometry::{CanvasPoint, CanvasRect, CanvasSize, ViewPoint};
use crate::ids::{EdgeId, NodeId, PortId};
use crate::input::PointerSample;
use crate::model::{EdgeEndpoint, EdgeKind, EdgeRoute, NodeSizing, PortDirection};
use crate::policy::{ConnectionDecision, ConnectionEndpoint, GraphPolicy};
use crate::routing::EdgePath;
use crate::store::{CommitError, GraphSource};
use crate::view::{CanvasView, Selection};
use crate::viewport::ViewportTransform;

use super::{CanvasController, DropPreview, InteractionMode, edge_effectively_visible};

/// Active high-level canvas interaction tool.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ToolMode {
    /// Standard selection, node drag, resize, marquee, and semantic drop.
    #[default]
    Select,
    /// Left-drag pans the viewport; nodes are not accidentally dragged.
    Hand,
    /// Clicking/dragging a node or port immediately starts a connection wire.
    Connect,
    /// Freehand polygon lasso selection.
    Lasso,
    /// Freehand knife stroke slicing through and disconnecting any intersected edges.
    Cut,
    /// Delivers primary pointer strokes to the host while retaining canvas navigation.
    Custom,
    /// Canvas ignores primary pointer gestures (e.g. when ink drawing overlay is active).
    Passthrough,
}

/// Lifecycle phase of a host-owned primary pointer stroke.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum CustomPointerPhase {
    Down,
    Move,
    Up,
    Cancel,
}

/// A sample bound to the document in which the custom stroke started.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct CustomPointerEvent {
    pub phase: CustomPointerPhase,
    pub document: crate::DocumentKey,
    pub view_pos: ViewPoint,
    pub canvas_pos: CanvasPoint,
    pub modifiers: crate::ModifiersState,
}

impl CustomPointerEvent {
    pub const fn new(
        phase: CustomPointerPhase,
        document: crate::DocumentKey,
        view_pos: ViewPoint,
        canvas_pos: CanvasPoint,
        modifiers: crate::ModifiersState,
    ) -> Self {
        Self {
            phase,
            document,
            view_pos,
            canvas_pos,
            modifiers,
        }
    }
}

/// Recommended platform cursor shape derived from current tool, hover, and active gesture.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum CursorHint {
    Text,
    #[default]
    Default,
    Pointer,
    Grab,
    Grabbing,
    Crosshair,
    Move,
    ResizeNs,
    ResizeEw,
    ResizeNesw,
    ResizeNwse,
    NotAllowed,
}

/// Distinguishes user-driven mutations from programmatic host calls so bidirectional observers
/// (such as a PDF reader or outline sidebar) never enter infinite feedback loops.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ChangeOrigin {
    #[default]
    User,
    Programmatic,
    Remote,
}

impl CanvasController {
    pub(crate) fn remote_sync_gesture_nodes(&self, view: &CanvasView) -> Vec<NodeId> {
        match &self.mode {
            InteractionMode::PendingClick { node, .. } => vec![*node],
            InteractionMode::DraggingNodes(drag) => drag.primary_nodes.clone(),
            InteractionMode::PendingResize { state, .. } | InteractionMode::ResizingNode(state) => {
                vec![state.node]
            }
            InteractionMode::PendingGroupResize { .. } => {
                view.selection().nodes.iter().copied().collect()
            }
            InteractionMode::ResizingGroup(state) => state
                .preview
                .nodes
                .keys()
                .copied()
                .filter(|&id| view.is_node_effectively_visible(id))
                .collect(),
            InteractionMode::Connecting { from, .. } => vec![from.node],
            _ => Vec::new(),
        }
    }

    /// Saves the current resize offset if a deleted follower requires rebuilding the group.
    pub(crate) fn group_resize_after_remote<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        view: &CanvasView,
        sample: PointerSample,
    ) -> Option<(ResizeHandle, PointerSample, Option<PointerSample>)> {
        let (state, start_view) = match &self.mode {
            InteractionMode::PendingGroupResize { state, start_view } => (state, Some(*start_view)),
            InteractionMode::ResizingGroup(state) => (state, None),
            _ => return None,
        };
        let lost_follower =
            state.preview.nodes.keys().any(|&node| {
                !view.is_node_effectively_visible(node) && source.node(node).is_none()
            }) || (start_view.is_some()
                && view.selection().nodes.iter().any(|&node| {
                    view.is_container_collapsed(node)
                        && view
                            .container_descendants(node)
                            .into_iter()
                            .any(|id| source.node(id).is_none())
                }));
        if !lost_follower {
            return None;
        }
        let handle = state.preview.handle;
        let mut start = sample;
        if let Some(pos) = start_view {
            start.view_pos = pos;
            return Some((handle, start, None));
        }
        let mut bounds = state
            .preview
            .nodes
            .keys()
            .copied()
            .filter(|&id| view.is_node_effectively_visible(id))
            .filter_map(|id| view.node_rect(source, id));
        let first = bounds.next()?;
        let initial = bounds.try_fold(first, CanvasRect::union)?;
        let current = state.preview.bounds;
        let dx = match handle {
            ResizeHandle::TopLeft | ResizeHandle::Left | ResizeHandle::BottomLeft => {
                current.left() - initial.left()
            }
            ResizeHandle::TopRight | ResizeHandle::Right | ResizeHandle::BottomRight => {
                current.right() - initial.right()
            }
            _ => 0.0,
        };
        let dy = match handle {
            ResizeHandle::TopLeft | ResizeHandle::Top | ResizeHandle::TopRight => {
                current.top() - initial.top()
            }
            ResizeHandle::BottomLeft | ResizeHandle::Bottom | ResizeHandle::BottomRight => {
                current.bottom() - initial.bottom()
            }
            _ => 0.0,
        };
        let zoom = view.viewport().zoom;
        start.view_pos =
            ViewPoint::new(sample.view_pos.x - dx * zoom, sample.view_pos.y - dy * zoom);
        Some((handle, start, Some(sample)))
    }

    pub(crate) fn resume_group_resize_after_remote<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &CanvasView,
        (handle, start, latest): (ResizeHandle, PointerSample, Option<PointerSample>),
    ) {
        self.on_group_resize_down(
            source,
            view,
            &InteractionPresentation::default(),
            handle,
            start,
            &source.policy(),
        );
        if let Some(sample) = latest
            && let Some(canvas) = sample.view_pos.to_canvas_point(view.viewport())
            && let InteractionMode::PendingGroupResize { state, .. } = &mut self.mode
        {
            state.update(source, view, sample, canvas, self.profile.gestures);
            let InteractionMode::PendingGroupResize { state, .. } =
                std::mem::replace(&mut self.mode, InteractionMode::Idle)
            else {
                unreachable!()
            };
            self.mode = InteractionMode::ResizingGroup(state);
            self.track_pointer(sample, view);
        }
    }

    /// Revalidates live gesture references after the view has absorbed a remote receipt.
    pub(crate) fn reconcile_remote_gesture<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &CanvasView,
        newly_folded: &BTreeSet<NodeId>,
        group_targets: &[NodeId],
        dirty_nodes: &[NodeId],
        label: Option<(EdgeId, usize)>,
    ) -> bool {
        let policy = source.policy();
        if policy.is_read_only() && self.mode.mutates_document() {
            return false;
        }
        let visible =
            |id| source.node(id).is_some_and(|n| !n.hidden) && view.is_node_effectively_visible(id);
        let available = |id| visible(id) && !newly_folded.contains(&id);
        let edge_visible = |id| {
            source
                .edge(id)
                .is_some_and(|edge| !edge.hidden && edge_effectively_visible(view, &edge))
        };
        let endpoint_live = |endpoint: ConnectionEndpoint| {
            available(endpoint.node)
                && endpoint.anchor.port_id().is_none_or(|id| {
                    source
                        .port(id)
                        .is_some_and(|port| port.node == endpoint.node)
                })
        };
        let exists = |id| source.node(id).is_some();
        let prune_baseline = |baseline: &mut Selection| {
            baseline.nodes.retain(|id| visible(*id));
            baseline.edges.retain(|id| edge_visible(*id));
            baseline
                .structural_branches
                .retain(|id| view.structural_route(*id).is_some());
        };
        match &mut self.mode {
            InteractionMode::PendingClick {
                node, draggable, ..
            } => {
                available(*node)
                    && (!*draggable
                        || source
                            .node(*node)
                            .is_some_and(|n| policy.node_draggable(&n)))
            }
            InteractionMode::DraggingNodes(drag) => {
                if drag.primary_nodes.iter().any(|&id| {
                    !available(id) || !source.node(id).is_some_and(|n| policy.node_draggable(&n))
                }) {
                    return false;
                }
                drag.carried_followers.retain(|id| {
                    exists(*id)
                        && !visible(*id)
                        && (view.container_ancestors(*id).iter().any(|&owner| {
                            drag.moving_nodes.contains(&owner) && view.is_container_collapsed(owner)
                        }) || (self.profile.gestures.carry_branch_subtree
                            && source.node(*id).is_some_and(|n| !n.hidden)
                            && view
                                .ancestors(*id)
                                .iter()
                                .any(|owner| drag.moving_nodes.contains(owner))))
                });
                drag.moving_nodes.retain(|id| {
                    drag.carried_followers.contains(id)
                        || (available(*id)
                            && source.node(*id).is_some_and(|n| policy.node_draggable(&n)))
                });
                drag.origins.retain_mut(|(id, pos)| {
                    if drag.moving_nodes.contains(id)
                        && let Some(resting) = view.view_resting_pos(*id)
                    {
                        *pos = resting;
                        true
                    } else {
                        false
                    }
                });
                drag.branch_excluded.retain(|id| exists(*id));
                drag.container_overrides.retain(|id, owner| {
                    drag.moving_nodes.contains(id) && owner.is_none_or(visible)
                });
                drag.fitted_containers.retain(|id, _| visible(*id));
                true
            }
            InteractionMode::PendingResize { state, .. } | InteractionMode::ResizingNode(state) => {
                let node = state.node;
                if !available(node) || view.is_container_collapsed(node) {
                    return false;
                }
                let Some(facts) = source.node(node).filter(|n| policy.node_resizable(n)) else {
                    return false;
                };
                if let (Some(rest), Some(rect)) =
                    (view.view_resting_pos(node), view.node_rect(source, node))
                {
                    state.current_pos = rest + (state.current_pos - state.initial_view_anchor);
                    state.initial_view_anchor = rest;
                    state.initial_doc_pos = facts.pos;
                    state.initial_rect = rect;
                    state.initial_sizing = facts.sizing;
                    state.initial_origin = facts.origin;
                }
                state.fitted_containers.retain(|id, _| visible(*id));
                true
            }
            InteractionMode::PendingGroupResize { state, .. }
            | InteractionMode::ResizingGroup(state) => {
                state.preview.nodes.retain(|id, _| exists(*id));
                group_targets.iter().all(|&id| {
                    available(id)
                        && (!dirty_nodes.contains(&id)
                            || source.node(id).is_some_and(|n| {
                                policy.node_draggable(&n) || policy.node_resizable(&n)
                            }))
                })
            }
            InteractionMode::PendingBend { state, .. } | InteractionMode::BendingEdge(state) => {
                edge_visible(state.edge)
                    && source
                        .edge(state.edge)
                        .is_some_and(|edge| policy.edge_bendable(&edge))
            }
            InteractionMode::PendingLabelDrag { .. } | InteractionMode::DraggingEdgeLabel(_) => {
                label.is_some_and(|(id, index)| {
                    edge_visible(id)
                        && source.edge(id).is_some_and(|edge| {
                            policy.edge_label_draggable(&edge) && edge.label_at(index).is_some()
                        })
                })
            }
            InteractionMode::PendingMarquee {
                baseline,
                container,
                ..
            }
            | InteractionMode::PendingLasso {
                baseline,
                container,
                ..
            } => {
                prune_baseline(baseline);
                *container = container.filter(|&id| visible(id));
                true
            }
            InteractionMode::Marquee { baseline, .. }
            | InteractionMode::Lassoing { baseline, .. } => {
                prune_baseline(baseline);
                true
            }
            InteractionMode::CuttingEdges {
                hit_edges,
                hit_branches,
                ..
            } => {
                hit_edges.retain(|&id| {
                    edge_visible(id)
                        && source
                            .edge(id)
                            .is_some_and(|edge| policy.edge_deletable(&edge))
                });
                hit_branches.retain(|&id| visible(id) && view.structural_route(id).is_some());
                true
            }
            InteractionMode::Connecting {
                from,
                from_direction,
                reconnecting,
                snapped_target,
                cycle_cache,
                ..
            } => {
                if let Some((id, endpoint)) = *reconnecting {
                    let Some(edge) = source.edge(id).filter(|edge| {
                        edge_visible(id) && policy.edge_reconnectable(edge, endpoint)
                    }) else {
                        return false;
                    };
                    *from = match endpoint {
                        EdgeEndpoint::Source => {
                            ConnectionEndpoint::new(edge.target, edge.target_anchor)
                        }
                        EdgeEndpoint::Target => {
                            ConnectionEndpoint::new(edge.source, edge.source_anchor)
                        }
                    };
                }
                if !endpoint_live(*from)
                    || source
                        .node(from.node)
                        .is_some_and(|n| remote_node_locked(&policy, &n))
                {
                    return false;
                }
                *from_direction = from
                    .anchor
                    .port_id()
                    .and_then(|id| source.port(id))
                    .map(|port| port.direction);
                *cycle_cache = None;
                if snapped_target
                    .as_ref()
                    .is_some_and(|(endpoint, _)| !endpoint_live(*endpoint))
                {
                    *snapped_target = None;
                }
                true
            }
            _ => true,
        }
    }
}

fn remote_node_locked(policy: &GraphPolicy, facts: &crate::NodeFacts<'_>) -> bool {
    !policy.node_draggable(facts) && !policy.node_resizable(facts)
}

/// A spatial drop validated against the document on which the gesture began.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct DropRequest {
    pub preview: DropPreview,
    pub drag_roots: Vec<NodeId>,
    pub dragging_nodes: Vec<NodeId>,
    pub drag_delta: CanvasPoint,
    pub raw_delta: CanvasPoint,
    pub external_payload_id: Option<String>,
    /// Actual release point, independent of the snapped or routed placement in the intent.
    pub drop_canvas_pos: Option<CanvasPoint>,
    pub drop_view_pos: Option<ViewPoint>,
    pub default_batch: crate::ChangeBatch,
}

impl DropRequest {
    #[must_use]
    pub fn new(
        preview: DropPreview,
        drag_roots: Vec<NodeId>,
        dragging_nodes: Vec<NodeId>,
        drag_delta: CanvasPoint,
        raw_delta: CanvasPoint,
        external_payload_id: Option<String>,
        default_batch: crate::ChangeBatch,
    ) -> Self {
        Self {
            preview,
            drag_roots,
            dragging_nodes,
            drag_delta,
            raw_delta,
            external_payload_id,
            drop_canvas_pos: None,
            drop_view_pos: None,
            default_batch,
        }
    }
}

/// Host-neutral metadata for an item dragged into a canvas.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ExternalDragPayload {
    pub id: String,
    pub title: String,
    pub body: Option<String>,
    pub source_ref: Option<String>,
    pub kind: Option<String>,
}

impl ExternalDragPayload {
    #[must_use]
    pub fn new(id: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            body: None,
            source_ref: None,
            kind: None,
        }
    }

    #[must_use]
    pub fn with_body(mut self, body: impl Into<String>) -> Self {
        self.body = Some(body.into());
        self
    }

    #[must_use]
    pub fn with_source_ref(mut self, source_ref: impl Into<String>) -> Self {
        self.source_ref = Some(source_ref.into());
        self
    }

    #[must_use]
    pub fn with_kind(mut self, kind: impl Into<String>) -> Self {
        self.kind = Some(kind.into());
        self
    }
}

/// Only Unhandled permits default processing or external host fallback.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
#[allow(clippy::large_enum_variant, reason = "keep receipts allocation-free")]
pub enum DropCommitOutcome {
    Unhandled,
    Committed {
        receipt: crate::ChangeReceipt,
        semantic_completed: bool,
    },
    Noop,
    Rejected(CommitError),
}

impl DropCommitOutcome {
    /// Converts a host batch result, reporting semantic completion only for an applied edit.
    #[must_use]
    pub fn from_apply(outcome: crate::ApplyOutcome, semantic_completed: bool) -> Self {
        match outcome {
            crate::ApplyOutcome::Applied(receipt) => Self::Committed {
                receipt,
                semantic_completed,
            },
            crate::ApplyOutcome::Noop => Self::Noop,
            crate::ApplyOutcome::Rejected(error) => Self::Rejected(error),
        }
    }
}

/// Structured lifecycle and semantic events emitted in [`crate::CanvasEffects`].
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum CanvasEvent {
    ShortcutRequested(crate::HostShortcut),
    CustomPointer(CustomPointerEvent),
    EdgeLabelClicked {
        edge: EdgeId,
        label_index: usize,
        view_pos: ViewPoint,
    },
    EdgeLabelDoubleClicked {
        edge: EdgeId,
        label_index: usize,
        view_pos: ViewPoint,
    },
    /// A measured label or a host part with identity beyond the coarse hit target.
    PartClicked {
        part: crate::CanvasPart,
        canvas_pos: CanvasPoint,
        modifiers: crate::ModifiersState,
    },
    PartDoubleClicked {
        part: crate::CanvasPart,
        canvas_pos: CanvasPoint,
        modifiers: crate::ModifiersState,
    },
    NodeAdornmentClicked {
        node: NodeId,
        slot: u32,
    },
    SelectionChanged {
        selection: Selection,
        origin: ChangeOrigin,
    },
    ViewportChanged {
        viewport: ViewportTransform,
        origin: ChangeOrigin,
    },
    HoverChanged {
        node: Option<NodeId>,
        structural_branch: Option<NodeId>,
        edge: Option<EdgeId>,
        port: Option<PortId>,
    },
    NodeClicked {
        node: NodeId,
        view_pos: ViewPoint,
    },
    NodeDoubleClicked {
        node: NodeId,
        view_pos: ViewPoint,
    },
    EditRequested(NodeId),
    /// The selected nodes were copied to the document clipboard.
    ClipboardCopied,
    /// The nodes and edges inserted by a clipboard paste or duplicate command.
    ClipboardPasted {
        nodes: Vec<NodeId>,
        edges: Vec<EdgeId>,
    },
    EdgeClicked {
        edge: EdgeId,
        view_pos: ViewPoint,
    },
    EdgeDoubleClicked {
        edge: EdgeId,
        view_pos: ViewPoint,
    },
    CanvasDoubleClicked {
        canvas_pos: CanvasPoint,
        view_pos: ViewPoint,
    },
    DropRequested {
        drag_delta: CanvasPoint,
        raw_delta: CanvasPoint,
        preview: DropPreview,
        /// Explicitly dragged root nodes (empty for external drags).
        drag_roots: Vec<NodeId>,
        /// All nodes translated by the drag, including carried branch descendants and carried
        /// container members (empty for external drags).
        dragging_nodes: Vec<NodeId>,
        external_payload_id: Option<String>,
    },
    DropCommitted {
        preview: DropPreview,
        /// Explicitly dragged root nodes (empty for external drags).
        drag_roots: Vec<NodeId>,
        /// All nodes translated by the drag, including carried branch descendants and carried
        /// container members (empty for external drags).
        dragging_nodes: Vec<NodeId>,
        external_payload_id: Option<String>,
    },
    BranchesDetached {
        nodes: Vec<NodeId>,
    },
    WireDropped(WireDrop),
    ContextMenuRequested(crate::input::ContextMenuRequest),
    MutationRejected(CommitError),
    FocusRootChanged {
        root: Option<NodeId>,
        origin: ChangeOrigin,
    },
    NodeFoldToggled {
        node: NodeId,
        collapsed: bool,
        view_local: bool,
    },
    ContainerFoldChanged {
        node: NodeId,
        collapsed: bool,
    },
    /// One or more edges were sliced and disconnected via the Knife / Cut gesture.
    EdgesCut {
        edges: Vec<EdgeId>,
    },
    /// Emitted once on the tick where [`crate::LayoutAnimator`] finishes all in-flight node
    /// position and container size transitions.
    LayoutAnimationSettled,
}

/// Interactive resize handle corner or edge on a selected resizable node (full 8-way).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ResizeHandle {
    TopLeft,
    Top,
    TopRight,
    Right,
    BottomRight,
    Bottom,
    BottomLeft,
    Left,
}

impl ResizeHandle {
    #[must_use]
    pub const fn moves_horizontal(self) -> bool {
        matches!(
            self,
            Self::TopLeft
                | Self::Left
                | Self::BottomLeft
                | Self::TopRight
                | Self::Right
                | Self::BottomRight
        )
    }

    #[must_use]
    pub const fn moves_vertical(self) -> bool {
        matches!(
            self,
            Self::TopLeft
                | Self::Top
                | Self::TopRight
                | Self::BottomLeft
                | Self::Bottom
                | Self::BottomRight
        )
    }

    #[must_use]
    pub const fn cursor_hint(self) -> CursorHint {
        match self {
            Self::Top | Self::Bottom => CursorHint::ResizeNs,
            Self::Left | Self::Right => CursorHint::ResizeEw,
            Self::TopLeft | Self::BottomRight => CursorHint::ResizeNwse,
            Self::TopRight | Self::BottomLeft => CursorHint::ResizeNesw,
        }
    }
}

/// Live preview geometry for an actively resized node.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct NodeResizePreview {
    pub node: NodeId,
    pub rect: CanvasRect,
    pub pos: CanvasPoint,
    pub sizing: NodeSizing,
}

impl NodeResizePreview {
    /// Creates a resize preview for standalone canvas rendering.
    #[must_use]
    pub const fn new(node: NodeId, rect: CanvasRect, pos: CanvasPoint, sizing: NodeSizing) -> Self {
        Self {
            node,
            rect,
            pos,
            sizing,
        }
    }

    #[must_use]
    pub const fn size(&self) -> CanvasSize {
        self.rect.size
    }
}

/// Live preview state for an actively dragged orthogonal or smooth-step edge midpoint bend handle.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct EdgeBendPreview {
    pub edge: EdgeId,
    pub route: EdgeRoute,
    pub handle_pos: CanvasPoint,
}

/// Action initiated when pressing on empty canvas background.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum CanvasPressAction {
    /// Start box/marquee selection (or click to clear selection).
    SelectOrMarquee,
    /// Start panning the viewport.
    Pan,
    /// Start freehand polygon lasso selection.
    Lasso,
    /// Start a freehand edge-cutting knife stroke.
    CutEdges,
}

/// Keymap-agnostic semantic keyboard action forwarded by the UI adapter when no text editor owns
/// focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum CanvasKeyAction {
    Escape,
    DeleteSelection,
    EditSelection,
    SelectAll,
    Nudge {
        dx: i8,
        dy: i8,
        fast: bool,
    },
    NavigateParent,
    NavigateFirstChild,
    NavigatePrevSibling,
    NavigateNextSibling,
    NavigateBack,
    NavigateForward,
    /// Cycles focus to the next (or previous when `reverse = true`) selectable node on the canvas.
    FocusNext {
        reverse: bool,
    },
    ToggleCollapse,
    FocusSubtree,
    ExitFocus,
    NavigateSpatial {
        dx: i8,
        dy: i8,
    },
    NavigateUpstream,
    NavigateDownstream,
    CycleLineagePeer {
        reverse: bool,
    },
}

/// Alignment guide axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum AlignmentAxis {
    Vertical,
    Horizontal,
}

/// Active alignment guide line in canvas coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct AlignmentGuide {
    pub axis: AlignmentAxis,
    pub coordinate: f32,
}

/// Two equal gaps along the same canvas axis.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct SpacingGuide {
    pub axis: AlignmentAxis,
    pub span_a: (CanvasPoint, CanvasPoint),
    pub span_b: (CanvasPoint, CanvasPoint),
    pub gap: f32,
}

impl SpacingGuide {
    pub const fn new(
        axis: AlignmentAxis,
        span_a: (CanvasPoint, CanvasPoint),
        span_b: (CanvasPoint, CanvasPoint),
        gap: f32,
    ) -> Self {
        Self {
            axis,
            span_a,
            span_b,
            gap,
        }
    }
}

/// Live rectangles and outer guides for a selection resize.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct GroupResizePreview {
    pub handle: ResizeHandle,
    pub bounds: CanvasRect,
    pub nodes: BTreeMap<NodeId, CanvasRect>,
    pub guides: Vec<AlignmentGuide>,
}

impl GroupResizePreview {
    pub fn new(
        handle: ResizeHandle,
        bounds: CanvasRect,
        nodes: BTreeMap<NodeId, CanvasRect>,
        guides: Vec<AlignmentGuide>,
    ) -> Self {
        Self {
            handle,
            bounds,
            nodes,
            guides,
        }
    }
}

/// Context emitted when the user drops an active wire onto empty canvas space
/// (useful for Dify/Shader Graph "create node from wire" or mindmap quick-branch popups).
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct WireDrop {
    pub from: ConnectionEndpoint,
    pub from_direction: Option<PortDirection>,
    pub kind: EdgeKind,
    pub canvas_pos: CanvasPoint,
    pub view_pos: ViewPoint,
}

/// Live preview state of an active connection/reconnection wire.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct ConnectionPreview {
    pub from: ConnectionEndpoint,
    pub(crate) from_position: Option<crate::EdgeEndpointPosition>,
    pub reconnecting_edge: Option<EdgeId>,
    pub target: Option<(ConnectionEndpoint, ConnectionDecision)>,
    pub kind: EdgeKind,
    pub cursor_canvas: CanvasPoint,
    pub path: Option<EdgePath>,
}

/// Presented placement of a label while its primary pointer is captured.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct EdgeLabelDragPreview {
    pub edge: EdgeId,
    pub label_index: usize,
    pub placement: crate::EdgeLabelPlacement,
    pub canvas_pos: CanvasPoint,
}

impl EdgeLabelDragPreview {
    pub const fn new(
        edge: EdgeId,
        label_index: usize,
        placement: crate::EdgeLabelPlacement,
        canvas_pos: CanvasPoint,
    ) -> Self {
        Self {
            edge,
            label_index,
            placement,
            canvas_pos,
        }
    }
}

/// Renderable overlay facts projected from the active interaction and animation state.
#[derive(Debug, Default, Clone, PartialEq)]
#[non_exhaustive]
pub struct InteractionPresentation {
    pub(crate) gesture_active: bool,
    /// Explicitly dragged root nodes (excludes visually carried branch descendants, carried
    /// container members, and non-draggable locked nodes).
    pub drag_roots: BTreeSet<NodeId>,
    /// All nodes currently translated by the drag (roots plus carried subtrees and container
    /// members, excluding containers expanding in place).
    pub dragging_nodes: BTreeSet<NodeId>,
    pub drag_delta: CanvasPoint,
    pub resizing_node: Option<NodeResizePreview>,
    pub group_resize: Option<GroupResizePreview>,
    pub bending_edge: Option<EdgeBendPreview>,
    pub dragging_edge_label: Option<EdgeLabelDragPreview>,
    pub alignment_guides: Vec<AlignmentGuide>,
    pub spacing_guides: Vec<SpacingGuide>,
    pub marquee_rect: Option<CanvasRect>,
    pub lasso_polygon: Vec<CanvasPoint>,
    /// Active knife polyline in canvas coordinates during [`ToolMode::Cut`] or Ctrl+Right-Drag cut.
    pub cut_polyline: Vec<CanvasPoint>,
    /// Edges currently intersected by `cut_polyline` that will disconnect on pointer release.
    pub cut_edges: BTreeSet<EdgeId>,
    pub cut_structural_branches: BTreeSet<NodeId>,
    /// The child stays attached while its parent endpoint follows the pointer.
    pub branch_reconnect: Option<(NodeId, CanvasPoint)>,
    pub connection_preview: Option<ConnectionPreview>,
    pub drop_preview: Option<DropPreview>,
    /// Identifier of the active external drag payload while hovering over the canvas.
    pub external_payload_id: Option<String>,
    pub hovered_target: crate::HitTarget,
    pub hovered_part: Option<crate::CanvasPart>,
    pub hovered_node: Option<NodeId>,
    pub hovered_edge: Option<EdgeId>,
    pub hovered_structural_branch: Option<NodeId>,
    pub hovered_port: Option<PortId>,
    /// Active hovered `(node, slot)` when the pointer rests over a published foreground adornment.
    pub hovered_adornment: Option<(NodeId, u32)>,
    /// Latest finite view-local pointer position while hovering the canvas (cleared on pointer leave).
    pub pointer_view_pos: Option<ViewPoint>,
    pub node_visual_overrides: BTreeMap<NodeId, CanvasPoint>,
    /// Active interpolated visual sizes (e.g. smooth container frame reflow transitions).
    pub node_size_overrides: BTreeMap<NodeId, CanvasSize>,
    pub(crate) folding_containers: BTreeSet<NodeId>,
    /// `true` while the camera is actively panning, minimap-dragging, edge auto-panning, or
    /// running a [`crate::ViewportAnimator`] transition.
    pub is_viewport_moving: bool,
    pub viewport_motion_kind: crate::ViewportMotionKind,
    pub(crate) settled_zoom: f32,
    pub(crate) zoom_scale_ratio: f32,
    /// `true` while [`crate::LayoutAnimator`] is interpolating node positions or container sizes.
    pub is_layout_animating: bool,
    pub cursor: CursorHint,
}

impl super::DropIntent {
    /// Use the pointer fallback for intents that only identify a topology change.
    #[must_use]
    pub const fn canvas_position(self, fallback: CanvasPoint) -> CanvasPoint {
        match self {
            Self::Canvas { pos } | Self::DetachBranch { pos } => pos,
            Self::SpliceEdge { canvas_pos, .. } => canvas_pos,
            Self::AttachToEdge { position, .. } => position,
            Self::InsideContainer { .. }
            | Self::AsChild { .. }
            | Self::InsertSibling { .. }
            | Self::MergeInto { .. } => fallback,
        }
    }
}

impl InteractionPresentation {
    #[must_use]
    pub const fn viewport_motion_kind(&self) -> crate::ViewportMotionKind {
        self.viewport_motion_kind
    }

    #[must_use]
    pub const fn is_zooming(&self) -> bool {
        matches!(
            self.viewport_motion_kind,
            crate::ViewportMotionKind::Zooming
        )
    }

    #[must_use]
    pub const fn is_panning(&self) -> bool {
        matches!(
            self.viewport_motion_kind,
            crate::ViewportMotionKind::Panning
        )
    }

    #[must_use]
    pub fn settled_zoom(&self) -> f32 {
        if self.settled_zoom.is_finite() && self.settled_zoom > 0.0 {
            self.settled_zoom
        } else {
            1.0
        }
    }

    #[must_use]
    pub fn zoom_scale_ratio(&self) -> f32 {
        if self.zoom_scale_ratio.is_finite() && self.zoom_scale_ratio > 0.0 {
            self.zoom_scale_ratio
        } else {
            1.0
        }
    }

    #[must_use]
    pub fn is_edge_marked_for_cut(&self, edge: crate::ViewEdgeId) -> bool {
        match edge {
            crate::ViewEdgeId::Authored(id) => self.cut_edges.contains(&id),
            crate::ViewEdgeId::Structural(child) => self.cut_structural_branches.contains(&child),
        }
    }

    #[must_use]
    pub fn is_edge_splice_target(&self, edge: crate::ViewEdgeId) -> bool {
        matches!(self.drop_preview.map(|p| p.intent), Some(super::DropIntent::SpliceEdge { edge: id, .. })
            if edge == crate::ViewEdgeId::Authored(id))
    }

    /// The authored relation and optional measured label receiving the drop.
    #[must_use]
    pub fn edge_attach_target(&self) -> Option<(EdgeId, Option<usize>)> {
        match self.drop_preview?.intent {
            super::DropIntent::AttachToEdge {
                edge, label_slot, ..
            } => Some((edge, label_slot)),
            _ => None,
        }
    }

    #[must_use]
    pub fn is_edge_attach_target(&self, edge: crate::ViewEdgeId) -> bool {
        self.edge_attach_target()
            .is_some_and(|(id, _)| edge == crate::ViewEdgeId::Authored(id))
    }

    /// Returns the hovered foreground adornment slot for `node`, if any.
    #[must_use]
    pub fn hovered_adornment_slot(&self, node: NodeId) -> Option<u32> {
        match self.hovered_adornment {
            Some((id, slot)) if id == node => Some(slot),
            _ => None,
        }
    }

    /// Whether a pointer gesture owns the canvas, including panning and pending drags.
    #[must_use]
    pub fn has_active_gesture(&self) -> bool {
        self.gesture_active
            || !self.drag_roots.is_empty()
            || !self.dragging_nodes.is_empty()
            || self.resizing_node.is_some()
            || self.group_resize.is_some()
            || self.bending_edge.is_some()
            || self.dragging_edge_label.is_some()
            || self.marquee_rect.is_some()
            || !self.lasso_polygon.is_empty()
            || !self.cut_polyline.is_empty()
            || self.connection_preview.is_some()
            || self.drop_preview.is_some()
            || self.external_payload_id.is_some()
    }
}
