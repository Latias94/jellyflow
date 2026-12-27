mod arrange;
pub(crate) use arrange::{container_is_growable, effective_min_len};
mod clipboard;
mod delta;
pub use delta::ContentDelta;
pub use ops::resolve_edge_route_update;
mod history;
mod ops;
mod source;
mod splice;
mod stamp;
mod transaction;
mod z_order;

pub use arrange::{
    AlignAxis, ContainerPadding, DistributeAxis, GroupContainerPlan, MatchSizeAxis,
    MatchSizeTarget, UngroupContainerPlan, container_padding_all, container_padding_ltrb,
    container_padding_trbl, plan_align_nodes, plan_distribute_nodes, plan_group_into_container,
    plan_match_size, plan_ungroup_container, plan_ungroup_container_details,
};
pub use clipboard::{GraphFragment, PasteReceipt};
pub use history::UndoOutcome;
pub use splice::{
    ResolvedSpliceAnchors, SpliceAnchorPolicy, SpliceExpectation, build_splice_changes,
    commit_resolved_splice_drop, commit_splice_drop, resolve_splice_anchors, resolve_splice_ports,
    verify_splice_commit,
};
pub use stamp::{DocumentStamp, RevisionDelta};
pub use z_order::{bring_nodes_to_front_changes, send_nodes_to_back_changes};

use std::borrow::Cow;
use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

use crate::geometry::CanvasPoint;
use crate::ids::{EdgeId, GraphId, NodeId, PortId};
use crate::model::{
    BranchConnectorStyle, BranchLayoutMode, BranchSide, BranchSummary, Edge, EdgeAnchor,
    EdgeEndpoint, EdgeKind, EdgeLabelPlacement, EdgeMarkerKind, EdgeReconnectable, EdgeRoute,
    Graph, GraphValidationError, HandlePosition, Node, NodeExtent, NodeSizing, Port, PortCapacity,
    PortDirection,
};
use crate::policy::{
    ConnectionDecision, ConnectionEndpoint, ConnectionRejection, ConnectionValidator, GraphPolicy,
    evaluate_connection,
};

use self::history::{RevisionBump, UndoEntry, UndoOp};
use self::source::GraphIndex;

/// Split monotonic revision counters separating structural topology, spatial geometry, and payload
/// content edits.
///
/// Content-only edits (such as typing text inside a note card) increment only `content`, allowing
/// [`crate::CanvasView::sync_graph`] to skip spatial/routing resyncs in `O(1)`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct GraphRevisions {
    pub topology: u64,
    pub geometry: u64,
    pub content: u64,
}

/// Net document changes for incremental view synchronization via [`crate::CanvasView::sync_delta`].
///
/// Dirty IDs refer to surviving records whose facts changed. Added, removed, and dirty lists are
/// disjoint for each record type. A node change can invalidate incident routes even when their edge
/// records do not appear in `dirty_edges`.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct GraphDelta {
    pub added_nodes: Vec<NodeId>,
    pub dirty_nodes: Vec<NodeId>,
    pub removed_nodes: Vec<NodeId>,
    pub added_edges: Vec<EdgeId>,
    pub dirty_edges: Vec<EdgeId>,
    pub removed_edges: Vec<EdgeId>,
    /// Whether node membership, branch order, fold state, or container ownership changed.
    pub hierarchy_changed: bool,
    /// Whether surviving records changed spatial geometry or paint order.
    pub geometry_changed: bool,
    /// Port membership, ownership or definitions changed.
    pub ports_changed: bool,
}

/// Read-only projection of one node for renderer-neutral view, layout, and interaction queries.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct NodeFacts<'a> {
    pub id: NodeId,
    pub kind: Cow<'a, str>,
    pub pos: CanvasPoint,
    pub sizing: NodeSizing,
    pub origin: (f32, f32),
    pub branch_parent: Option<NodeId>,
    pub branch_connector: Option<BranchConnectorStyle>,
    pub branch_summary: Option<&'a BranchSummary>,
    pub sibling_order: i64,
    pub branch_side: BranchSide,
    pub branch_offset: CanvasPoint,
    pub branch_layout: Option<BranchLayoutMode>,
    pub branch_side_locked: bool,
    pub collapsed: bool,
    pub container_collapsed: bool,
    pub container: Option<NodeId>,
    pub extent: NodeExtent,
    pub expand_container: bool,
    pub is_container: bool,
    pub hidden: bool,
    pub muted: bool,
    pub locked: bool,
    pub draggable: Option<bool>,
    pub selectable: Option<bool>,
    pub deletable: Option<bool>,
    pub resizable: Option<bool>,
    pub connect_handle_sides: Option<crate::SideMask>,
    pub z_index: i32,
}

/// Read-only projection of one optional port.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct PortFacts<'a> {
    pub id: PortId,
    pub node: NodeId,
    pub key: Cow<'a, str>,
    pub direction: PortDirection,
    pub capacity: PortCapacity,
    pub side: Option<HandlePosition>,
    pub fallback_ratio: Option<f32>,
}

/// Read-only projection of one edge.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct EdgeFacts<'a> {
    pub id: EdgeId,
    pub source: NodeId,
    pub target: NodeId,
    pub source_anchor: EdgeAnchor,
    pub target_anchor: EdgeAnchor,
    pub kind: EdgeKind,
    pub route: EdgeRoute,
    pub waypoints: Cow<'a, [CanvasPoint]>,
    pub source_marker: EdgeMarkerKind,
    pub target_marker: EdgeMarkerKind,
    pub label: Option<Cow<'a, str>>,
    pub label_placement: EdgeLabelPlacement,
    pub extra_labels: Cow<'a, [crate::EdgeLabel]>,
    pub hidden: bool,
    pub selectable: Option<bool>,
    pub deletable: Option<bool>,
    pub reconnectable: Option<EdgeReconnectable>,
    pub bendable: Option<bool>,
    pub interaction_width: Option<f32>,
    pub z_index: Option<i32>,
}

/// Which traversal methods can avoid scanning the full graph.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GraphIndexCapabilities {
    pub node_edges: bool,
    pub node_ports: bool,
    pub port_edges: bool,
    pub branch_children: bool,
    pub branch_summaries: bool,
    pub container_children: bool,
}

