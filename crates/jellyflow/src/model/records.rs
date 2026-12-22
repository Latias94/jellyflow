use serde::{Deserialize, Serialize};

use crate::geometry::{CanvasPoint, CanvasRect, CanvasSize};
use crate::ids::{EdgeId, NodeId, PortId};

use super::edge::is_auto_label;
use super::{
    BranchConnectorStyle, BranchLayoutMode, BranchSide, BranchSummary, EdgeAnchor, EdgeKind,
    EdgeLabel, EdgeLabelPlacement, EdgeMarkerKind, EdgeReconnectable, EdgeRoute, FloatingStrategy,
    NodeExtent, NodeSizing, node_bounds, normalized_origin,
};

// Persist named sides independently of the runtime bit layout.
impl Serialize for crate::SideMask {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use crate::HandlePosition::{Bottom, Left, Right, Top};
        serializer.collect_seq(
            [Top, Right, Bottom, Left]
                .into_iter()
                .filter(|&side| self.contains(side)),
        )
    }
}

impl<'de> Deserialize<'de> for crate::SideMask {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Vec::<crate::HandlePosition>::deserialize(deserializer).map(Self::from_sides)
    }
}

/// A graph node with generic application payload `N` and orthogonal tri-axis topology metadata.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Node<N = ()> {
    pub id: NodeId,
    /// Open application-defined kind identifier (e.g. `"note.excerpt"`, `"shader.multiply"`).
    pub kind: String,
    /// Position in canvas space (always canonical world coordinates).
    pub pos: CanvasPoint,
    /// Per-axis authored sizing constraints (`Auto`, `Fixed`, or `Range`).
    #[serde(default)]
    pub sizing: NodeSizing,
    /// Normalized anchor origin in `[0.0, 1.0]` (`(0.0, 0.0)` = top-left).
    #[serde(default)]
    pub origin: (f32, f32),
    /// Axis 1: Optional ordered mindmap/tree parent node.
    #[serde(default)]
    pub branch_parent: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch_connector: Option<BranchConnectorStyle>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch_summary: Option<BranchSummary>,
    /// Axis 1: Explicit deterministic sibling order under `branch_parent` (or among roots).
    #[serde(default)]
    pub sibling_order: i64,
    /// Axis 1: Preferred horizontal wing in bilateral mindmap layouts.
    #[serde(default)]
    pub branch_side: BranchSide,
    /// Manual displacement relative to the computed branch layout.
    #[serde(default)]
    pub branch_offset: CanvasPoint,
    #[serde(default)]
    pub branch_layout: Option<BranchLayoutMode>,
    #[serde(default)]
    pub branch_side_locked: bool,
    /// Axis 1: Document-persisted default fold state for descendants under `branch_parent`.
    #[serde(default)]
    pub collapsed: bool,
    /// Axis 2: Optional enclosing canvas container/frame node.
    #[serde(default)]
    pub container: Option<NodeId>,
    /// Axis 2: Document-persisted default fold state for container members.
    #[serde(default, skip_serializing_if = "is_false")]
    pub container_collapsed: bool,
    /// Axis 2: Movement clamp boundary (`Unbounded`, `Container`, or `Rect`).
    #[serde(default)]
    pub extent: NodeExtent,
    /// Axis 2: Automatically grows `container` bounds when this node moves/resizes past its edge.
    #[serde(default)]
    pub expand_container: bool,
    /// Marks this node as a canvas container/frame capable of owning child nodes.
    #[serde(default)]
    pub is_container: bool,
    #[serde(default)]
    pub hidden: bool,
    /// Application-level bypass flag. The node and its connections remain in the graph.
    #[serde(default)]
    pub muted: bool,
    /// Suppress dragging and resizing without replacing inherited or authored permissions.
    #[serde(default, skip_serializing_if = "is_false")]
    pub locked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connect_handle_sides: Option<crate::SideMask>,
    #[serde(default)]
    pub draggable: Option<bool>,
    #[serde(default)]
    pub selectable: Option<bool>,
    #[serde(default)]
    pub deletable: Option<bool>,
    #[serde(default)]
    pub resizable: Option<bool>,
    /// Base layer band (`< 0` = backdrop frames; `0` = standard nodes; `> 0` = foreground).
    #[serde(default)]
    pub z_index: i32,
    pub data: N,
}

fn is_false(value: &bool) -> bool {
    !*value
}

impl<N> Node<N> {
    #[must_use]
    pub const fn with_container_collapsed(mut self, collapsed: bool) -> Self {
        self.container_collapsed = collapsed;
        self
    }

    pub fn hierarchy_parent(&self) -> Option<NodeId> {
        self.branch_parent
            .or_else(|| self.branch_summary.as_ref().map(|summary| summary.parent))
    }
    #[must_use]
    pub fn with_branch_connector(mut self, style: impl Into<Option<BranchConnectorStyle>>) -> Self {
        self.branch_connector = style.into();
        self
    }
    #[must_use]
    pub fn with_branch_summary(mut self, summary: impl Into<Option<BranchSummary>>) -> Self {
        self.branch_summary = summary.into();
        self
    }

