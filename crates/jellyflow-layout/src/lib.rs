//! Optional headless layout algorithms for [`jellyflow`].
//!
//! Computes deterministic node placements from any [`jellyflow::GraphSource`] plus optional
//! framework-measured node sizes without mutating the graph document.

#![forbid(unsafe_code)]

mod align;
mod containers;
#[cfg(feature = "dagre")]
mod dugong;
mod flextree;
#[cfg(feature = "force")]
mod force;
mod freeform;
mod mind_map;
mod projection;
#[cfg(feature = "shoal")]
mod shoal;
mod work;

pub use align::{
    DistributeAxis, GroupPadding, NodeAlignment, align_nodes, align_nodes_in_view,
    distribute_nodes, distribute_nodes_in_view, group_bounds_for_nodes, group_bounds_in_view,
};
pub use containers::{
    ContainerFitMode, fit_containers_after_moves, fit_containers_after_moves_with_mode,
    fit_containers_in_view, fit_containers_in_view_with_mode, fit_containers_to_members,
    fit_containers_to_members_with_mode, fit_containers_with_sizes,
    fit_containers_with_sizes_with_mode,
};
pub use flextree::FlexTreeScratch;
#[cfg(feature = "shoal")]
pub use shoal::{
    ObstacleRoutingOptions, ShoalScratch, route_obstacles, route_obstacles_into_changes,
    route_obstacles_into_changes_with_options, route_obstacles_with_options,
};

use std::collections::{BTreeMap, BTreeSet};

use jellyflow::{
    CanvasPoint, CanvasRect, CanvasSize, CanvasView, EdgeId, GraphChange, GraphSource,
    HandlePosition, NodeId, NodeSizing, PortId,
};
use serde::{Deserialize, Serialize};

/// Built-in layout algorithms.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum LayoutAlgorithm {
    /// Shoal compound DAG layout, with an optional Dagre fallback when Shoal is disabled.
    #[default]
    Dag,
    /// Non-layered FlexTree using [`LayoutOptions::direction`].
    TidyTree,
    /// Radial mind-map layout with arc-demand sector allocation.
    RadialMindMap,
    /// Overlap-resolving freeform layout honoring pinned nodes.
    Freeform,
    /// Non-layered variable-size tree using [`LayoutOptions::mindmap_mode`].
    FlexTree,
    /// Branch-aware mindmap using [`LayoutOptions::mindmap_mode`].
    MindMap,
    /// Measured card grid. Requires the `shoal` feature.
    CardGrid,
    /// Dagre-compatible layered layout. Requires the `dagre` feature.
    Dagre,
    /// Compound fCoSE layout. Requires the `force` feature.
    Force,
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

/// Placement mode for a variable-size branch tree.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum MindMapMode {
    #[default]
    Right,
    Left,
    Bilateral,
    TopDown,
    BottomUp,
    IndentOutline,
}

impl From<LayoutDirection> for MindMapMode {
    fn from(direction: LayoutDirection) -> Self {
        match direction {
            LayoutDirection::LeftToRight => Self::Right,
            LayoutDirection::RightToLeft => Self::Left,
            LayoutDirection::TopToBottom => Self::TopDown,
            LayoutDirection::BottomToTop => Self::BottomUp,
        }
    }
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
#[non_exhaustive]
pub struct LayoutOptions {
    pub direction: LayoutDirection,
    pub spacing: LayoutSpacing,
    pub margin: CanvasSize,
    pub default_node_size: CanvasSize,
    /// Optional subset to lay out in its current canvas coordinate frame.
    pub scope: Option<BTreeSet<NodeId>>,
    /// Measured sizes (e.g. from [`jellyflow::CanvasView::measured_node_sizes`]).
    pub node_sizes: BTreeMap<NodeId, CanvasSize>,
    /// Optional normalized port offsets (`0.0..=1.0` along the owning node face) forwarded to
    /// port-aware backends such as Shoal for low-crossing multi-port alignment.
    pub port_ratios: BTreeMap<PortId, f32>,
    /// Fixed positions for `RadialMindMap`, `Freeform`, and `Force`.
    pub pinned_nodes: BTreeSet<NodeId>,
    /// Preserve this node's exact authored position when it participates in layout.
    pub anchor_node: Option<NodeId>,
    pub mindmap_mode: MindMapMode,
    /// Padding applied around members of compound container frames during layout.
    pub group_padding: GroupPadding,
    /// Sizing policy applied by [`LayoutResult::into_fitted_geometry_changes`] (`Tight` or `ExpandOnly`).
    pub container_fit_mode: ContainerFitMode,
    /// Include standalone container frames, which whole-canvas layout normally skips.
    /// Compound backends include membership and edge endpoints automatically.
    pub include_containers: bool,
    /// Root containers in physical swimlane order for the Shoal DAG backend. When set, all
    /// laid-out nodes must belong to these lanes and every root frame must appear once.
    pub swimlane_order: Vec<NodeId>,
    /// Optional work budget for layout and obstacle routing.
    pub max_work_steps: Option<u64>,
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
            port_ratios: BTreeMap::new(),
            pinned_nodes: BTreeSet::new(),
            anchor_node: None,
            mindmap_mode: MindMapMode::default(),
            group_padding: GroupPadding::default(),
            container_fit_mode: ContainerFitMode::default(),
            include_containers: false,
            swimlane_order: Vec::new(),
            max_work_steps: None,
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
    pub const fn with_margin(mut self, margin: CanvasSize) -> Self {
        self.margin = margin;
        self
    }