impl GraphIndexCapabilities {
    pub const NONE: Self = Self {
        node_edges: false,
        node_ports: false,
        port_edges: false,
        branch_children: false,
        branch_summaries: false,
        container_children: false,
    };
    pub const ALL: Self = Self {
        node_edges: true,
        node_ports: true,
        port_edges: true,
        branch_children: true,
        branch_summaries: true,
        container_children: true,
    };
}

/// Indexed view of the tentative graph. Its revisions are deliberately unavailable.
pub struct TransactionSource<'a, N, E, P> {
    store: &'a GraphStore<N, E, P>,
}

/// Dyn-compatible read-only graph source implemented by [`GraphStore`], [`Graph`], or any external
/// controlled application domain (SQLite, CRDT, application entity).
///
/// Port methods default to empty so mindmap/whiteboard hosts without ports need zero boilerplate.
pub trait GraphSource {
    fn index_capabilities(&self) -> GraphIndexCapabilities {
        GraphIndexCapabilities::NONE
    }

    /// Stable document identifier preventing stale view caches when swapping documents with
    /// matching revision counters.
    fn source_id(&self) -> GraphId;
    /// Process-local identity of this loading of the document, if tracked.
    fn instance_id(&self) -> Option<u64> {
        None
    }

    fn document_key(&self) -> crate::DocumentKey {
        crate::DocumentKey::new(self.source_id(), self.instance_id())
    }

    /// Optional split revision counters enabling `O(1)` no-op syncs and content-only fast paths.
    fn revisions(&self) -> Option<GraphRevisions>;

    /// Document policy shared by scene planning, interaction, and command validation.
    fn policy(&self) -> GraphPolicy {
        GraphPolicy::default()
    }

    /// Optional domain checks for stationary wire previews on read-only camera ticks.
    /// An explicit validator supplied to the engine takes precedence.
    fn validate_connection_preview(
        &self,
        _from: ConnectionEndpoint,
        _to: ConnectionEndpoint,
        _kind: EdgeKind,
    ) -> Result<(), String> {
        Ok(())
    }

    /// Exact number of nodes when available in constant time without traversal.
    fn exact_node_count(&self) -> Option<usize> {
        None
    }

    /// Exact number of edges when available in constant time without traversal.
    fn exact_edge_count(&self) -> Option<usize> {
        None
    }

    fn node_count(&self) -> usize {
        let mut count = 0;
        self.for_each_node(&mut |_| count += 1);
        count
    }

    fn edge_count(&self) -> usize {
        let mut count = 0;
        self.for_each_edge(&mut |_| count += 1);
        count
    }

