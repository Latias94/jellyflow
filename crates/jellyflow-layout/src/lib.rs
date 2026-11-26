//! Optional headless layout algorithms for [`jellyflow`].
//!
//! Computes deterministic node placements from any [`jellyflow::GraphSource`] plus optional
//! framework-measured node sizes without mutating the graph document.

#![deny(unsafe_code)]

mod align;
mod dugong;
mod freeform;
mod mind_map;
mod projection;
mod tidy_tree;

pub use align::{
    DistributeAxis, GroupPadding, NodeAlignment, align_nodes, distribute_nodes,
    group_bounds_for_nodes,
};

use std::collections::{BTreeMap, BTreeSet};

use jellyflow::{CanvasPoint, CanvasRect, CanvasSize, EdgeId, GraphChange, GraphSource, NodeId};
use serde::{Deserialize, Serialize};

/// Built-in layout algorithms.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayoutAlgorithm {
    /// Layered DAG layout powered by `dugong`.
    #[default]
    Dag,
    /// Deterministic spanning-forest tidy tree layout.
    TidyTree,
    /// Radial mind-map layout with arc-demand sector allocation.
    RadialMindMap,
    /// Overlap-resolving freeform layout honoring pinned nodes.
    Freeform,
}

/// Primary flow direction for directional layout algorithms.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayoutDirection {
    TopToBottom,
    BottomToTop,
    #[default]
    LeftToRight,
    RightToLeft,
}

/// Spacing parameters in canvas units.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LayoutSpacing {
    pub nodesep: f32,
    pub ranksep: f32,
    pub edgesep: f32,
}

impl Default for LayoutSpacing {
    fn default() -> Self {
        Self {
            nodesep: 48.0,
            ranksep: 80.0,
            edgesep: 24.0,
        }
    }
}

/// Flat configuration for a single layout pass.
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutOptions {
    pub direction: LayoutDirection,
    pub spacing: LayoutSpacing,
    pub margin: CanvasSize,
    pub default_node_size: CanvasSize,
    /// Optional subset of nodes to lay out. `None` lays out all visible nodes.
    pub scope: Option<BTreeSet<NodeId>>,
    /// Measured sizes (e.g. from [`jellyflow::CanvasView::measured_node_sizes`]).
    pub node_sizes: BTreeMap<NodeId, CanvasSize>,
    /// Nodes whose current canvas centers should stay anchored (honored by `RadialMindMap` and `Freeform`).
    pub pinned_nodes: BTreeSet<NodeId>,
}

impl Default for LayoutOptions {
    fn default() -> Self {
        Self {
            direction: LayoutDirection::default(),
            spacing: LayoutSpacing::default(),
            margin: CanvasSize::new(32.0, 32.0),
            default_node_size: CanvasSize::new(220.0, 120.0),
            scope: None,
            node_sizes: BTreeMap::new(),
            pinned_nodes: BTreeSet::new(),
        }
    }
}

impl LayoutOptions {
    #[must_use]
    pub const fn with_direction(mut self, direction: LayoutDirection) -> Self {
        self.direction = direction;
        self
    }

    #[must_use]
    pub const fn with_spacing(mut self, spacing: LayoutSpacing) -> Self {
        self.spacing = spacing;
        self
    }

    #[must_use]
    pub fn with_node_sizes(mut self, sizes: BTreeMap<NodeId, CanvasSize>) -> Self {
        self.node_sizes = sizes;
        self
    }

    #[must_use]
    pub fn with_pinned_nodes(mut self, pinned: impl IntoIterator<Item = NodeId>) -> Self {
        self.pinned_nodes = pinned.into_iter().collect();
        self
    }

    #[must_use]
    pub fn with_scope(mut self, nodes: impl IntoIterator<Item = NodeId>) -> Self {
        self.scope = Some(nodes.into_iter().collect());
        self
    }
}

/// Placed position of one node returned by layout.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayoutNodePosition {
    pub node: NodeId,
    pub pos: CanvasPoint,
    pub center: CanvasPoint,
    pub size: CanvasSize,
}

/// Optional polyline edge hint emitted by layered layout.
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutEdgeRoute {
    pub edge: EdgeId,
    pub points: Vec<CanvasPoint>,
}

/// Output of one layout pass.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct LayoutResult {
    pub nodes: Vec<LayoutNodePosition>,
    pub edge_routes: Vec<LayoutEdgeRoute>,
    pub bounds: Option<CanvasRect>,
}

impl LayoutResult {
    /// Converts computed positions into a single atomic [`GraphChange::MoveNodes`] edit.
    #[must_use]
    pub fn into_move_change(&self) -> GraphChange {
        GraphChange::MoveNodes(self.nodes.iter().map(|n| (n.node, n.pos)).collect())
    }
}

/// Layout failure reasons.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum LayoutError {
    #[error("invalid layout options: {0}")]
    InvalidOptions(&'static str),
    #[error("node {0} has invalid geometry")]
    InvalidNodeGeometry(NodeId),
    #[error("missing node position for {0}")]
    MissingNodePosition(NodeId),
    #[error("could not resolve overlap for node {0}")]
    UnresolvedOverlap(NodeId),
    #[error("layout produced non-finite bounds")]
    InvalidBounds,
    #[error("layout algorithm failed: {0}")]
    AlgorithmFailed(String),
}

/// Runs `algorithm` on `source` with `options`.
pub fn layout<S: GraphSource + ?Sized>(
    source: &S,
    algorithm: LayoutAlgorithm,
    options: &LayoutOptions,
) -> Result<LayoutResult, LayoutError> {
    let run = projection::PreparedRun::prepare(source, options)?;
    let placements = match algorithm {
        LayoutAlgorithm::Dag => dugong::run(&run.input)?,
        LayoutAlgorithm::TidyTree => tidy_tree::run(&run.input)?,
        LayoutAlgorithm::RadialMindMap => mind_map::run(&run.input)?,
        LayoutAlgorithm::Freeform => freeform::run(&run.input)?,
    };
    run.finish(placements)
}

pub fn layout_dag<S: GraphSource + ?Sized>(
    source: &S,
    options: &LayoutOptions,
) -> Result<LayoutResult, LayoutError> {
    layout(source, LayoutAlgorithm::Dag, options)
}

pub fn layout_tidy_tree<S: GraphSource + ?Sized>(
    source: &S,
    options: &LayoutOptions,
) -> Result<LayoutResult, LayoutError> {
    layout(source, LayoutAlgorithm::TidyTree, options)
}

pub fn layout_mind_map<S: GraphSource + ?Sized>(
    source: &S,
    options: &LayoutOptions,
) -> Result<LayoutResult, LayoutError> {
    layout(source, LayoutAlgorithm::RadialMindMap, options)
}

pub fn layout_freeform<S: GraphSource + ?Sized>(
    source: &S,
    options: &LayoutOptions,
) -> Result<LayoutResult, LayoutError> {
    layout(source, LayoutAlgorithm::Freeform, options)
}
