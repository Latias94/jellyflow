use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::geometry::{CanvasPoint, CanvasRect, CanvasSize};
use crate::ids::{EdgeId, GraphId, NodeId, PortId};

/// Port connection direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PortDirection {
    In,
    Out,
}

/// Port connection capacity.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PortCapacity {
    /// At most one connected edge; connecting a new edge may replace the existing one depending on policy.
    Single,
    /// Arbitrary number of connected edges.
    #[default]
    Multi,
}

impl PortCapacity {
    #[must_use]
    pub const fn default_for_direction(direction: PortDirection) -> Self {
        match direction {
            PortDirection::In => Self::Single,
            PortDirection::Out => Self::Multi,
        }
    }
}

/// Side of a node or port handle where an edge attaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HandlePosition {
    Top,
    Right,
    Bottom,
    Left,
}

impl HandlePosition {
    #[must_use]
    pub const fn fallback_for_direction(direction: PortDirection) -> Self {
        match direction {
            PortDirection::In => Self::Left,
            PortDirection::Out => Self::Right,
        }
    }
}

/// One end of an edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EdgeEndpoint {
    Source,
    Target,
}

/// Which endpoints of an edge may be interactively reconnected.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EdgeReconnectable {
    #[default]
    Both,
    None,
    SourceOnly,
    TargetOnly,
}

impl EdgeReconnectable {
    #[must_use]
    pub const fn allows(self, endpoint: EdgeEndpoint) -> bool {
        match (self, endpoint) {
            (Self::Both, _) => true,
            (Self::None, _) => false,
            (Self::SourceOnly, EdgeEndpoint::Source) => true,
            (Self::TargetOnly, EdgeEndpoint::Target) => true,
            _ => false,
        }
    }
}

/// Visual routing style for an edge.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EdgeRoute {
    Straight,
    Bezier {
        #[serde(default = "default_bezier_curvature")]
        curvature: f32,
    },
    Orthogonal {
        #[serde(default = "default_orthogonal_offset")]
        offset: f32,
        #[serde(default = "default_step_position")]
        step_position: f32,
        #[serde(default)]
        center: Option<CanvasPoint>,
    },
    SmoothStep {
        #[serde(default = "default_orthogonal_offset")]
        offset: f32,
        #[serde(default = "default_step_position")]
        step_position: f32,
        #[serde(default = "default_smooth_step_radius")]
        border_radius: f32,
        #[serde(default)]
        center: Option<CanvasPoint>,
    },
}

const fn default_bezier_curvature() -> f32 {
    EdgeRoute::DEFAULT_BEZIER_CURVATURE
}

const fn default_orthogonal_offset() -> f32 {
    EdgeRoute::DEFAULT_ORTHOGONAL_OFFSET
}

const fn default_step_position() -> f32 {
    EdgeRoute::DEFAULT_STEP_POSITION
}

const fn default_smooth_step_radius() -> f32 {
    EdgeRoute::DEFAULT_SMOOTH_STEP_RADIUS
}

impl EdgeRoute {
    pub const DEFAULT_BEZIER_CURVATURE: f32 = 0.25;
    pub const DEFAULT_ORTHOGONAL_OFFSET: f32 = 20.0;
    pub const DEFAULT_STEP_POSITION: f32 = 0.5;
    pub const DEFAULT_SMOOTH_STEP_RADIUS: f32 = 5.0;

    #[must_use]
    pub const fn bezier() -> Self {
        Self::Bezier {
            curvature: Self::DEFAULT_BEZIER_CURVATURE,
        }
    }

    #[must_use]
    pub const fn smooth_step() -> Self {
        Self::SmoothStep {
            offset: Self::DEFAULT_ORTHOGONAL_OFFSET,
            step_position: Self::DEFAULT_STEP_POSITION,
            border_radius: Self::DEFAULT_SMOOTH_STEP_RADIUS,
            center: None,
        }
    }

    #[must_use]
    pub const fn orthogonal() -> Self {
        Self::Orthogonal {
            offset: Self::DEFAULT_ORTHOGONAL_OFFSET,
            step_position: Self::DEFAULT_STEP_POSITION,
            center: None,
        }
    }