    #[must_use]
    pub fn new(kind: impl Into<String>, pos: CanvasPoint, data: N) -> Self {
        Self {
            id: NodeId::new(),
            kind: kind.into(),
            pos,
            sizing: NodeSizing::auto(),
            origin: (0.0, 0.0),
            branch_parent: None,
            branch_connector: None,
            branch_summary: None,
            sibling_order: 0,
            branch_side: BranchSide::Auto,
            branch_offset: CanvasPoint::default(),
            branch_layout: None,
            branch_side_locked: false,
            collapsed: false,
            container: None,
            container_collapsed: false,
            extent: NodeExtent::Unbounded,
            expand_container: false,
            is_container: false,
            hidden: false,
            muted: false,
            locked: false,
            connect_handle_sides: None,
            draggable: None,
            selectable: None,
            deletable: None,
            resizable: None,
            z_index: 0,
            data,
        }
    }

    /// Creates a resizable backdrop container/group frame spanning `bounds` at `z_index = -1`.
    #[must_use]
    pub fn container_frame(kind: impl Into<String>, bounds: CanvasRect, data: N) -> Self {
        Self::new(kind, bounds.origin, data)
            .with_fixed_size(bounds.size)
            .with_z_index(-1)
            .with_resizable(true)
            .with_is_container(true)
    }

    #[must_use]
    pub const fn with_id(mut self, id: NodeId) -> Self {
        self.id = id;
        self
    }

    #[must_use]
    pub const fn with_sizing(mut self, sizing: NodeSizing) -> Self {
        self.sizing = sizing;
        self
    }

    #[must_use]
    pub const fn with_fixed_size(mut self, size: CanvasSize) -> Self {
        self.sizing = NodeSizing::fixed_size(size);
        self
    }

    #[must_use]
    pub const fn with_fixed_width(mut self, width: f32) -> Self {
        self.sizing = NodeSizing::fixed_width(width);
        self
    }

    #[must_use]
    pub const fn with_origin(mut self, origin: (f32, f32)) -> Self {
        self.origin = origin;
        self
    }

    #[must_use]
    pub const fn with_branch_parent(mut self, parent: NodeId, sibling_order: i64) -> Self {
        self.branch_parent = Some(parent);
        self.sibling_order = sibling_order;
        self
    }

    #[must_use]
    pub const fn with_sibling_order(mut self, sibling_order: i64) -> Self {
        self.sibling_order = sibling_order;
        self
    }

    #[must_use]
    pub fn with_branch_offset(mut self, offset: CanvasPoint) -> Self {
        self.branch_offset = offset;
        self
    }

    #[must_use]
    pub fn with_branch_layout(mut self, layout: impl Into<Option<BranchLayoutMode>>) -> Self {
        self.branch_layout = layout.into();
        self
    }

    #[must_use]
    pub fn with_branch_side_locked(mut self, side_locked: bool) -> Self {
        self.branch_side_locked = side_locked;
        self
    }

    #[must_use]
    pub const fn with_branch_side(mut self, side: BranchSide) -> Self {
        self.branch_side = side;
        self
    }

    #[must_use]
    pub const fn with_collapsed(mut self, collapsed: bool) -> Self {
        self.collapsed = collapsed;
        self
    }

    #[must_use]
    pub const fn with_container(mut self, container: NodeId) -> Self {
        self.container = Some(container);
        self
    }

    #[must_use]
    pub const fn with_extent(mut self, extent: NodeExtent) -> Self {
        self.extent = extent;
        self
    }

    #[must_use]
    pub const fn with_expand_container(mut self, expand: bool) -> Self {
        self.expand_container = expand;
        self
    }

    #[must_use]
    pub const fn with_is_container(mut self, is_container: bool) -> Self {
        self.is_container = is_container;
        self
    }

    #[must_use]
    pub const fn with_locked(mut self, locked: bool) -> Self {
        self.locked = locked;
        self
    }

    #[must_use]
    pub const fn with_connect_handle_sides(mut self, sides: Option<crate::SideMask>) -> Self {
        self.connect_handle_sides = sides;
        self
    }

    #[must_use]
    pub const fn with_muted(mut self, muted: bool) -> Self {
        self.muted = muted;
        self
    }

    #[must_use]
    pub const fn with_resizable(mut self, resizable: bool) -> Self {
        self.resizable = Some(resizable);
        self
    }

    #[must_use]
    pub const fn with_z_index(mut self, z_index: i32) -> Self {
        self.z_index = z_index;
        self
    }

    /// Computes this node's canvas rectangle given optional measured dimensions and a fallback size.
    #[must_use]
    pub fn rect_with_fallback(
        &self,
        measured: Option<CanvasSize>,
        fallback: CanvasSize,
    ) -> CanvasRect {
        let size = self.sizing.resolve(measured, fallback);
        let origin = normalized_origin(self.origin);
        node_bounds(self.pos, origin, size)
    }
}

