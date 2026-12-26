//! Serializable graph records, topology, sizing, and validation.

mod branch;
mod edge;
mod graph;
mod ports;
mod records;
mod sizing;
mod summary;
mod validation;

pub use branch::{
    BranchAttachment, BranchAxes, BranchAxis, BranchConnectorStyle, BranchLayoutMode, BranchSide,
    StructuralConnectorMode,
};
pub use edge::{
    EdgeAnchor, EdgeEndpoint, EdgeKind, EdgeLabel, EdgeLabelPlacement, EdgeMarkerKind,
    EdgeReconnectable, EdgeRoute, FloatingStrategy,
};
pub use graph::Graph;
pub use ports::{HandlePosition, Port, PortCapacity, PortDirection};
pub use records::{Edge, Node};
pub(crate) use sizing::node_bounds;
pub use sizing::{
    AxisSize, NodeExtent, NodeSizing, node_bounds_checked, normalized_origin, valid_origin,
};
pub use summary::{BranchSummary, SummaryBracketShape};
pub use validation::GraphValidationError;
