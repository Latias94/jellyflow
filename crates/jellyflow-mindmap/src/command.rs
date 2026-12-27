use crate::{BranchDeleteMode, MindmapPolicy, SiblingDirection, SiblingPosition};
use jellyflow::FxHashMap;
use jellyflow::{
    BranchConnectorStyle, BranchLayoutMode, BranchSide, BranchSummary, CanvasPoint, CanvasSize,
    ChangeBatch, CommitError, DropPreview, DropRequest, GraphChange, GraphId, GraphRevisions,
    GraphSource, NodeExtent, NodeId, NodeSizing, StoreError,
};
use jellyflow_layout::LayoutError;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum MindmapError {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Layout(#[from] LayoutError),
    #[error(transparent)]
    Commit(#[from] CommitError),
    #[error("{0}")]
    Invalid(&'static str),
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct PendingNodeSpec {
    pub id: NodeId,
    pub sizing: NodeSizing,
    pub size_hint: CanvasSize,
    pub origin: (f32, f32),
    pub container: Option<NodeId>,
    #[serde(default)]
    pub collapsed: bool,
    #[serde(default)]
    pub extent: NodeExtent,
    #[serde(default)]
    pub expand_container: bool,
    #[serde(default)]
    pub branch_connector: Option<BranchConnectorStyle>,
    #[serde(default)]
    pub branch_summary: Option<BranchSummary>,
}
impl PendingNodeSpec {
    pub fn new(id: NodeId, size_hint: CanvasSize) -> Self {
        Self {
            id,
            sizing: NodeSizing::default(),
            size_hint,
            origin: (0., 0.),
            container: None,
            collapsed: false,
            extent: NodeExtent::Unbounded,
            expand_container: false,
            branch_connector: None,
            branch_summary: None,
        }
    }
    pub(crate) fn resolved_size(&self) -> CanvasSize {
        self.sizing.resolve(None, self.size_hint)
    }

    /// Persist the planning estimate for unmeasured axes unless already specified.
    #[must_use]
    pub const fn with_fallback_from_hint(mut self) -> Self {
        if self.sizing.fallback.is_none() && self.sizing.explicit_size().is_none() {
            self.sizing = self.sizing.with_fallback(self.size_hint);
        }
        self
    }

    #[must_use]
    pub fn with_branch_connector(
        mut self,
        connector: impl Into<Option<BranchConnectorStyle>>,
    ) -> Self {
        self.branch_connector = connector.into();
        self
    }
    #[must_use]
    pub fn with_branch_summary(mut self, summary: impl Into<Option<BranchSummary>>) -> Self {
        self.branch_summary = summary.into();
        self
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
/// Create this node with its final topology and apply the plan changes in the
/// same transaction. Summary ranges are validated when the transaction ends.
pub struct PendingNodePlacement {
    pub spec: PendingNodeSpec,
    pub pos: CanvasPoint,
    pub branch_parent: Option<NodeId>,
    pub sibling_order: i64,
    pub branch_side: BranchSide,
    pub branch_side_locked: bool,
    #[serde(default)]
    pub branch_connector: Option<BranchConnectorStyle>,
    #[serde(default)]
    pub branch_summary: Option<BranchSummary>,
}

impl PendingNodePlacement {
    pub(crate) fn from_facts(spec: PendingNodeSpec, n: &jellyflow::NodeFacts<'_>) -> Self {
        PendingNodePlacement {
            spec,
            pos: n.pos,
            branch_parent: n.branch_parent,
            sibling_order: n.sibling_order,
            branch_side: n.branch_side,
            branch_side_locked: n.branch_side_locked,
            branch_connector: n.branch_connector,
            branch_summary: n.branch_summary.cloned(),
        }
    }

    /// Build a canonical mindmap card. Hosts can assign a domain-specific kind afterwards.
    #[must_use]
    pub fn into_node<N>(&self, data: N) -> jellyflow::Node<N> {
        self.normalize(jellyflow::Node::new("mindmap", self.pos, data))
    }

    /// Apply the planned identity, geometry and topology to a host-created node.
    #[must_use]
    pub fn apply_to_node<N>(&self, node: jellyflow::Node<N>) -> jellyflow::Node<N> {
        self.normalize(node)
    }

    fn normalize<N>(&self, mut node: jellyflow::Node<N>) -> jellyflow::Node<N> {
        node.id = self.spec.id;
        node.hidden = false;
        node.collapsed = self.spec.collapsed;
        node.extent = self.spec.extent;
        node.expand_container = self.spec.expand_container;
        node.is_container = false;
        node.origin = self.spec.origin;
        node.sizing = self.spec.sizing;
        node.container = self.spec.container;
        node.pos = self.pos;
        node.branch_parent = self.branch_parent;
        node.branch_connector = self.branch_connector;
        node.branch_summary.clone_from(&self.branch_summary);
        node.sibling_order = self.sibling_order;
        node.branch_side = self.branch_side;
        node.branch_side_locked = self.branch_side_locked;
        node.branch_layout = None;
        node.branch_offset = CanvasPoint::default();
        node.container_collapsed = false;
        node
    }
}

// Reconstruct the non-exhaustive core request through its public constructor.
#[derive(Serialize, Deserialize)]
#[serde(remote = "DropRequest")]
struct DropWire {
    #[serde(getter = "get_preview")]
    preview: DropPreview,
    drag_roots: Vec<NodeId>,
    dragging_nodes: Vec<NodeId>,
    drag_delta: CanvasPoint,
    raw_delta: CanvasPoint,
    external_payload_id: Option<String>,
    #[serde(default)]
    drop_canvas_pos: Option<CanvasPoint>,
    #[serde(default)]
    drop_view_pos: Option<jellyflow::ViewPoint>,
    default_batch: ChangeBatch,
}
fn get_preview(request: &DropRequest) -> DropPreview {
    request.preview
}
impl From<DropWire> for DropRequest {
    fn from(w: DropWire) -> Self {
        let mut request = Self::new(
            w.preview,
            w.drag_roots,
            w.dragging_nodes,
            w.drag_delta,
            w.raw_delta,
            w.external_payload_id,
            w.default_batch,
        );
        request.drop_canvas_pos = w.drop_canvas_pos;
        request.drop_view_pos = w.drop_view_pos;
        request
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
#[allow(
    clippy::large_enum_variant,
    reason = "keep the owned core drop request directly replayable"
)]
pub enum MindmapCommand {
    Drop(#[serde(with = "DropWire")] DropRequest),
    InsertSibling {
        anchor: NodeId,
        position: SiblingPosition,
        new_node: PendingNodeSpec,
        side: Option<BranchSide>,
    },
    InsertChild {
        parent: NodeId,
        new_node: PendingNodeSpec,
        side: Option<BranchSide>,
    },
    Indent {
        nodes: Vec<NodeId>,
    },
    Outdent {
        nodes: Vec<NodeId>,
    },
    MoveSibling {
        node: NodeId,
        direction: SiblingDirection,
    },
    SwitchSide {
        node: NodeId,
        side: BranchSide,
    },
    DetachToRoot {
        nodes: Vec<NodeId>,
    },
    Delete {
        nodes: Vec<NodeId>,
        mode: BranchDeleteMode,
    },
    SetSubtreeLayout {
        node: NodeId,
        layout: Option<BranchLayoutMode>,
    },
    TidySubtree {
        root: NodeId,
        clear_manual_offsets: bool,
        rebalance_wings: bool,
    },
    TidyAllForest {
        clear_manual_offsets: bool,
        rebalance_wings: bool,
    },
    ReflowOnSizeChange {
        changed_nodes: Vec<NodeId>,
        anchor: Option<NodeId>,
    },
    /// Toggle the document fold and reflow its branch in one transaction.
    ToggleFold {
        node: NodeId,
    },
    AddSummary {
        parent: NodeId,
        targets: Vec<NodeId>,
        node: PendingNodeSpec,
    },
    UpdateSummary {
        summary: NodeId,
        targets: Vec<NodeId>,
    },
    DetachSummary {
        summary: NodeId,
    },
    SetBranchConnector {
        node: NodeId,
        connector: Option<BranchConnectorStyle>,
    },
    /// Create a parent for the selected branches in visual order, leaving
    /// unselected freeform cards and independent trees in place.
    WrapSelection {
        targets: Vec<NodeId>,
        parent: PendingNodeSpec,
        side: Option<BranchSide>,
    },
}

impl MindmapCommand {
    /// Collect the topmost selected cards in default (top-to-bottom) reading order.
    /// Planning revalidates the selection and uses the active layout's sibling axis.
    /// An unspecified bilateral wing grows to the right to keep the group together.
    /// Returns `None` for an empty or invalid selection, an existing parent ID, or a summary parent.
    pub fn wrap_selection<S: GraphSource + ?Sized>(
        source: &S,
        targets: impl IntoIterator<Item = NodeId>,
        parent: PendingNodeSpec,
        side: Option<BranchSide>,
    ) -> Option<Self> {
        let targets =
            crate::ordering::wrap_roots(source, targets, &parent, &MindmapPolicy::default(), None)
                .ok()?;
        Some(Self::WrapSelection {
            targets,
            parent,
            side,
        })
    }

    /// Summarize ordinary siblings in document order with a fresh, default-sized card.
    /// The planner checks contiguity and wing membership against the full document.
    pub fn add_summary_from_selection<S: GraphSource + ?Sized>(
        source: &S,
        selection: impl IntoIterator<Item = NodeId>,
    ) -> Option<Self> {
        Self::add_summary_from_selection_with_spec(
            source,
            selection,
            PendingNodeSpec::new(NodeId::new(), MindmapPolicy::default().default_card_size),
        )
    }

    /// Like [Self::add_summary_from_selection], with a host-supplied identity and sizing.
    pub fn add_summary_from_selection_with_spec<S: GraphSource + ?Sized>(
        source: &S,
        selection: impl IntoIterator<Item = NodeId>,
        node: PendingNodeSpec,
    ) -> Option<Self> {
        let mut parent = None;
        let mut ordered = Vec::new();
        for id in selection {
            let target = source.node(id)?;
            if target.is_container || target.hidden || target.branch_summary.is_some() {
                return None;
            }
            let owner = target.branch_parent?;
            if *parent.get_or_insert(owner) != owner {
                return None;
            }
            ordered.push((target.sibling_order, id));
        }
        let parent = parent?;
        source.node(parent)?;
        ordered.sort_unstable();
        ordered.dedup();
        Some(Self::AddSummary {
            parent,
            targets: ordered.into_iter().map(|(_, id)| id).collect(),
            node,
        })
    }
}

/// Displacement of pre-existing cards in canvas-space units (1:1 with screen pixels at `zoom = 1.0`),
/// measured before viewport compensation.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
#[non_exhaustive]
pub struct ReflowImpact {
    pub moved_nodes: usize,
    /// Moved cards outside the focal top-level branch, excluding its shared root.
    /// Zero when the focal node is a root or the plan has no focal node.
    pub moved_unrelated_nodes: usize,
    /// Focal-card displacement in canvas-space units (scale by `zoom` via
    /// [`Self::focal_displacement_screen_px`] for screen pixels).
    pub focal_displacement_px: f32,
    /// Maximum displacement among all moved pre-existing cards in canvas-space units (scale by
    /// `zoom` via [`Self::max_displacement_screen_px`] for screen pixels).
    pub max_displacement_px: f32,
    /// True for a validated local placement, including a zero-move resize.
    pub used_local_slack: bool,
}

impl ReflowImpact {
    fn scale_screen_px(displacement: f32, zoom: f32) -> f32 {
        if displacement.is_finite() && displacement > 0.0 && zoom.is_finite() && zoom > 0.0 {
            let scaled = displacement * zoom;
            if scaled.is_finite() { scaled } else { f32::MAX }
        } else {
            0.0
        }
    }

    /// Focal-card displacement projected into screen pixels at `zoom`.
    /// Returns `0.0` when either displacement or `zoom` is non-positive or non-finite,
    /// and saturates at `f32::MAX` on finite multiplication overflow.
    #[must_use]
    pub fn focal_displacement_screen_px(self, zoom: f32) -> f32 {
        Self::scale_screen_px(self.focal_displacement_px, zoom)
    }

    /// Maximum card displacement projected into screen pixels at `zoom`.
    /// Returns `0.0` when either displacement or `zoom` is non-positive or non-finite,
    /// and saturates at `f32::MAX` on finite multiplication overflow.
    #[must_use]
    pub fn max_displacement_screen_px(self, zoom: f32) -> f32 {
        Self::scale_screen_px(self.max_displacement_px, zoom)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DropProjection {
    pub policy: jellyflow::LayoutCoordinatePolicy,
    pub owners: FxHashMap<NodeId, (bool, Option<NodeId>)>,
}

/// Snapshot of one proposed edit. Replan against the live source at commit time.
/// Plans derived from a view are specific to its runtime pane and coordinate lock revision.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct MindmapPlan {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) view_origin: Option<(u64, u64)>,
    // Runtime ownership sampled during dispatch, before receipt synchronization.
    #[serde(skip)]
    pub(crate) drop_projection: Option<DropProjection>,
    #[serde(default, skip_serializing_if = "FxHashMap::is_empty")]
    pub(crate) projected_baseline: FxHashMap<NodeId, CanvasPoint>,
    pub base_source_id: GraphId,
    #[serde(default, with = "plan_key")]
    pub base_document_key: Option<jellyflow::DocumentKey>,
    /// The loading and optional counters captured before the edit was planned.
    #[serde(default, with = "plan_stamp")]
    pub base_stamp: Option<jellyflow::DocumentStamp>,
    pub base_revisions: Option<GraphRevisions>,
    /// Optional content guard inherited from a drop request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_content_rev: Option<u64>,
    pub create_nodes: Vec<PendingNodePlacement>,
    pub changes: Vec<GraphChange>,
    pub affected_roots: Vec<NodeId>,
    pub preview_positions: FxHashMap<NodeId, CanvasPoint>,
    /// Placements to install in the originating pane after a successful commit.
    #[serde(default, skip_serializing_if = "FxHashMap::is_empty")]
    pub projected_positions: FxHashMap<NodeId, CanvasPoint>,
    #[serde(default, skip_serializing_if = "FxHashMap::is_empty")]
    pub projected_container_rects: FxHashMap<NodeId, jellyflow::CanvasRect>,
    /// Reference card for measuring edit stability, even when the root is pinned.
    #[serde(default)]
    pub anchor_node: Option<NodeId>,
    /// Final position minus the starting document or projected position, in canvas units.
    #[serde(default)]
    pub anchor_world_delta: CanvasPoint,
    /// Number of distinct pre-existing nodes that changed position.
    #[serde(default)]
    pub displaced_nodes: usize,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub used_local_slack: bool,
    pub next_selection: Option<Vec<NodeId>>,
    pub edit_target: Option<NodeId>,
}

mod plan_key {
    use super::*;
    use jellyflow::DocumentKey;
    pub fn serialize<S: serde::Serializer>(
        key: &Option<DocumentKey>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        key.map(|key| (key.source_id(), key.instance_id()))
            .serialize(serializer)
    }
    pub fn deserialize<'de, D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<DocumentKey>, D::Error> {
        Ok(Option::<(GraphId, Option<u64>)>::deserialize(deserializer)?
            .map(|(id, instance)| DocumentKey::new(id, instance)))
    }
}

mod plan_stamp {
    use super::*;
    use jellyflow::{DocumentKey, DocumentStamp};
    pub fn serialize<S: serde::Serializer>(
        stamp: &Option<DocumentStamp>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        stamp
            .map(|s| (s.key.source_id(), s.key.instance_id(), s.known_revisions()))
            .serialize(serializer)
    }
    pub fn deserialize<'de, D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<DocumentStamp>, D::Error> {
        // DocumentStamp::of is the public constructor for a loading without counters.
        struct Loading(jellyflow::Graph, Option<u64>);
        jellyflow::delegate_graph_source!(impl for Loading => |this| &this.0;
            overrides { fn instance_id(&self) -> Option<u64> { self.1 } }
        );
        type Wire = (GraphId, Option<u64>, Option<GraphRevisions>);
        Ok(
            Option::<Wire>::deserialize(deserializer)?.map(|(id, instance, revisions)| {
                match revisions {
                    Some(rev) => DocumentStamp::new(DocumentKey::new(id, instance), rev),
                    None => DocumentStamp::of(&Loading(jellyflow::Graph::with_id(id), instance)),
                }
            }),
        )
    }
}

impl MindmapPlan {
    /// Existing-record edits only. Create all pending nodes in the same transaction.
    #[must_use]
    pub fn into_stamped_batch(&self) -> ChangeBatch {
        self.stamp_batch(ChangeBatch::new(self.changes.clone()))
    }

    /// Validates this plan's document stamp and expected revisions against `source`
    /// without cloning `self.changes`.
    pub fn validate_for<S: GraphSource + ?Sized>(&self, source: &S) -> Result<(), CommitError> {
        self.stamp_batch(ChangeBatch::default()).validate(source)
    }

    fn stamp_batch(&self, mut batch: ChangeBatch) -> ChangeBatch {
        batch.expected_content_rev = self.expected_content_rev;
        if let Some(stamp) = self.base_stamp {
            return batch.with_geometry_stamp(stamp);
        }
        let key = self
            .base_document_key
            .unwrap_or_else(|| jellyflow::DocumentKey::new(self.base_source_id, None));
        batch.source_id = Some(key.source_id());
        batch.expected_instance_id = key.instance_id();
        batch.expected_topology_rev = self.base_revisions.map(|r| r.topology);
        batch.expected_geometry_rev = self.base_revisions.map(|r| r.geometry);
        batch
    }

    /// Compute optional diagnostics against the same pre-edit document used to plan.
    pub fn reflow_impact<S: GraphSource + ?Sized>(&self, source: &S) -> ReflowImpact {
        let mut impact = ReflowImpact {
            moved_nodes: self.displaced_nodes,
            focal_displacement_px: self.anchor_world_delta.length(),
            used_local_slack: self.used_local_slack,
            ..Default::default()
        };
        if self.displaced_nodes == 0 {
            return impact;
        }
        let related = self.anchor_node.and_then(|id| {
            let path = crate::ordering::ancestry(source, id).ok()?;
            let [.., branch, root] = path.as_slice() else {
                return None;
            };
            let mut ids = crate::ordering::descendants(source, &[*branch]);
            ids.push(*root);
            Some(rustc_hash::FxHashSet::from_iter(ids))
        });
        for (&id, &after) in &self.preview_positions {
            if let Some(before) = self
                .projected_baseline
                .get(&id)
                .copied()
                .or_else(|| source.node(id).map(|n| n.pos))
                && before != after
            {
                impact.max_displacement_px =
                    impact.max_displacement_px.max((after - before).length());
                if related.as_ref().is_some_and(|ids| !ids.contains(&id)) {
                    impact.moved_unrelated_nodes += 1;
                }
            }
        }
        impact
    }
}