/// A directed edge anchored on two nodes, with optional port handles or dynamic perimeter anchors.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Edge<E = ()> {
    pub id: EdgeId,
    pub source: NodeId,
    pub target: NodeId,
    #[serde(default)]
    pub source_anchor: EdgeAnchor,
    #[serde(default)]
    pub target_anchor: EdgeAnchor,
    #[serde(default)]
    pub kind: EdgeKind,
    #[serde(default)]
    pub route: EdgeRoute,
    #[serde(default)]
    pub waypoints: Vec<CanvasPoint>,
    #[serde(default)]
    pub source_marker: EdgeMarkerKind,
    #[serde(default)]
    pub target_marker: EdgeMarkerKind,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "is_auto_label")]
    pub label_placement: EdgeLabelPlacement,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra_labels: Vec<EdgeLabel>,
    #[serde(default)]
    pub hidden: bool,
    #[serde(default)]
    pub selectable: Option<bool>,
    #[serde(default)]
    pub deletable: Option<bool>,
    #[serde(default)]
    pub reconnectable: Option<EdgeReconnectable>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bendable: Option<bool>,
    #[serde(default)]
    pub interaction_width: Option<f32>,
    #[serde(default)]
    pub z_index: Option<i32>,
    pub data: E,
}

impl<E: Default> Edge<E> {
    /// Creates a floating node-to-node flow edge without requiring any ports.
    #[must_use]
    pub fn between_nodes(source: NodeId, target: NodeId) -> Self {
        Self::with_anchors(
            source,
            EdgeAnchor::Floating(FloatingStrategy::NearestSide),
            target,
            EdgeAnchor::Floating(FloatingStrategy::NearestSide),
            E::default(),
        )
    }

    /// Creates a floating cross-reference link (`EdgeKind::Reference`) with a target arrow marker.
    #[must_use]
    pub fn reference(source: NodeId, target: NodeId) -> Self {
        Self::between_nodes(source, target)
            .with_kind(EdgeKind::Reference)
            .with_target_marker(EdgeMarkerKind::Arrow)
    }

    /// Creates a typed port-to-port edge between two owning nodes.
    #[must_use]
    pub fn between_ports(
        source_node: NodeId,
        source_port: PortId,
        target_node: NodeId,
        target_port: PortId,
    ) -> Self {
        Self::with_anchors(
            source_node,
            EdgeAnchor::Port(source_port),
            target_node,
            EdgeAnchor::Port(target_port),
            E::default(),
        )
    }
}

impl<E> Edge<E> {
    #[must_use]
    pub fn with_anchors(
        source: NodeId,
        source_anchor: EdgeAnchor,
        target: NodeId,
        target_anchor: EdgeAnchor,
        data: E,
    ) -> Self {
        Self {
            id: EdgeId::new(),
            source,
            target,
            source_anchor,
            target_anchor,
            kind: EdgeKind::Flow,
            route: EdgeRoute::default(),
            waypoints: Vec::new(),
            source_marker: EdgeMarkerKind::None,
            target_marker: EdgeMarkerKind::Arrow,
            label: None,
            label_placement: EdgeLabelPlacement::Auto,
            extra_labels: Vec::new(),
            hidden: false,
            selectable: None,
            deletable: None,
            reconnectable: None,
            bendable: None,
            interaction_width: None,
            z_index: None,
            data,
        }
    }

    #[must_use]
    pub const fn with_id(mut self, id: EdgeId) -> Self {
        self.id = id;
        self
    }

    #[must_use]
    pub const fn with_kind(mut self, kind: EdgeKind) -> Self {
        self.kind = kind;
        self
    }

    #[must_use]
    pub const fn with_route(mut self, route: EdgeRoute) -> Self {
        self.route = route;
        self
    }

    #[must_use]
    pub fn with_waypoints(mut self, waypoints: Vec<CanvasPoint>) -> Self {
        self.waypoints = waypoints;
        self
    }

    #[must_use]
    pub const fn with_bendable(mut self, bendable: Option<bool>) -> Self {
        self.bendable = bendable;
        self
    }

    #[must_use]
    pub const fn with_source_marker(mut self, marker: EdgeMarkerKind) -> Self {
        self.source_marker = marker;
        self
    }

    #[must_use]
    pub const fn with_target_marker(mut self, marker: EdgeMarkerKind) -> Self {
        self.target_marker = marker;
        self
    }

    #[must_use]
    pub fn with_extra_label(mut self, label: EdgeLabel) -> Self {
        self.extra_labels.push(label);
        self
    }

    #[must_use]
    pub const fn with_label_placement(mut self, placement: EdgeLabelPlacement) -> Self {
        self.label_placement = placement;
        self
    }

    #[must_use]
    pub const fn with_label_progress(self, progress: f32) -> Self {
        self.with_label_placement(EdgeLabelPlacement::along_path(progress))
    }

    #[must_use]
    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }

    #[must_use]
    pub const fn with_z_index(mut self, z_index: i32) -> Self {
        self.z_index = Some(z_index);
        self
    }
}