    /// Visit every port once, including disconnected ports.
    /// Visits every port in the graph. Flat-table and indexed sources override this in `O(P)`;
    /// the default falls back to visiting each node's ports.
    fn for_each_port(&self, f: &mut dyn FnMut(PortFacts<'_>)) {
        self.for_each_node(&mut |node| self.for_each_node_port(node.id, f));
    }

    fn node(&self, id: NodeId) -> Option<NodeFacts<'_>>;
    fn for_each_node(&self, f: &mut dyn FnMut(NodeFacts<'_>));

    /// Stops calling the visitor on its first break. The default may finish scanning
    /// the underlying collection. Indexed sources can stop the scan immediately.
    fn try_for_each_node(
        &self,
        visit: &mut dyn FnMut(NodeFacts<'_>) -> std::ops::ControlFlow<()>,
    ) -> std::ops::ControlFlow<()> {
        let mut result = std::ops::ControlFlow::Continue(());
        self.for_each_node(&mut |facts| {
            if result.is_continue() {
                result = visit(facts);
            }
        });
        result
    }
    fn edge(&self, id: EdgeId) -> Option<EdgeFacts<'_>>;
    fn for_each_edge(&self, f: &mut dyn FnMut(EdgeFacts<'_>));

    /// Stops calling the visitor on its first break. The default may finish scanning
    /// the underlying collection. Indexed sources can stop the scan immediately.
    fn try_for_each_edge(
        &self,
        visit: &mut dyn FnMut(EdgeFacts<'_>) -> std::ops::ControlFlow<()>,
    ) -> std::ops::ControlFlow<()> {
        let mut result = std::ops::ControlFlow::Continue(());
        self.for_each_edge(&mut |facts| {
            if result.is_continue() {
                result = visit(facts);
            }
        });
        result
    }

    /// Optional port lookup (default: no ports).
    fn port(&self, _id: PortId) -> Option<PortFacts<'_>> {
        None
    }

    /// Visits all ports owned by `node` (default: none).
    fn for_each_node_port(&self, _node: NodeId, _f: &mut dyn FnMut(PortFacts<'_>)) {}

    /// Visits the owner's ports, falling back to a flat table when no index is available.
    fn visit_node_ports(&self, node: NodeId, f: &mut dyn FnMut(PortFacts<'_>)) {
        if self.index_capabilities().node_ports {
            self.for_each_node_port(node, f);
        } else {
            self.for_each_port(&mut |port| {
                if port.node == node {
                    f(port);
                }
            });
        }
    }

    /// Visits all edge IDs anchored to `port`. Indexed stores override this in `O(degree)`.
    fn for_each_port_edge(&self, port: PortId, f: &mut dyn FnMut(EdgeId)) {
        let target = EdgeAnchor::Port(port);
        self.for_each_edge(&mut |edge| {
            if edge.source_anchor == target || edge.target_anchor == target {
                f(edge.id);
            }
        });
    }

    /// Visits all edge IDs incident to `node`. Indexed stores override this in `O(degree)`.
    fn for_each_node_edge(&self, node: NodeId, f: &mut dyn FnMut(EdgeId)) {
        self.for_each_edge(&mut |edge| {
            if edge.source == node || edge.target == node {
                f(edge.id);
            }
        });
    }

    /// Visits ordered branch children of `parent` (`None` visits top-level branch roots), sorted by
    /// `(sibling_order, node_id)`. Indexed stores override this in `O(children)`.
    fn for_each_branch_child(&self, parent: Option<NodeId>, f: &mut dyn FnMut(NodeId)) {
        let mut children = Vec::new();
        self.for_each_node(&mut |node| {
            if node.branch_parent == parent && node.branch_summary.is_none() {
                children.push((node.sibling_order, node.id));
            }
        });
        children.sort_unstable();
        for (_, id) in children {
            f(id);
        }
    }

    fn for_each_branch_summary_child(&self, key: NodeId, f: &mut dyn FnMut(NodeId)) {
        self.for_each_node(&mut |node| {
            if node.branch_summary.is_some_and(|s| s.parent == key) {
                f(node.id);
            }
        });
    }

    fn for_each_summary_for_target(&self, key: NodeId, f: &mut dyn FnMut(NodeId)) {
        self.for_each_node(&mut |node| {
            if node
                .branch_summary
                .is_some_and(|s| s.targets.contains(&key))
            {
                f(node.id);
            }
        });
    }

    /// Visits direct container children owned by `container`. Indexed stores override in `O(children)`.
    fn for_each_container_child(&self, container: NodeId, f: &mut dyn FnMut(NodeId)) {
        self.for_each_node(&mut |node| {
            if node.container == Some(container) {
                f(node.id);
            }
        });
    }

    /// Returns whether `port` currently has at least one incident edge.
    fn is_port_connected(&self, port: PortId) -> bool {
        let mut connected = false;
        self.for_each_port_edge(port, &mut |_| connected = true);
        connected
    }
}

/// Plain serializable graph mutation emitted by canvas interactions or layout passes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum GraphChange {
    MoveNodes(Vec<(NodeId, CanvasPoint)>),
    SetNodesZIndex(Vec<(NodeId, i32)>),
    ResizeNode {
        node: NodeId,
        sizing: NodeSizing,
    },
    ReparentBranch {
        node: NodeId,
        parent: Option<NodeId>,
        sibling_order: i64,
        side: Option<BranchSide>,
    },
    ReorderSiblings {
        parent: Option<NodeId>,
        ordered_nodes: Vec<NodeId>,
    },
    SetContainer {
        node: NodeId,
        container: Option<NodeId>,
    },
    SetBranchOffset {
        node: NodeId,
        offset: CanvasPoint,
    },
    SetBranchSummary {
        node: NodeId,
        summary: Option<BranchSummary>,
    },
    SetBranchConnector {
        node: NodeId,
        connector: Option<BranchConnectorStyle>,
    },
    SetBranchLayout {
        node: NodeId,
        layout: Option<BranchLayoutMode>,
    },
    SetBranchSideLocked {
        node: NodeId,
        locked: bool,
    },
    SetCollapsed {
        node: NodeId,
        collapsed: bool,
    },
    SetContainerCollapsed {
        node: NodeId,
        collapsed: bool,
    },
    SetNodesMuted {
        nodes: Vec<NodeId>,
        muted: bool,
    },
    SetNodeConnectHandleSides {
        node: NodeId,
        sides: Option<crate::SideMask>,
    },
    SetNodesLocked {
        nodes: Vec<NodeId>,
        locked: bool,
    },
    Connect {
        source: NodeId,
        source_anchor: EdgeAnchor,
        target: NodeId,
        target_anchor: EdgeAnchor,
        kind: EdgeKind,
    },
    Reconnect {
        edge: EdgeId,
        endpoint: EdgeEndpoint,
        node: NodeId,
        anchor: EdgeAnchor,
    },
    Disconnect(EdgeId),
    /// Atomically splices an existing `node` onto `edge` (`A -> B` becomes `A -> node -> B`).
    SpliceNodeOntoEdge {
        edge: EdgeId,
        node: NodeId,
        in_anchor: EdgeAnchor,
        out_anchor: EdgeAnchor,
        /// Allows replacement of occupied single-capacity connections when the policy permits it.
        #[serde(default)]
        allow_replace_existing: bool,
    },
    /// Atomically dissolves `node` (`A -> node -> B` becomes `A -> B`, promoting branch children
    /// and container members to the dissolved node's parent/container).
    DissolveNode {
        node: NodeId,
    },
    SetEdgeExtraLabels {
        edge: EdgeId,
        labels: Vec<crate::EdgeLabel>,
    },
    /// Translate absolute extra anchors using the current document at commit time.
    TranslateEdgeExtraLabels {
        edge: EdgeId,
        delta: CanvasPoint,
    },
    SetEdgeLabelPlacement {
        edge: EdgeId,
        placement: EdgeLabelPlacement,
    },
    SetEdgeRoute {
        edge: EdgeId,
        route: EdgeRoute,
        waypoints: Option<Vec<CanvasPoint>>,
    },
    Delete {
        nodes: Vec<NodeId>,
        edges: Vec<EdgeId>,
    },
    /// Delete one frame and promote its direct members, rejecting a denied deletion.
    UngroupContainer {
        container: NodeId,
    },
}

/// Version-stamped batch of [`GraphChange`] items emitted by an interactive gesture.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ChangeBatch {
    /// Document on which the command was based, when known.
    pub source_id: Option<GraphId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    /// Runtime precondition for commands queued against a particular store loading.
    pub expected_instance_id: Option<u64>,
    /// Topology revision the command depends on, when known.
    #[serde(alias = "base_topology_rev")]
    pub expected_topology_rev: Option<u64>,
    /// Geometry revision the command depends on, when known.
    pub expected_geometry_rev: Option<u64>,
    /// Optional optimistic guard for edits that rely on existing text or payloads.
    /// Omit on independent geometry-only changes; a mismatch requires a re-read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_content_rev: Option<u64>,
    pub changes: Vec<GraphChange>,
}

/// Summary of mutations committed by a [`GraphStore`] or [`GraphCommandTarget`] operation.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ChangeSummary {
    pub changed: bool,
    pub added_edges: Vec<EdgeId>,
    pub removed_edges: Vec<EdgeId>,
    pub removed_nodes: Vec<NodeId>,
}

/// Why a user command was rejected without changing the document or undo history.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum CommitError {
    #[error("stale document (expected {expected}, actual {actual})")]
    StaleDocument { expected: GraphId, actual: GraphId },
    #[error("stale document instance")]
    StaleInstance,
    #[error("stale content (expected {expected}, actual {actual})")]
    StaleContent { expected: u64, actual: u64 },
    #[error(
        "stale graph revision (topology expected {expected_topology:?}, actual {actual_topology}, geometry expected {expected_geometry:?}, actual {actual_geometry})"
    )]
    StaleRevision {
        expected_topology: Option<u64>,
        actual_topology: u64,
        expected_geometry: Option<u64>,
        actual_geometry: u64,
    },
    #[error("document is read-only")]
    ReadOnly,
    #[error("node {0} cannot be deleted under the current policy")]
    NotDeletable(NodeId),
    #[error("edge {0} cannot be deleted under the current policy")]
    EdgeNotDeletable(EdgeId),
    #[error("splice would replace existing edge {existing_edge}")]
    SpliceWouldReplaceEdge { existing_edge: EdgeId },
    #[error(transparent)]
    ConnectionRejected(#[from] ConnectionRejection),
    #[error("branch reparenting would create a cycle")]
    BranchCycle,
    #[error("container assignment would create a cycle")]
    ContainerCycle,
    #[error("node {0} is not a container")]
    NotContainer(NodeId),
    #[error("invalid non-finite or non-positive geometry")]
    InvalidGeometry,
    #[error("edit would break a branch summary")]
    InvalidSummary,
    #[error("edge reconnection is not allowed")]
    ReconnectNotAllowed,
    #[error("missing node {0}")]
    MissingNode(NodeId),
    #[error("missing port {0}")]
    MissingPort(PortId),
    #[error("missing edge {0}")]
    MissingEdge(EdgeId),
    #[error("no compatible splice ports are available")]
    NoSplicePorts,
    #[error("skipped {skipped_conflicted} conflicting history entries")]
    UndoConflict { skipped_conflicted: usize },
    #[error("{0}")]
    Validation(String),
    #[error("{0}")]
    Store(String),
}

/// Committed changes and post-commit revisions for one document.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ChangeReceipt {
    pub document: GraphId,
    pub instance_id: Option<u64>,
    pub content_delta: ContentDelta,
    pub base_revisions: Option<GraphRevisions>,
    pub revisions: GraphRevisions,
    pub delta: GraphDelta,
    pub summary: ChangeSummary,
    /// Whether the target needs a full view resync because it could not report precise changes.
    pub full_resync: bool,
}

/// Result of an atomic command batch.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
#[allow(
    clippy::large_enum_variant,
    reason = "return the receipt without an extra allocation"
)]
pub enum ApplyOutcome {
    Applied(ChangeReceipt),
    Noop,
    Rejected(CommitError),
}

/// Result of pasting from a target's clipboard.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
#[allow(
    clippy::large_enum_variant,
    reason = "return an exact receipt without a separate allocation"
)]
pub enum PasteOutcome {
    /// Host supplied the exact transition, including any edits to existing records.
    Committed {
        receipt: ChangeReceipt,
        nodes: Vec<NodeId>,
        edges: Vec<EdgeId>,
    },
    Inserted {
        nodes: Vec<NodeId>,
        edges: Vec<EdgeId>,
    },
    Empty,
    /// The host declined this payload. Leave native paste available.
    Unhandled,
    Rejected(CommitError),
}

