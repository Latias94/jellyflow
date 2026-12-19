use std::collections::BTreeSet;

use jellyflow::{CanvasSize, NodeId};
use serde::{Deserialize, Serialize};

use crate::{ContainerFitOptions, GroupPadding, LayoutGeometry};

const DEFAULT_MARGIN: CanvasSize = CanvasSize::new(32.0, 32.0);

/// Explicit solver selection. Optional backends report [`crate::LayoutError::BackendUnavailable`]
/// when their Cargo feature is disabled.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum LayoutAlgorithm {
    Tree(TreeOptions),
    Radial(RadialOptions),
    Freeform(FreeformOptions),
    /// Compound layered layout. Requires the `shoal` feature.
    Shoal(ShoalOptions),
    /// Measured card grid. Requires the `shoal` feature.
    Grid(GridOptions),
    /// Classic layered layout. Requires the `dagre` feature.
    Dagre(DagreOptions),
    /// Compound fCoSE layout. Requires the `force` feature.
    Force(ForceOptions),
}

impl Default for LayoutAlgorithm {
    fn default() -> Self {
        Self::Tree(TreeOptions::default())
    }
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
pub enum TreeMode {
    #[default]
    Right,
    Left,
    Bilateral,
    TopDown,
    BottomUp,
    IndentOutline,
}

impl From<LayoutDirection> for TreeMode {
    fn from(direction: LayoutDirection) -> Self {
        match direction {
            LayoutDirection::LeftToRight => Self::Right,
            LayoutDirection::RightToLeft => Self::Left,
            LayoutDirection::TopToBottom => Self::TopDown,
            LayoutDirection::BottomToTop => Self::BottomUp,
        }
    }
}

/// Source of parent-child relationships for tree and radial placement.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum TreeSource {
    /// Use authored branch parents and sibling order.
    #[default]
    BranchHierarchy,
    /// Infer a forest from flow edges in components without authored branch links.
    BranchWithFlowFallback,
}

/// How to position independent trees on the canvas.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum TreeForestPolicy {
    #[default]
    PackComponents,
    /// Keep each root at its authored position unless a descendant is anchored.
    PreserveRootPositions,
}

/// Which children of a bilateral root may change wings during layout.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum BilateralBalancePolicy {
    /// Balance only children without a concrete side.
    #[default]
    KeepExistingSide,
    /// Preserve only locked concrete sides.
    RebalanceUnlocked,
    RebalanceAll,
}

/// Non-layered tree placement with variable node sizes. All distances are in canvas units.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct TreeOptions {
    pub mode: TreeMode,
    pub forest_policy: TreeForestPolicy,
    pub balance_policy: BilateralBalancePolicy,
    /// Apply authored subtree displacements after contour placement.
    pub apply_branch_offsets: bool,
    pub source: TreeSource,
    pub node_gap: f32,
    /// Separation along the growth axis, or indentation in [`TreeMode::IndentOutline`].
    pub rank_gap: f32,
    pub summary_gap: f32,
    pub component_gap: f32,
    pub margin: CanvasSize,
    /// Include container frames in whole-canvas placement.
    pub include_containers: bool,
}

impl Default for TreeOptions {
    fn default() -> Self {
        Self::new(TreeMode::default())
    }
}

impl TreeOptions {
    #[must_use]
    pub const fn new(mode: TreeMode) -> Self {
        Self {
            mode,
            forest_policy: TreeForestPolicy::PackComponents,
            balance_policy: BilateralBalancePolicy::KeepExistingSide,
            apply_branch_offsets: true,
            source: TreeSource::BranchHierarchy,
            node_gap: 48.0,
            rank_gap: 80.0,
            summary_gap: 36.0,
            component_gap: 24.0,
            margin: DEFAULT_MARGIN,
            include_containers: false,
        }
    }

    #[must_use]
    pub const fn with_source(mut self, source: TreeSource) -> Self {
        self.source = source;
        self
    }

    #[must_use]
    pub const fn with_forest_policy(mut self, policy: TreeForestPolicy) -> Self {
        self.forest_policy = policy;
        self
    }

    #[must_use]
    pub const fn with_balance_policy(mut self, policy: BilateralBalancePolicy) -> Self {
        self.balance_policy = policy;
        self
    }

    #[must_use]
    pub const fn with_apply_branch_offsets(mut self, enabled: bool) -> Self {
        self.apply_branch_offsets = enabled;
        self
    }

    #[must_use]
    pub const fn with_summary_gap(mut self, gap: f32) -> Self {
        self.summary_gap = gap;
        self
    }

    #[must_use]
    pub const fn with_gaps(mut self, node_gap: f32, rank_gap: f32) -> Self {
        self.node_gap = node_gap;
        self.rank_gap = rank_gap;
        self
    }
}