    /// Returns `true` for orthogonal and smooth-step routes that support an interactive midpoint
    /// bend handle (`center`).
    #[must_use]
    pub const fn supports_bend_handle(self) -> bool {
        matches!(self, Self::Orthogonal { .. } | Self::SmoothStep { .. })
    }

    /// Returns the explicit custom midpoint center, if set on an orthogonal or smooth-step route.
    #[must_use]
    pub const fn center(self) -> Option<CanvasPoint> {
        match self {
            Self::Orthogonal { center, .. } | Self::SmoothStep { center, .. } => center,
            Self::Straight | Self::Bezier { .. } => None,
        }
    }

    /// Returns `true` when all numeric parameters of this route are finite and within valid ranges.
    #[must_use]
    pub fn is_valid(self) -> bool {
        match self {
            Self::Straight => true,
            Self::Bezier { curvature } => curvature.is_finite() && curvature >= 0.0,
            Self::Orthogonal {
                offset,
                step_position,
                center,
            } => {
                offset.is_finite()
                    && offset >= 0.0
                    && step_position.is_finite()
                    && (0.0..=1.0).contains(&step_position)
                    && center.is_none_or(CanvasPoint::is_finite)
            }
            Self::SmoothStep {
                offset,
                step_position,
                border_radius,
                center,
            } => {
                offset.is_finite()
                    && offset >= 0.0
                    && step_position.is_finite()
                    && (0.0..=1.0).contains(&step_position)
                    && border_radius.is_finite()
                    && border_radius >= 0.0
                    && center.is_none_or(CanvasPoint::is_finite)
            }
        }
    }

    /// Returns a copy of this route with its optional midpoint `center` updated (no-op for
    /// `Straight` and `Bezier`).
    #[must_use]
    pub const fn with_center(self, center: Option<CanvasPoint>) -> Self {
        match self {
            Self::Orthogonal {
                offset,
                step_position,
                ..
            } => Self::Orthogonal {
                offset,
                step_position,
                center,
            },
            Self::SmoothStep {
                offset,
                step_position,
                border_radius,
                ..
            } => Self::SmoothStep {
                offset,
                step_position,
                border_radius,
                center,
            },
            other => other,
        }
    }
}

impl Default for EdgeRoute {
    fn default() -> Self {
        Self::bezier()
    }
}

/// A real graph port belonging to a node, with generic application metadata `P`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Port<P = ()> {
    pub id: PortId,
    pub node: NodeId,
    /// Stable node-local key (e.g. `"a"`, `"result"`, `"branch_0"`).
    pub key: String,
    pub direction: PortDirection,
    pub capacity: PortCapacity,
    #[serde(default)]
    pub side: Option<HandlePosition>,
    /// Application-owned port metadata (type tags, default value, UI hints).
    pub data: P,
}

impl<P: Default> Port<P> {
    #[must_use]
    pub fn new(node: NodeId, key: impl Into<String>, direction: PortDirection) -> Self {
        Self::with_data(node, key, direction, P::default())
    }
}

impl<P> Port<P> {
    #[must_use]
    pub fn with_data(
        node: NodeId,
        key: impl Into<String>,
        direction: PortDirection,
        data: P,
    ) -> Self {
        Self {
            id: PortId::new(),
            node,
            key: key.into(),
            direction,
            capacity: PortCapacity::default_for_direction(direction),
            side: None,
            data,
        }
    }

    #[must_use]
    pub const fn with_id(mut self, id: PortId) -> Self {
        self.id = id;
        self
    }

    #[must_use]
    pub const fn with_capacity(mut self, capacity: PortCapacity) -> Self {
        self.capacity = capacity;
        self
    }

    #[must_use]
    pub const fn with_side(mut self, side: HandlePosition) -> Self {
        self.side = Some(side);
        self
    }

    #[must_use]
    pub fn resolved_side(&self) -> HandlePosition {
        self.side
            .unwrap_or_else(|| HandlePosition::fallback_for_direction(self.direction))
    }
}