fn legacy_history_outcome(
    source: &(impl GraphSource + ?Sized),
    base_revisions: Option<GraphRevisions>,
    applied: bool,
) -> UndoOutcome {
    if !applied {
        return UndoOutcome::Empty {
            skipped_conflicted: 0,
        };
    }
    let mut receipt = ChangeReceipt::new(
        source.source_id(),
        source.revisions().unwrap_or_default(),
        GraphDelta::default(),
    )
    .with_instance_id(source.instance_id())
    .with_full_resync(true);
    receipt.base_revisions = base_revisions;
    UndoOutcome::Applied {
        receipt,
        skipped_conflicted: 0,
    }
}

/// Renderer-neutral write/command contract shared by all UI adapters (`gpui-kit`, `egui`, `iced`,
/// web). Implemented directly for [`GraphStore`] (uncontrolled mode) or any controlled host domain.
/// Targets should validate each batch with [`ChangeBatch::validate`] before applying it atomically.
pub trait GraphCommandTarget: GraphSource {
    /// Optional custom domain connection validator evaluated after structural policy checks.
    fn validate_custom_connection(
        &self,
        _source: ConnectionEndpoint,
        _target: ConnectionEndpoint,
        _kind: EdgeKind,
    ) -> Result<(), String> {
        Ok(())
    }

    fn apply_change_batch(&mut self, batch: &ChangeBatch) -> ApplyOutcome;

    fn undo(&mut self) -> bool {
        false
    }

    fn redo(&mut self) -> bool {
        false
    }

    fn undo_outcome(&mut self) -> UndoOutcome {
        let base_revisions = self.revisions();
        let applied = self.undo();
        legacy_history_outcome(self, base_revisions, applied)
    }

    fn redo_outcome(&mut self) -> UndoOutcome {
        let base_revisions = self.revisions();
        let applied = self.redo();
        legacy_history_outcome(self, base_revisions, applied)
    }

    /// Reports port additions for paste and duplicate receipts. Unindexed targets
    /// conservatively signal a change without scanning the port table per node.
    fn pasted_nodes_have_ports(&self, nodes: &[NodeId]) -> bool {
        !nodes.is_empty()
    }

    /// An availability hint. Returning false does not disable native paste fallback.
    fn has_graph_clipboard(&self) -> bool {
        false
    }

    /// Opt into incremental receipts only when paste and duplication exclusively insert fresh items.
    fn paste_is_insert_only(&self) -> bool {
        false
    }

    /// Legacy targets copy first. Override to publish the clipboard atomically with deletion.
    fn cut_selection(&mut self, batch: &ChangeBatch) -> ApplyOutcome {
        if let Err(error) = batch.validate(self) {
            return ApplyOutcome::Rejected(error);
        }
        let [GraphChange::Delete { nodes, edges }] = batch.changes.as_slice() else {
            return ApplyOutcome::Rejected(CommitError::Validation(
                "cut requires a single deletion".into(),
            ));
        };
        if !edges.is_empty() {
            return ApplyOutcome::Rejected(CommitError::Validation(
                "cut only copies internal edges".into(),
            ));
        }
        let policy = self.policy();
        for &id in nodes {
            if !self
                .node(id)
                .is_some_and(|node| policy.node_deletable(&node))
            {
                return ApplyOutcome::Rejected(CommitError::NotDeletable(id));
            }
        }
        if nodes.is_empty() || !self.copy_selection(nodes) {
            return ApplyOutcome::Noop;
        }
        self.apply_change_batch(batch)
    }