    #[must_use]
    pub const fn with_default_node_size(mut self, size: CanvasSize) -> Self {
        self.default_node_size = size;
        self
    }

    #[must_use]
    pub fn with_node_sizes(mut self, sizes: BTreeMap<NodeId, CanvasSize>) -> Self {
        self.node_sizes = sizes;
        self
    }

    #[must_use]
    pub fn with_port_ratios(mut self, ratios: BTreeMap<PortId, f32>) -> Self {
        self.port_ratios = ratios;
        self
    }

    /// Populates `node_sizes`, `default_node_size`, and normalized `port_ratios` directly from a
    /// live [`CanvasView`] so multi-port graphs (such as Shader Graphs and Blueprints) automatically
    /// receive exact port-slot awareness during layout.
    #[must_use]
    pub fn from_view<S: GraphSource + ?Sized>(source: &S, view: &CanvasView) -> Self {
        let mut port_ratios = BTreeMap::new();
        source.for_each_node(&mut |node| {
            if node.hidden {
                return;
            }
            let Some(rect) = view.node_rect(source, node.id) else {
                return;
            };
            source.for_each_node_port(node.id, &mut |port| {
                if let Some(geom) = view.port_geometry(port.id) {
                    let ratio = match geom.anchor.position {
                        HandlePosition::Left | HandlePosition::Right => {
                            ((geom.anchor.point.y - rect.origin.y) / rect.size.height.max(1.0))
                                .clamp(0.0, 1.0)
                        }
                        HandlePosition::Top | HandlePosition::Bottom => {
                            ((geom.anchor.point.x - rect.origin.x) / rect.size.width.max(1.0))
                                .clamp(0.0, 1.0)
                        }
                    };
                    if ratio.is_finite() {
                        port_ratios.insert(port.id, ratio);
                    }
                }
            });
        });
        Self {
            default_node_size: view.default_node_size,
            node_sizes: view.measured_node_sizes(),
            port_ratios,
            ..Self::default()
        }
    }

    /// Ergonomic preset for left-to-right multi-port Shader Graph / Blueprint DAG layouts.
    #[must_use]
    pub fn shader_graph<S: GraphSource + ?Sized>(source: &S, view: &CanvasView) -> Self {
        Self::from_view(source, view)
            .with_direction(LayoutDirection::LeftToRight)
            .with_spacing(LayoutSpacing {
                nodesep: 32.0,
                ranksep: 72.0,
                edgesep: 20.0,
            })
    }