/// A graph node with generic application payload `N`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Node<N = ()> {
    pub id: NodeId,
    /// Open application-defined kind identifier (e.g. `"shader.multiply"`, `"workflow.llm"`).
    pub kind: String,
    pub pos: CanvasPoint,
    /// Optional explicit authored size. `None` lets the UI framework auto-size the node.
    #[serde(default)]
    pub size: Option<CanvasSize>,
    /// Normalized anchor origin in `[0.0, 1.0]` (`(0.0, 0.0)` = top-left).
    #[serde(default)]
    pub origin: (f32, f32),
    #[serde(default)]
    pub hidden: bool,
    #[serde(default)]
    pub draggable: Option<bool>,
    #[serde(default)]
    pub selectable: Option<bool>,
    #[serde(default)]
    pub deletable: Option<bool>,
    #[serde(default)]
    pub resizable: Option<bool>,
    /// Layer band (`< 0` = backdrop group/comment frames rendered behind resting edges and normal
    /// nodes; `0` = standard nodes; `> 0` = foreground annotations).
    #[serde(default)]
    pub z_index: i32,
    /// Marks this node as a spatial group/comment frame: dragging it carries draggable nodes with
    /// strictly higher `z_index` whose centers lie inside its bounds.
    #[serde(default)]
    pub group: bool,
    pub data: N,
}

impl<N> Node<N> {
    #[must_use]
    pub fn new(kind: impl Into<String>, pos: CanvasPoint, data: N) -> Self {
        Self {
            id: NodeId::new(),
            kind: kind.into(),
            pos,
            size: None,
            origin: (0.0, 0.0),
            hidden: false,
            draggable: None,
            selectable: None,
            deletable: None,
            resizable: None,
            z_index: 0,
            group: false,
            data,
        }
    }

    /// Creates a resizable backdrop group/comment frame spanning `bounds` at `z_index = -1`.
    #[must_use]
    pub fn group_frame(kind: impl Into<String>, bounds: CanvasRect, data: N) -> Self {
        Self::new(kind, bounds.origin, data)
            .with_size(bounds.size)
            .with_z_index(-1)
            .with_resizable(true)
            .with_group(true)
    }

    #[must_use]
    pub const fn with_id(mut self, id: NodeId) -> Self {
        self.id = id;
        self
    }

    #[must_use]
    pub const fn with_size(mut self, size: CanvasSize) -> Self {
        self.size = Some(size);
        self
    }

    #[must_use]
    pub const fn with_origin(mut self, origin: (f32, f32)) -> Self {
        self.origin = origin;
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

    #[must_use]
    pub const fn with_group(mut self, group: bool) -> Self {
        self.group = group;
        self
    }

    /// Computes this node's canvas rectangle given a fallback size when `self.size` is `None`.
    #[must_use]
    pub fn rect_with_fallback(&self, fallback: CanvasSize) -> CanvasRect {
        let size = self.size.unwrap_or(fallback);
        let origin = normalized_origin(self.origin);
        CanvasRect::new(
            CanvasPoint::new(
                self.pos.x - size.width * origin.0,
                self.pos.y - size.height * origin.1,
            ),
            size,
        )
    }
}

/// A directed edge connecting two real graph ports, with generic payload `E`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Edge<E = ()> {
    pub id: EdgeId,
    pub from: PortId,
    pub to: PortId,
    #[serde(default)]
    pub route: EdgeRoute,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub hidden: bool,
    #[serde(default)]
    pub selectable: Option<bool>,
    #[serde(default)]
    pub deletable: Option<bool>,
    #[serde(default)]
    pub reconnectable: Option<EdgeReconnectable>,
    #[serde(default)]
    pub interaction_width: Option<f32>,
    pub data: E,
}

impl<E: Default> Edge<E> {
    #[must_use]
    pub fn new(from: PortId, to: PortId) -> Self {
        Self::with_data(from, to, E::default())
    }
}