    /// Preserves rejection details for targets that support fallible duplication.
    fn duplicate_selection_outcome(
        &mut self,
        nodes: &[NodeId],
        offset: CanvasPoint,
    ) -> PasteOutcome {
        if self.policy().is_read_only() {
            return PasteOutcome::Rejected(CommitError::ReadOnly);
        }
        match self.duplicate_selection(nodes, offset) {
            Some((nodes, edges)) if !nodes.is_empty() => PasteOutcome::Inserted { nodes, edges },
            _ => PasteOutcome::Empty,
        }
    }

    fn copy_selection(&mut self, _nodes: &[NodeId]) -> bool {
        false
    }

    /// Pastes once. The target owns the paste count and applies `step` for each successive paste.
    fn paste_clipboard(&mut self, _step: CanvasPoint) -> PasteOutcome {
        if self.policy().is_read_only() {
            PasteOutcome::Rejected(CommitError::ReadOnly)
        } else {
            PasteOutcome::Empty
        }
    }

    /// Pastes around an absolute canvas center when supported. Legacy targets retain their
    /// stepped paste behavior and return their original outcome, including native fallback.
    fn paste_clipboard_at(&mut self, target_center: CanvasPoint) -> PasteOutcome {
        if self.policy().is_read_only() {
            return PasteOutcome::Rejected(CommitError::ReadOnly);
        }
        if !target_center.is_finite() {
            return PasteOutcome::Rejected(StoreError::InvalidGeometry.into());
        }
        self.paste_clipboard(crate::DEFAULT_PASTE_OFFSET)
    }

    fn duplicate_selection(
        &mut self,
        _nodes: &[NodeId],
        _offset: CanvasPoint,
    ) -> Option<(Vec<NodeId>, Vec<EdgeId>)> {
        None
    }
}

/// Errors returned by [`GraphStore`] operations.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum StoreError {
    #[error("missing node {0}")]
    MissingNode(NodeId),
    #[error("node {0} is not a container")]
    NotContainer(NodeId),
    #[error("edit would break the branch summary on node {0}")]
    InvalidSummary(NodeId),
    #[error("missing port {0}")]
    MissingPort(PortId),
    #[error("missing edge {0}")]
    MissingEdge(EdgeId),
    #[error("node {0} already exists")]
    DuplicateNode(NodeId),
    #[error("port {0} already exists")]
    DuplicatePort(PortId),
    #[error("edge {0} already exists")]
    DuplicateEdge(EdgeId),
    #[error("invalid non-finite or non-positive geometry")]
    InvalidGeometry,
    #[error("branch reparenting node {node} under {parent} would create a cycle")]
    BranchCycle { node: NodeId, parent: NodeId },
    #[error("assigning node {node} to container {container} would create a cycle")]
    ContainerCycle { node: NodeId, container: NodeId },
    #[error("edge {edge} cannot be reconnected at {endpoint:?} under current policy")]
    ReconnectNotAllowed {
        edge: EdgeId,
        endpoint: EdgeEndpoint,
    },
    #[error("document is read-only")]
    ReadOnly,
    #[error("node {0} cannot be deleted under the current policy")]
    NotDeletable(NodeId),
    #[error("edge {0} cannot be deleted under the current policy")]
    EdgeNotDeletable(EdgeId),
    #[error("splice would replace existing edge {existing_edge}")]
    SpliceWouldReplaceEdge { existing_edge: EdgeId },
    #[error(transparent)]
    ConnectionRejected(#[from] ConnectionRejection),
    #[error("graph validation failed with {0} error(s)")]
    Validation(usize, Vec<GraphValidationError>),
    #[cfg(feature = "json")]
    #[error("json error: {0}")]
    Json(String),
}

/// Portable snapshot of a copied subgraph (nodes, their ports, internal hierarchy, and internal edges).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GraphClipboard<N = (), E = (), P = ()> {
    pub nodes: Vec<Node<N>>,
    pub ports: Vec<Port<P>>,
    pub edges: Vec<Edge<E>>,
    #[serde(default)]
    pub paste_count: u32,
}

type StoreValidator<N, E, P> = Box<
    dyn Fn(&Graph<N, E, P>, ConnectionEndpoint, ConnectionEndpoint, EdgeKind) -> Result<(), String>,
>;

/// Owned, synchronous, undo-capable graph store (uncontrolled mode).
///
/// [`GraphCommandTarget`] is the user command boundary and enforces the document policy. Hosts can
/// use trusted maintenance methods such as [`Self::mutate`], [`Self::replace_graph`], or direct
/// geometry setters to update their own document independently of canvas permissions.
pub struct GraphStore<N = (), E = (), P = ()> {
    instance_id: u64,
    graph: Graph<N, E, P>,
    index: GraphIndex,
    policy: GraphPolicy,
    validator: Option<StoreValidator<N, E, P>>,
    // Legacy setters defer reporting a configuration error until connect.
    default_edge_route: Result<Option<EdgeRoute>, ()>,
    default_edge_source_marker: Option<EdgeMarkerKind>,
    default_edge_target_marker: Option<EdgeMarkerKind>,
    revisions: GraphRevisions,
    remote_rev: u64,
    // Learned from an equality-aware transaction for subsequent guarded replay.
    payload_eq: Option<delta::PayloadEq<N, E, P>>,
    history_epoch: u64,
    undo_stack: VecDeque<UndoEntry<N, E, P>>,
    redo_stack: Vec<UndoEntry<N, E, P>>,
    clipboard: Option<GraphClipboard<N, E, P>>,
    max_history: usize,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum MergeSelfLoopPolicy {
    #[default]
    Keep,
    Remove,
}

/// By default, keep all non-structural edges and transfer their original ports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MergeTopologyOptions {
    pub self_loop_policy: MergeSelfLoopPolicy,
    /// When false, source ports are deleted and their edges use floating node anchors.
    pub preserve_source_ports: bool,
}