/// Radial mindmap placement with sectors sized from each subtree's arc demand.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct RadialOptions {
    /// Direction at which the first angular sector starts.
    pub direction: LayoutDirection,
    pub source: TreeSource,
    pub node_gap: f32,
    pub rank_gap: f32,
    pub component_gap: f32,
    pub margin: CanvasSize,
    pub include_containers: bool,
}

impl Default for RadialOptions {
    fn default() -> Self {
        let tree = TreeOptions::default();
        Self {
            direction: LayoutDirection::default(),
            source: tree.source,
            node_gap: tree.node_gap,
            rank_gap: tree.rank_gap,
            component_gap: tree.component_gap,
            margin: tree.margin,
            include_containers: tree.include_containers,
        }
    }
}

impl RadialOptions {
    #[must_use]
    pub const fn with_direction(mut self, direction: LayoutDirection) -> Self {
        self.direction = direction;
        self
    }

    #[must_use]
    pub const fn with_source(mut self, source: TreeSource) -> Self {
        self.source = source;
        self
    }
}

/// Overlap resolution in the graph's authored coordinate frame.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct FreeformOptions {
    /// Direction in which movable nodes are pushed out of overlaps.
    pub direction: LayoutDirection,
    pub node_gap: f32,
    pub include_containers: bool,
}

impl Default for FreeformOptions {
    fn default() -> Self {
        Self {
            direction: LayoutDirection::default(),
            node_gap: LayoutSpacing::default().nodesep,
            include_containers: false,
        }
    }
}

/// Spacing for layered and grid placement in canvas units.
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

/// Shoal compound DAG placement, including optional swimlanes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ShoalOptions {
    pub direction: LayoutDirection,
    pub spacing: LayoutSpacing,
    pub margin: CanvasSize,
    /// Include standalone, unconnected frames in whole-canvas placement.
    pub include_containers: bool,
    /// Add missing branch links as solver-only DAG edges.
    #[serde(default)]
    pub include_branch_hierarchy: bool,
    /// Physical order of distinct root lanes. When set, it must cover every root frame, and each
    /// participating card must belong to a lane.
    pub swimlane_order: Vec<NodeId>,
}

impl Default for ShoalOptions {
    fn default() -> Self {
        Self {
            direction: LayoutDirection::default(),
            spacing: LayoutSpacing::default(),
            margin: DEFAULT_MARGIN,
            include_containers: false,
            include_branch_hierarchy: false,
            swimlane_order: Vec::new(),
        }
    }
}

impl ShoalOptions {
    #[must_use]
    pub const fn with_include_branch_hierarchy(mut self, enabled: bool) -> Self {
        self.include_branch_hierarchy = enabled;
        self
    }

    #[must_use]
    pub fn with_swimlane_order(mut self, lanes: impl IntoIterator<Item = NodeId>) -> Self {
        self.swimlane_order = lanes.into_iter().collect();
        self
    }
}

/// Shoal grid placement for measured cards and their containers.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct GridOptions {
    pub direction: LayoutDirection,
    pub spacing: LayoutSpacing,
    pub margin: CanvasSize,
    pub include_containers: bool,
}

impl Default for GridOptions {
    fn default() -> Self {
        Self {
            direction: LayoutDirection::default(),
            spacing: LayoutSpacing::default(),
            margin: DEFAULT_MARGIN,
            include_containers: false,
        }
    }
}

/// Dagre layered placement.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct DagreOptions {
    pub direction: LayoutDirection,
    pub spacing: LayoutSpacing,
    pub margin: CanvasSize,
    pub include_containers: bool,
}

impl Default for DagreOptions {
    fn default() -> Self {
        Self {
            direction: LayoutDirection::default(),
            spacing: LayoutSpacing::default(),
            margin: DEFAULT_MARGIN,
            include_containers: false,
        }
    }
}

/// Force-directed placement for cards and compound containers.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ForceOptions {
    /// Preferred push direction when resolving overlaps around pinned cards.
    pub direction: LayoutDirection,
    pub node_gap: f32,
    pub ideal_edge_length: f32,
    pub margin: CanvasSize,
    pub include_containers: bool,
}

impl Default for ForceOptions {
    fn default() -> Self {
        let spacing = LayoutSpacing::default();
        Self {
            direction: LayoutDirection::default(),
            node_gap: spacing.nodesep,
            ideal_edge_length: spacing.ranksep,
            margin: DEFAULT_MARGIN,
            include_containers: false,
        }
    }
}

/// Which visible nodes may participate in placement.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum LayoutScope {
    #[default]
    All,
    /// An explicit set of nodes, in its authored coordinate frame.
    Nodes(BTreeSet<NodeId>),
    /// The given roots and their authored branch descendants, in their authored coordinate frame.
    /// Branch scope follows branch parents regardless of the algorithm's edge handling.
    Branches(Vec<NodeId>),
}