    /// Ergonomic preset for variable-height mindmap layouts driven by live measured card sizes.
    #[must_use]
    pub fn mindmap<S: GraphSource + ?Sized>(
        source: &S,
        view: &CanvasView,
        mode: MindMapMode,
    ) -> Self {
        Self::from_view(source, view)
            .with_mindmap_mode(mode)
            .with_spacing(LayoutSpacing {
                nodesep: 34.0,
                ranksep: 86.0,
                edgesep: 22.0,
            })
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

    #[must_use]
    pub const fn with_anchor_node(mut self, node: NodeId) -> Self {
        self.anchor_node = Some(node);
        self
    }

    #[must_use]
    pub const fn with_mindmap_mode(mut self, mode: MindMapMode) -> Self {
        self.mindmap_mode = mode;
        self
    }

    #[must_use]
    pub const fn with_group_padding(mut self, padding: GroupPadding) -> Self {
        self.group_padding = padding;
        self
    }

    #[must_use]
    pub const fn with_container_fit_mode(mut self, mode: ContainerFitMode) -> Self {
        self.container_fit_mode = mode;
        self
    }

    #[must_use]
    pub const fn with_include_containers(mut self, include: bool) -> Self {
        self.include_containers = include;
        self
    }

    #[must_use]
    pub fn with_swimlane_order(mut self, lanes: impl IntoIterator<Item = NodeId>) -> Self {
        self.swimlane_order = lanes.into_iter().collect();
        self
    }

    #[must_use]
    pub const fn with_max_work_steps(mut self, steps: u64) -> Self {
        self.max_work_steps = Some(steps);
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

/// Polyline edge hint in canvas coordinates, including both endpoints.
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutEdgeRoute {
    pub edge: EdgeId,
    pub points: Vec<CanvasPoint>,
}

/// Output of one layout pass.
#[derive(Debug, Default, Clone, PartialEq)]
#[non_exhaustive]
pub struct LayoutResult {
    pub nodes: Vec<LayoutNodePosition>,
    pub edge_routes: Vec<LayoutEdgeRoute>,
    pub bounds: Option<CanvasRect>,
    /// Containers whose dimensions were computed by the backend.
    pub solved_containers: BTreeSet<NodeId>,
}

impl LayoutResult {
    /// Sets node placements, for example when fitting frames around externally laid-out cards.
    #[must_use]
    pub fn with_nodes(mut self, nodes: impl IntoIterator<Item = LayoutNodePosition>) -> Self {
        self.nodes = nodes.into_iter().collect();
        self
    }

    /// Sets edge route hints.
    #[must_use]
    pub fn with_edge_routes(mut self, routes: impl IntoIterator<Item = LayoutEdgeRoute>) -> Self {
        self.edge_routes = routes.into_iter().collect();
        self
    }

    /// Sets the overall bounds, or clears them with `None`.
    #[must_use]
    pub const fn with_bounds(mut self, bounds: Option<CanvasRect>) -> Self {
        self.bounds = bounds;
        self
    }

    /// Marks frames whose dimensions should be applied by [`Self::into_geometry_changes`].
    #[must_use]
    pub fn with_solved_containers(mut self, nodes: impl IntoIterator<Item = NodeId>) -> Self {
        self.solved_containers = nodes.into_iter().collect();
        self
    }

    /// Converts computed positions into a single atomic [`GraphChange::MoveNodes`] edit.
    #[must_use]
    pub fn into_move_change(&self) -> GraphChange {
        GraphChange::MoveNodes(
            self.nodes
                .iter()
                .map(|node| (node.node, node.pos))
                .collect(),
        )
    }

    /// Creates edits that apply positions and adopt solved frame sizes as fixed sizes.
    #[must_use]
    pub fn into_geometry_changes<S: GraphSource + ?Sized>(&self, source: &S) -> Vec<GraphChange> {
        std::iter::once(self.into_move_change())
            .chain(self.nodes.iter().filter_map(|placed| {
                if !self.solved_containers.contains(&placed.node) {
                    return None;
                }
                let node = source.node(placed.node)?;
                let sizing = NodeSizing::fixed(placed.size.width, placed.size.height);
                (node.is_container && node.sizing != sizing).then_some(GraphChange::ResizeNode {
                    node: placed.node,
                    sizing,
                })
            }))
            .collect()
    }

    /// Creates a single deduplicated set of move and resize edits that applies layout positions to
    /// non-container nodes (and empty frames) while fitting occupied container frames tightly
    /// around their laid-out members with `padding`.
    ///
    /// Prefer this over chaining [`Self::into_geometry_changes`] with
    /// [`fit_containers_to_members`] when edges render as curves (such as Shader Graph noodles or
    /// Mindmap branches) rather than orthogonal corridor channels, so each occupied frame receives
    /// at most one move and one symmetric resize edit.
    #[must_use]
    pub fn into_fitted_geometry_changes<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        options: &LayoutOptions,
        padding: GroupPadding,
    ) -> Vec<GraphChange> {
        let mut occupied_containers = BTreeSet::new();
        source.for_each_node(&mut |node| {
            if !node.hidden
                && let Some(parent) = node.container
            {
                occupied_containers.insert(parent);
            }
        });

        let members_only = LayoutResult::default().with_nodes(
            self.nodes
                .iter()
                .copied()
                .filter(|placed| !occupied_containers.contains(&placed.node)),
        );
        let fit_edits = fit_containers_to_members_with_mode(
            source,
            &members_only,
            options,
            padding,
            options.container_fit_mode,
        );

        let mut moves: Vec<(NodeId, CanvasPoint)> = self
            .nodes
            .iter()
            .filter(|placed| !occupied_containers.contains(&placed.node))
            .map(|placed| (placed.node, placed.pos))
            .collect();
        let mut resizes: Vec<GraphChange> = self
            .nodes
            .iter()
            .filter_map(|placed| {
                if occupied_containers.contains(&placed.node)
                    || !self.solved_containers.contains(&placed.node)
                {
                    return None;
                }
                let node = source.node(placed.node)?;
                let sizing = NodeSizing::fixed(placed.size.width, placed.size.height);
                (node.is_container && node.sizing != sizing).then_some(GraphChange::ResizeNode {
                    node: placed.node,
                    sizing,
                })
            })
            .collect();

        for change in fit_edits {
            match change {
                GraphChange::MoveNodes(pairs) => moves.extend(pairs),
                other => resizes.push(other),
            }
        }

        let mut out = Vec::with_capacity(usize::from(!moves.is_empty()) + resizes.len());
        if !moves.is_empty() {
            out.push(GraphChange::MoveNodes(moves));
        }
        out.extend(resizes);
        out
    }
}

/// Layout failure reasons.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[non_exhaustive]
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
    #[error("layout work budget exhausted")]
    WorkBudgetExceeded,
    #[error("layout algorithm failed: {0}")]
    AlgorithmFailed(String),
}

/// Runs `algorithm` on `source` with `options`.
pub fn layout<S: GraphSource + ?Sized>(
    source: &S,
    algorithm: LayoutAlgorithm,
    options: &LayoutOptions,
) -> Result<LayoutResult, LayoutError> {
    match algorithm {
        #[cfg(feature = "shoal")]
        LayoutAlgorithm::Dag => ShoalScratch::default().layout_dag(source, options),
        #[cfg(all(not(feature = "shoal"), feature = "dagre"))]
        LayoutAlgorithm::Dag => solve_layout(source, options, false, dugong::run),
        #[cfg(not(any(feature = "shoal", feature = "dagre")))]
        LayoutAlgorithm::Dag => Err(feature_required("Dag", "shoal or dagre")),
        LayoutAlgorithm::TidyTree | LayoutAlgorithm::FlexTree | LayoutAlgorithm::MindMap => {
            let mode = if algorithm == LayoutAlgorithm::TidyTree {
                options.direction.into()
            } else {
                options.mindmap_mode
            };
            FlexTreeScratch::default().layout_mode(source, options, mode)
        }
        LayoutAlgorithm::RadialMindMap => solve_layout(source, options, false, |input, work| {
            mind_map::run(source, input, work)
        }),
        LayoutAlgorithm::Freeform => solve_layout(source, options, false, freeform::run),
        #[cfg(feature = "shoal")]
        LayoutAlgorithm::CardGrid => solve_layout(source, options, true, shoal::card_grid),
        #[cfg(not(feature = "shoal"))]
        LayoutAlgorithm::CardGrid => Err(feature_required("CardGrid", "shoal")),
        #[cfg(feature = "dagre")]
        LayoutAlgorithm::Dagre => solve_layout(source, options, false, dugong::run),
        #[cfg(not(feature = "dagre"))]
        LayoutAlgorithm::Dagre => Err(feature_required("Dagre", "dagre")),
        #[cfg(feature = "force")]
        LayoutAlgorithm::Force => solve_layout(source, options, true, force::run),
        #[cfg(not(feature = "force"))]
        LayoutAlgorithm::Force => Err(feature_required("Force", "force")),
    }
}

fn solve_layout<S: GraphSource + ?Sized>(
    source: &S,
    options: &LayoutOptions,
    compound: bool,
    solve: impl FnOnce(
        &projection::PreparedInput,
        &mut work::WorkBudget,
    ) -> Result<projection::Placements, LayoutError>,
) -> Result<LayoutResult, LayoutError> {
    let mut work = work::WorkBudget::new(options.max_work_steps);
    let run = projection::PreparedRun::prepare(source, options, compound, &mut work)?;
    let placements = solve(&run.input, &mut work)?;
    run.finish(placements)
}

#[cfg(not(all(feature = "shoal", feature = "dagre", feature = "force")))]
fn feature_required(algorithm: &str, features: &str) -> LayoutError {
    LayoutError::AlgorithmFailed(format!("{algorithm} requires the {features} Cargo feature"))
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

pub fn layout_flex_tree<S: GraphSource + ?Sized>(
    source: &S,
    options: &LayoutOptions,
) -> Result<LayoutResult, LayoutError> {
    layout(source, LayoutAlgorithm::FlexTree, options)
}

pub fn layout_mindmap_tree<S: GraphSource + ?Sized>(
    source: &S,
    options: &LayoutOptions,
) -> Result<LayoutResult, LayoutError> {
    layout(source, LayoutAlgorithm::MindMap, options)
}

pub fn layout_card_grid<S: GraphSource + ?Sized>(
    source: &S,
    options: &LayoutOptions,
) -> Result<LayoutResult, LayoutError> {
    layout(source, LayoutAlgorithm::CardGrid, options)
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