impl<E> Edge<E> {
    #[must_use]
    pub fn with_data(from: PortId, to: PortId, data: E) -> Self {
        Self {
            id: EdgeId::new(),
            from,
            to,
            route: EdgeRoute::default(),
            label: None,
            hidden: false,
            selectable: None,
            deletable: None,
            reconnectable: None,
            interaction_width: None,
            data,
        }
    }

    #[must_use]
    pub const fn with_id(mut self, id: EdgeId) -> Self {
        self.id = id;
        self
    }

    #[must_use]
    pub const fn with_route(mut self, route: EdgeRoute) -> Self {
        self.route = route;
        self
    }

    #[must_use]
    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }
}

/// Portable, serializable node-graph document with typed node, edge, and port payloads.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Graph<N = (), E = (), P = ()> {
    pub id: GraphId,
    pub nodes: BTreeMap<NodeId, Node<N>>,
    pub ports: BTreeMap<PortId, Port<P>>,
    pub edges: BTreeMap<EdgeId, Edge<E>>,
}

impl<N, E, P> Default for Graph<N, E, P> {
    fn default() -> Self {
        Self::new()
    }
}

impl<N, E, P> Graph<N, E, P> {
    #[must_use]
    pub fn new() -> Self {
        Self::with_id(GraphId::new())
    }

    #[must_use]
    pub fn with_id(id: GraphId) -> Self {
        Self {
            id,
            nodes: BTreeMap::new(),
            ports: BTreeMap::new(),
            edges: BTreeMap::new(),
        }
    }

    /// Inserts or replaces a node and returns its ID.
    pub fn add_node(&mut self, node: Node<N>) -> NodeId {
        let id = node.id;
        self.nodes.insert(id, node);
        id
    }

    /// Inserts or replaces a port and returns its ID.
    pub fn add_port(&mut self, port: Port<P>) -> PortId {
        let id = port.id;
        self.ports.insert(id, port);
        id
    }

    /// Inserts or replaces an edge and returns its ID.
    pub fn add_edge(&mut self, edge: Edge<E>) -> EdgeId {
        let id = edge.id;
        self.edges.insert(id, edge);
        id
    }

    /// Removes a node along with all of its ports and incident edges.
    pub fn remove_node(&mut self, id: NodeId) -> Option<Node<N>> {
        let removed = self.nodes.remove(&id)?;
        let port_ids: BTreeSet<PortId> = self
            .ports
            .values()
            .filter(|port| port.node == id)
            .map(|port| port.id)
            .collect();
        self.ports.retain(|pid, _| !port_ids.contains(pid));
        self.edges
            .retain(|_, edge| !port_ids.contains(&edge.from) && !port_ids.contains(&edge.to));
        Some(removed)
    }

    /// Removes a port and any edges connected to it.
    pub fn remove_port(&mut self, id: PortId) -> Option<Port<P>> {
        let removed = self.ports.remove(&id)?;
        self.edges
            .retain(|_, edge| edge.from != id && edge.to != id);
        Some(removed)
    }

    /// Removes a single edge.
    pub fn remove_edge(&mut self, id: EdgeId) -> Option<Edge<E>> {
        self.edges.remove(&id)
    }

    /// Iterates all ports owned by a node.
    pub fn node_ports(&self, node: NodeId) -> impl Iterator<Item = &Port<P>> {
        self.ports.values().filter(move |port| port.node == node)
    }

    /// Looks up a node's port by its node-local string key.
    #[must_use]
    pub fn find_port(&self, node: NodeId, key: &str) -> Option<&Port<P>> {
        self.ports
            .values()
            .find(|port| port.node == node && port.key == key)
    }