impl LayoutScope {
    #[must_use]
    pub fn nodes(nodes: impl IntoIterator<Item = NodeId>) -> Self {
        Self::Nodes(nodes.into_iter().collect())
    }
}

/// Placement and frame fitting constraints for a layout pass.
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct LayoutConstraints {
    /// Pins keep authored positions, and pinned containers keep their bounds. Radial, Freeform,
    /// and Force support arbitrary pins. Tree supports component roots. Other solvers return
    /// [`crate::LayoutError::UnsupportedPin`]
    /// for a participating pin. Pins outside the placement scope still protect frames during fitting.
    pub pinned_nodes: BTreeSet<NodeId>,
    /// Keep this exact authored position. A frame used as an anchor can grow around that position.
    pub anchor_node: Option<NodeId>,
    /// Padding used by compound solvers.
    pub group_padding: GroupPadding,
    /// Default fitting policy when applying a result with container sizes enabled. An explicit
    /// [`crate::LayoutApplyOptions::fitted`] takes precedence.
    pub container_fit: Option<ContainerFitOptions>,
}

impl LayoutConstraints {
    #[must_use]
    pub fn with_pinned_nodes(mut self, nodes: impl IntoIterator<Item = NodeId>) -> Self {
        self.pinned_nodes = nodes.into_iter().collect();
        self
    }

    #[must_use]
    pub const fn with_anchor_node(mut self, node: NodeId) -> Self {
        self.anchor_node = Some(node);
        self
    }

    #[must_use]
    pub const fn with_group_padding(mut self, padding: GroupPadding) -> Self {
        self.group_padding = padding;
        self
    }

    #[must_use]
    pub fn with_container_fit(mut self, options: ContainerFitOptions) -> Self {
        self.container_fit = Some(options);
        self
    }
}

/// Optional limit on work charged by projection and the selected solver or router.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct LayoutBudget {
    pub max_work_steps: Option<u64>,
}

impl LayoutBudget {
    #[must_use]
    pub const fn steps(max_work_steps: u64) -> Self {
        Self {
            max_work_steps: Some(max_work_steps),
        }
    }
}

/// Inputs for one layout pass. The default is a right-facing branch tree.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct LayoutRequest {
    pub algorithm: LayoutAlgorithm,
    pub geometry: LayoutGeometry,
    pub scope: LayoutScope,
    pub constraints: LayoutConstraints,
    pub budget: LayoutBudget,
    /// Emit route hints. Hierarchy-only tree and radial passes can skip edge reads entirely.
    pub compute_edge_routes: bool,
}

impl Default for LayoutRequest {
    fn default() -> Self {
        Self {
            algorithm: LayoutAlgorithm::default(),
            geometry: LayoutGeometry::default(),
            scope: LayoutScope::default(),
            constraints: LayoutConstraints::default(),
            budget: LayoutBudget::default(),
            compute_edge_routes: true,
        }
    }
}

impl LayoutRequest {
    #[must_use]
    pub fn new(algorithm: LayoutAlgorithm) -> Self {
        Self {
            algorithm,
            ..Self::default()
        }
    }

    #[must_use]
    pub fn tree(mode: TreeMode) -> Self {
        Self::new(LayoutAlgorithm::Tree(TreeOptions::new(mode)))
    }

    #[must_use]
    pub fn radial() -> Self {
        Self::new(LayoutAlgorithm::Radial(RadialOptions::default()))
    }

    #[must_use]
    pub fn freeform() -> Self {
        Self::new(LayoutAlgorithm::Freeform(FreeformOptions::default()))
    }

    #[must_use]
    pub fn shoal() -> Self {
        Self::new(LayoutAlgorithm::Shoal(ShoalOptions::default()))
    }

    #[must_use]
    pub fn grid() -> Self {
        Self::new(LayoutAlgorithm::Grid(GridOptions::default()))
    }

    #[must_use]
    pub fn dagre() -> Self {
        Self::new(LayoutAlgorithm::Dagre(DagreOptions::default()))
    }

    #[must_use]
    pub fn force() -> Self {
        Self::new(LayoutAlgorithm::Force(ForceOptions::default()))
    }

    #[must_use]
    pub fn with_geometry(mut self, geometry: LayoutGeometry) -> Self {
        self.geometry = geometry;
        self
    }

    #[must_use]
    pub fn with_scope(mut self, scope: LayoutScope) -> Self {
        self.scope = scope;
        self
    }

    #[must_use]
    pub fn with_constraints(mut self, constraints: LayoutConstraints) -> Self {
        self.constraints = constraints;
        self
    }

    #[must_use]
    pub const fn with_edge_routes(mut self, enabled: bool) -> Self {
        self.compute_edge_routes = enabled;
        self
    }

    #[must_use]
    pub const fn with_budget(mut self, budget: LayoutBudget) -> Self {
        self.budget = budget;
        self
    }
}