impl Default for MergeTopologyOptions {
    fn default() -> Self {
        Self {
            self_loop_policy: MergeSelfLoopPolicy::Keep,
            preserve_source_ports: true,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct MergeTopologyReport {
    pub transferred_ports: Vec<PortId>,
    pub promoted_children: Vec<NodeId>,
    pub retargeted_edges: Vec<EdgeId>,
    pub removed_edges: Vec<EdgeId>,
}

/// Scoped atomic transaction handle created by [`GraphStore::transaction`].
pub struct GraphTransaction<'a, N, E, P> {
    store: &'a mut GraphStore<N, E, P>,
    remote: bool,
    touched_summary_parents: rustc_hash::FxHashSet<NodeId>,
    // Per-owner indices into ops for detachments and superseding explicit edits.
    summary_edits: std::collections::BTreeMap<NodeId, Vec<usize>>,
    ops: Vec<UndoOp<N, E, P>>,
}

impl<N, E, P> Default for GraphStore<N, E, P> {
    fn default() -> Self {
        Self::new(Graph::new())
    }
}

impl<N, E, P> GraphStore<N, E, P> {
    /// Creates a store wrapping `graph` with default policy and 100-entry undo history.
    #[must_use]
    pub fn new(graph: Graph<N, E, P>) -> Self {
        let index = GraphIndex::rebuild(&graph);
        Self {
            instance_id: next_instance_id(),
            graph,
            index,
            policy: GraphPolicy::default(),
            validator: None,
            default_edge_route: Ok(None),
            default_edge_source_marker: None,
            default_edge_target_marker: None,
            revisions: GraphRevisions::default(),
            remote_rev: 0,
            payload_eq: None,
            history_epoch: 0,
            undo_stack: VecDeque::new(),
            redo_stack: Vec::new(),
            clipboard: None,
            max_history: 100,
        }
    }

    /// Creates a store wrapping `graph` with edge defaults taken from `profile`
    /// (for example `EdgeRoute::shader_noodle()` and `EdgeMarkerKind::None` for
    /// [`crate::CanvasProfile::shader_graph()`]).
    #[must_use]
    pub fn for_profile(profile: &crate::CanvasProfile, graph: Graph<N, E, P>) -> Self {
        Self::new(graph).with_profile_edge_defaults(profile)
    }

    #[must_use]
    pub fn with_policy(mut self, policy: GraphPolicy) -> Self {
        self.policy = policy;
        self
    }

    /// Configures default routing and target marker applied to every edge created via
    /// [`GraphChange::Connect`] or [`Self::connect`]. Invalid routes fail on connection.
    /// Use [`Self::try_with_edge_defaults`] to report errors immediately.
    #[must_use]
    pub fn with_edge_defaults(mut self, route: EdgeRoute, target_marker: EdgeMarkerKind) -> Self {
        self.set_default_edge_route(Some(route));
        self.default_edge_target_marker = Some(target_marker);
        self
    }

    /// Rejects invalid geometry before configuring either default.
    pub fn try_with_edge_defaults(
        mut self,
        route: EdgeRoute,
        target_marker: EdgeMarkerKind,
    ) -> Result<Self, StoreError> {
        self.try_set_default_edge_route(Some(route))?;
        self.default_edge_target_marker = Some(target_marker);
        Ok(self)
    }

    /// Applies only the route and markers specified by the profile, preserving other defaults.
    #[must_use]
    pub fn with_profile_edge_defaults(mut self, profile: &crate::CanvasProfile) -> Self {
        let connection = &profile.connection;
        if let Some(route) = connection.default_edge_route {
            self.set_default_edge_route(Some(route));
        }
        self.default_edge_source_marker = connection
            .default_edge_source_marker
            .or(self.default_edge_source_marker);
        self.default_edge_target_marker = connection
            .default_edge_target_marker
            .or(self.default_edge_target_marker);
        self
    }

    /// An invalid route makes future connections fail until the default is reset.
    pub fn set_default_edge_route(&mut self, route: Option<EdgeRoute>) {
        if self.try_set_default_edge_route(route).is_err() {
            self.default_edge_route = Err(());
        }
    }

    /// Validates the route immediately, preserving the previous default on failure.
    pub fn try_set_default_edge_route(
        &mut self,
        route: Option<EdgeRoute>,
    ) -> Result<(), StoreError> {
        if route.is_some_and(|route| !route.is_valid()) {
            return Err(StoreError::InvalidGeometry);
        }
        self.default_edge_route = Ok(route);
        Ok(())
    }

    /// Updates default source/target arrow markers used for newly connected edges.
    pub fn set_default_edge_markers(
        &mut self,
        source: Option<EdgeMarkerKind>,
        target: Option<EdgeMarkerKind>,
    ) {
        self.default_edge_source_marker = source;
        self.default_edge_target_marker = target;
    }

    /// Installs a custom connection validation callback evaluated on every connect/reconnect.
    #[must_use]
    pub fn with_connection_validator(
        mut self,
        validator: impl Fn(
            &Graph<N, E, P>,
            ConnectionEndpoint,
            ConnectionEndpoint,
            EdgeKind,
        ) -> Result<(), String>
        + 'static,
    ) -> Self {
        self.validator = Some(Box::new(validator));
        self
    }

    #[must_use]
    pub fn graph(&self) -> &Graph<N, E, P> {
        &self.graph
    }

    #[must_use]
    pub fn policy(&self) -> GraphPolicy {
        self.policy
    }

    pub fn set_policy(&mut self, policy: GraphPolicy) {
        self.policy = policy;
    }

    #[must_use]
    pub fn revisions(&self) -> GraphRevisions {
        self.revisions
    }

    /// Runs ONLY this store's custom connection validator.
    pub fn validate_custom_connection(
        &self,
        source: ConnectionEndpoint,
        target: ConnectionEndpoint,
        kind: EdgeKind,
    ) -> Result<(), String> {
        match &self.validator {
            Some(v) => v(&self.graph, source, target, kind),
            None => Ok(()),
        }
    }

    /// Evaluates whether connecting `a` and `b` is permitted under this store's policy and custom
    /// validator.
    #[must_use]
    pub fn evaluate_connection(
        &self,
        a: ConnectionEndpoint,
        b: ConnectionEndpoint,
        kind: EdgeKind,
        ignoring_edge: Option<EdgeId>,
    ) -> ConnectionDecision {
        let custom = self.validator.as_ref().map(|v| {
            move |from: ConnectionEndpoint, to: ConnectionEndpoint, edge_kind: EdgeKind| {
                v(&self.graph, from, to, edge_kind)
            }
        });
        evaluate_connection(
            self,
            &self.policy,
            a,
            b,
            kind,
            ignoring_edge,
            custom.as_ref().map(|f| f as ConnectionValidator<'_>),
        )
    }

    /// Convenience helper for evaluating a typed port-to-port `EdgeKind::Flow` connection.
    #[must_use]
    pub fn evaluate_port_connection(
        &self,
        a: PortId,
        b: PortId,
        ignoring_edge: Option<EdgeId>,
    ) -> ConnectionDecision {
        if self.policy.is_read_only() {
            return ConnectionDecision::Rejected(ConnectionRejection::ReadOnly);
        }
        let Some(pa) = self.graph.ports.get(&a) else {
            return ConnectionDecision::Rejected(ConnectionRejection::MissingPort(a));
        };
        let Some(pb) = self.graph.ports.get(&b) else {
            return ConnectionDecision::Rejected(ConnectionRejection::MissingPort(b));
        };
        self.evaluate_connection(
            ConnectionEndpoint::port(pa.node, a),
            ConnectionEndpoint::port(pb.node, b),
            EdgeKind::Flow,
            ignoring_edge,
        )
    }

    /// Replaces the entire graph document and clears undo/redo history.
    pub fn replace_graph(&mut self, graph: Graph<N, E, P>) -> Result<(), StoreError> {
        self.reload_graph(graph)
    }

    /// Validates a snapshot and advances all revisions and the runtime instance.
    pub fn reload_graph(&mut self, graph: Graph<N, E, P>) -> Result<(), StoreError> {
        if let Err(errors) = graph.validate() {
            return Err(StoreError::Validation(errors.len(), errors));
        }
        self.instance_id = next_instance_id();
        self.graph = graph;
        self.index = GraphIndex::rebuild(&self.graph);
        self.clear_history();
        self.clipboard = None;
        for bump in RevisionBump::ALL {
            self.bump_revision(bump);
        }
        Ok(())
    }
}

#[cfg(feature = "json")]
impl<
    N: Clone + Serialize + serde::de::DeserializeOwned,
    E: Clone + Serialize + serde::de::DeserializeOwned,
    P: Clone + Serialize + serde::de::DeserializeOwned,
> GraphStore<N, E, P>
{
    pub fn to_json_pretty(&self) -> Result<String, StoreError> {
        serde_json::to_string_pretty(&self.graph).map_err(|e| StoreError::Json(e.to_string()))
    }

    pub fn from_json(json: &str) -> Result<Self, StoreError> {
        let graph: Graph<N, E, P> =
            serde_json::from_str(json).map_err(|e| StoreError::Json(e.to_string()))?;
        if let Err(errors) = graph.validate() {
            return Err(StoreError::Validation(errors.len(), errors));
        }
        Ok(Self::new(graph))
    }
}

fn next_instance_id() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Exposes an arbitrary graph source to the engine with all writes disabled.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct ReadOnly<S>(pub S);

impl<S> ReadOnly<S> {
    pub const fn new(source: S) -> Self {
        Self(source)
    }
}

impl<S: GraphSource> GraphCommandTarget for ReadOnly<S> {
    fn apply_change_batch(&mut self, _: &ChangeBatch) -> ApplyOutcome {
        ApplyOutcome::Rejected(CommitError::ReadOnly)
    }
}

/// Delegate all graph reads to a borrowed source. The optional overrides replace
/// individual methods, including methods with trait defaults.
///
/// ```
/// use jellyflow::{delegate_graph_source, GraphSource, GraphPolicy};
/// struct Wrapper<S: ?Sized>(S);
/// delegate_graph_source!(
///     impl<S: GraphSource + ?Sized> for Wrapper<S> => |this| &this.0;
///     overrides {
///         fn policy(&self) -> GraphPolicy {
///             let mut policy = self.0.policy();
///             policy.read_only = true;
///             policy
///         }
///     }
/// );
/// ```
#[macro_export]
macro_rules! delegate_graph_source {
    (impl $($header:tt)*) => {
        $crate::__delegate_graph!(@head GraphSource [] $($header)*);
    };
}

/// Delegate commands to a field. The macro borrows the field mutably for writes
/// and immutably for queries. Implement GraphSource for the wrapper as well.
///
/// ```
/// use jellyflow::{delegate_graph_source, delegate_graph_command_target, GraphCommandTarget, GraphStore};
/// struct Host<T>(T);
/// delegate_graph_source!(impl<T> for Host<T> where T: GraphCommandTarget => |this| &this.0;);
/// delegate_graph_command_target!(
///     impl<T> for Host<T> where T: GraphCommandTarget => |this| &mut this.0;
///     overrides { fn undo(&mut self) -> bool { false } }
/// );
/// struct Concrete(GraphStore);
/// delegate_graph_source!(impl for Concrete => |this| &this.0;);
/// delegate_graph_command_target!(impl for Concrete => |this| &mut this.0;);
/// ```
#[macro_export]
macro_rules! delegate_graph_command_target {
    (impl $($header:tt)*) => {
        $crate::__delegate_graph!(@head GraphCommandTarget [] $($header)*);
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! __delegate_graph {
    // Preserve the impl generics and where clause as tokens, including nested bounds.
    (@head $tr:ident [$($generics:tt)*] for < $($tail:tt)*) => {
        $crate::__delegate_graph!(@head $tr [$($generics)* for <] $($tail)*);
    };
    (@head $tr:ident [$($generics:tt)*] for $($tail:tt)*) => {
        $crate::__delegate_graph!(@tail $tr [impl $($generics)* $crate::$tr for] $($tail)*);
    };
    (@head $tr:ident [$($generics:tt)*] $next:tt $($tail:tt)*) => {
        $crate::__delegate_graph!(@head $tr [$($generics)* $next] $($tail)*);
    };
    (@tail GraphCommandTarget $header:tt => |$this:ident| &mut $field:expr; $($rest:tt)*) => {
        $crate::__delegate_graph!(@impl GraphCommandTarget $header $this [$field] $($rest)*);
    };
    (@tail $tr:ident $header:tt => |$this:ident| $expr:expr; $($rest:tt)*) => {
        $crate::__delegate_graph!(@impl $tr $header $this [$expr] $($rest)*);
    };
    (@tail $tr:ident [$($header:tt)*] $next:tt $($tail:tt)*) => {
        $crate::__delegate_graph!(@tail $tr [$($header)* $next] $($tail)*);
    };
    (@impl $tr:ident [$($header:tt)*] $this:ident $expr:tt
        $(overrides { $( $(#[$attr:meta])* fn $name:ident $args:tt $(-> $ret:ty)? $body:block )* })?
    ) => {
        // Scope the name filter to this impl so wrappers can coexist in one module.
        const _: () = {
            macro_rules! forward_if_needed {
                $($(($name, $ignored:item) => {};)*)?
                ($other:ident, $method:item) => { $method };
            }
            $($header)* {
                $($( $(#[$attr])* fn $name $args $(-> $ret)? $body )*)?
                $crate::__delegate_graph!(@methods $tr forward_if_needed $this $expr);
            }
        };
    };
    (@methods GraphSource $emit:ident $this:ident [$source:expr]) => {
        $crate::__delegate_graph!(@forward GraphSource $emit $this [$source]
            index_capabilities(&) -> $crate::GraphIndexCapabilities;
            source_id(&) -> $crate::GraphId;
            instance_id(&) -> ::core::option::Option<::core::primitive::u64>;
            revisions(&) -> ::core::option::Option<$crate::GraphRevisions>;
            policy(&) -> $crate::GraphPolicy;
            validate_connection_preview(&, from: $crate::ConnectionEndpoint, to: $crate::ConnectionEndpoint, kind: $crate::EdgeKind) -> ::core::result::Result<(), $crate::__private::String>;
            node_count(&) -> ::core::primitive::usize;
            edge_count(&) -> ::core::primitive::usize;
            exact_node_count(&) -> ::core::option::Option<::core::primitive::usize>;
            exact_edge_count(&) -> ::core::option::Option<::core::primitive::usize>;
            node(&, id: $crate::NodeId) -> ::core::option::Option<$crate::NodeFacts<'_>>;
            edge(&, id: $crate::EdgeId) -> ::core::option::Option<$crate::EdgeFacts<'_>>;
            port(&, id: $crate::PortId) -> ::core::option::Option<$crate::PortFacts<'_>>;
            for_each_node(&, f: &mut dyn ::core::ops::FnMut($crate::NodeFacts<'_>));
            for_each_edge(&, f: &mut dyn ::core::ops::FnMut($crate::EdgeFacts<'_>));
            for_each_port(&, f: &mut dyn ::core::ops::FnMut($crate::PortFacts<'_>));
            for_each_node_port(&, node: $crate::NodeId, f: &mut dyn ::core::ops::FnMut($crate::PortFacts<'_>));
            for_each_node_edge(&, node: $crate::NodeId, f: &mut dyn ::core::ops::FnMut($crate::EdgeId));
            for_each_port_edge(&, port: $crate::PortId, f: &mut dyn ::core::ops::FnMut($crate::EdgeId));
            is_port_connected(&, port: $crate::PortId) -> ::core::primitive::bool;
            for_each_branch_child(&, parent: ::core::option::Option<$crate::NodeId>, f: &mut dyn ::core::ops::FnMut($crate::NodeId));
            for_each_branch_summary_child(&, key: $crate::NodeId, f: &mut dyn ::core::ops::FnMut($crate::NodeId));
            for_each_summary_for_target(&, key: $crate::NodeId, f: &mut dyn ::core::ops::FnMut($crate::NodeId));
            for_each_container_child(&, container: $crate::NodeId, f: &mut dyn ::core::ops::FnMut($crate::NodeId));
        );
    };
    (@methods GraphCommandTarget $emit:ident $this:ident [$field:expr]) => {
        $crate::__delegate_graph!(@forward GraphCommandTarget $emit $this [$field]
            validate_custom_connection(&, source: $crate::ConnectionEndpoint,
                target: $crate::ConnectionEndpoint, kind: $crate::EdgeKind) -> ::core::result::Result<(), $crate::__private::String>;
            apply_change_batch(&mut, batch: &$crate::ChangeBatch) -> $crate::ApplyOutcome;
            undo(&mut) -> ::core::primitive::bool;
            redo(&mut) -> ::core::primitive::bool;
            undo_outcome(&mut) -> $crate::UndoOutcome;
            redo_outcome(&mut) -> $crate::UndoOutcome;
            has_graph_clipboard(&) -> ::core::primitive::bool;
            pasted_nodes_have_ports(&, nodes: &[$crate::NodeId]) -> ::core::primitive::bool;
            paste_is_insert_only(&) -> ::core::primitive::bool;
            cut_selection(&mut, batch: &$crate::ChangeBatch) -> $crate::ApplyOutcome;
            copy_selection(&mut, nodes: &[$crate::NodeId]) -> ::core::primitive::bool;
            paste_clipboard(&mut, step: $crate::CanvasPoint) -> $crate::PasteOutcome;
            paste_clipboard_at(&mut, target_center: $crate::CanvasPoint) -> $crate::PasteOutcome;
            duplicate_selection(&mut, nodes: &[$crate::NodeId], offset: $crate::CanvasPoint)
                -> ::core::option::Option<($crate::__private::Vec<$crate::NodeId>, $crate::__private::Vec<$crate::EdgeId>)>;
            duplicate_selection_outcome(&mut, nodes: &[$crate::NodeId], offset: $crate::CanvasPoint) -> $crate::PasteOutcome;
        );
    };
    (@forward $tr:ident $emit:ident $this:ident [$expr:expr]
        $($name:ident (& $($mutable:ident)? $(, $arg:ident: $ty:ty)*) $(-> $ret:ty)?;)*
    ) => {
        $(
            $emit!($name, fn $name(& $($mutable)? self $(, $arg: $ty)*) $(-> $ret)? {
                let $this = self;
                $crate::$tr::$name($crate::__delegate_graph!(@borrow $tr [$expr] $($mutable)?) $(, $arg)*)
            });
        )*
    };
    (@borrow GraphSource [$expr:expr]) => { $expr };
    (@borrow GraphCommandTarget [$field:expr] $($mutable:ident)?) => { & $($mutable)? $field };
}