    /// Validates structural and numeric integrity of the graph.
    pub fn validate(&self) -> Result<(), Vec<GraphValidationError>> {
        let mut errors = Vec::new();

        for (&id, node) in &self.nodes {
            if node.id != id {
                errors.push(GraphValidationError::NodeIdMismatch {
                    key: id,
                    embedded: node.id,
                });
            }
            if !node.pos.is_finite() {
                errors.push(GraphValidationError::NonFiniteNodePosition(id));
            }
            if let Some(size) = node.size
                && !size.is_positive_finite()
            {
                errors.push(GraphValidationError::InvalidNodeSize(id));
            }
            if !valid_origin(node.origin) {
                errors.push(GraphValidationError::InvalidNodeOrigin(id));
            }
        }

        let mut seen_port_keys: BTreeSet<(NodeId, &str)> = BTreeSet::new();
        for (&id, port) in &self.ports {
            if port.id != id {
                errors.push(GraphValidationError::PortIdMismatch {
                    key: id,
                    embedded: port.id,
                });
            }
            if !self.nodes.contains_key(&port.node) {
                errors.push(GraphValidationError::MissingPortOwner {
                    port: id,
                    node: port.node,
                });
            }
            if port.key.trim().is_empty() {
                errors.push(GraphValidationError::EmptyPortKey(id));
            } else if !seen_port_keys.insert((port.node, port.key.as_str())) {
                errors.push(GraphValidationError::DuplicatePortKey {
                    node: port.node,
                    key: port.key.clone(),
                });
            }
        }

        for (&id, edge) in &self.edges {
            if edge.id != id {
                errors.push(GraphValidationError::EdgeIdMismatch {
                    key: id,
                    embedded: edge.id,
                });
            }
            if !self.ports.contains_key(&edge.from) {
                errors.push(GraphValidationError::MissingEdgeSource {
                    edge: id,
                    port: edge.from,
                });
            }
            if !self.ports.contains_key(&edge.to) {
                errors.push(GraphValidationError::MissingEdgeTarget {
                    edge: id,
                    port: edge.to,
                });
            }
            if let Some(width) = edge.interaction_width
                && (!width.is_finite() || width <= 0.0)
            {
                errors.push(GraphValidationError::InvalidEdgeInteractionWidth(id));
            }
            if !edge.route.is_valid() {
                errors.push(GraphValidationError::InvalidEdgeRoute(id));
            }
        }

        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }
}

/// Structural or numeric integrity error reported by [`Graph::validate`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GraphValidationError {
    #[error("node map key {key} does not match embedded node id {embedded}")]
    NodeIdMismatch { key: NodeId, embedded: NodeId },
    #[error("node {0} has non-finite position")]
    NonFiniteNodePosition(NodeId),
    #[error("node {0} has non-positive or non-finite size")]
    InvalidNodeSize(NodeId),
    #[error("node {0} has invalid origin outside [0.0, 1.0]")]
    InvalidNodeOrigin(NodeId),
    #[error("port map key {key} does not match embedded port id {embedded}")]
    PortIdMismatch { key: PortId, embedded: PortId },
    #[error("port {port} references missing owner node {node}")]
    MissingPortOwner { port: PortId, node: NodeId },
    #[error("port {0} has an empty key")]
    EmptyPortKey(PortId),
    #[error("node {node} has duplicate port key {key:?}")]
    DuplicatePortKey { node: NodeId, key: String },
    #[error("edge map key {key} does not match embedded edge id {embedded}")]
    EdgeIdMismatch { key: EdgeId, embedded: EdgeId },
    #[error("edge {edge} references missing source port {port}")]
    MissingEdgeSource { edge: EdgeId, port: PortId },
    #[error("edge {edge} references missing target port {port}")]
    MissingEdgeTarget { edge: EdgeId, port: PortId },
    #[error("edge {0} has invalid interaction width")]
    InvalidEdgeInteractionWidth(EdgeId),
    #[error("edge {0} has invalid route parameters")]
    InvalidEdgeRoute(EdgeId),
}

#[must_use]
pub fn valid_origin(origin: (f32, f32)) -> bool {
    origin.0.is_finite()
        && origin.1.is_finite()
        && (0.0..=1.0).contains(&origin.0)
        && (0.0..=1.0).contains(&origin.1)
}

#[must_use]
pub fn normalized_origin(origin: (f32, f32)) -> (f32, f32) {
    (
        if origin.0.is_finite() {
            origin.0.clamp(0.0, 1.0)
        } else {
            0.0
        },
        if origin.1.is_finite() {
            origin.1.clamp(0.0, 1.0)
        } else {
            0.0
        },
    )
}
