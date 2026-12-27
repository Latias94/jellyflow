use jellyflow::{BranchLayoutMode, CanvasSize};
use jellyflow_layout::{
    BilateralBalancePolicy, ContainerFitOptions, LayoutAlgorithm, LayoutBudget, LayoutDirection,
    LayoutSpacing, RadialOptions, TreeForestPolicy, TreeMode, TreeOptions, TreeSource,
};
use serde::{Deserialize, Serialize};

/// A radial solve applies to the whole map. Within a tree, Radial inherits
/// the enclosing direction and wing, just as an absent override does.
pub(crate) fn tree_override(layout: Option<BranchLayoutMode>) -> Option<BranchLayoutMode> {
    layout.filter(|mode| !mode.is_radial())
}

/// Radial-only controls. All gaps come from [`MindmapPolicy::spacing`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct MindmapRadialOptions {
    pub direction: LayoutDirection,
    pub source: TreeSource,
    pub margin: CanvasSize,
    pub include_containers: bool,
}

impl Default for MindmapRadialOptions {
    fn default() -> Self {
        let options = RadialOptions::default();
        Self {
            direction: options.direction,
            source: options.source,
            margin: options.margin,
            include_containers: options.include_containers,
        }
    }
}

impl MindmapRadialOptions {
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

    #[must_use]
    pub const fn with_margin(mut self, margin: CanvasSize) -> Self {
        self.margin = margin;
        self
    }

    #[must_use]
    pub const fn with_include_containers(mut self, include: bool) -> Self {
        self.include_containers = include;
        self
    }
}

/// Placement algorithm shared by document edits and view-local compaction.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum MindmapLayout {
    #[default]
    Bilateral,
    Right,
    Left,
    TopDown,
    BottomUp,
    IndentOutline,
    Radial(MindmapRadialOptions),
}

impl MindmapLayout {
    pub const fn branch_layout_mode(self) -> BranchLayoutMode {
        match self {
            Self::Bilateral => BranchLayoutMode::Bilateral,
            Self::Right => BranchLayoutMode::Right,
            Self::Left => BranchLayoutMode::Left,
            Self::TopDown => BranchLayoutMode::TopDown,
            Self::BottomUp => BranchLayoutMode::BottomUp,
            Self::IndentOutline => BranchLayoutMode::IndentOutline,
            Self::Radial(_) => BranchLayoutMode::Radial,
        }
    }

    pub const fn is_radial(self) -> bool {
        matches!(self, Self::Radial(_))
    }

    pub const fn radial_options(self) -> Option<MindmapRadialOptions> {
        match self {
            Self::Radial(options) => Some(options),
            _ => None,
        }
    }

    pub fn from_branch_mode(mode: BranchLayoutMode) -> Self {
        match mode {
            BranchLayoutMode::Bilateral => Self::Bilateral,
            BranchLayoutMode::Right => Self::Right,
            BranchLayoutMode::Left => Self::Left,
            BranchLayoutMode::TopDown => Self::TopDown,
            BranchLayoutMode::BottomUp => Self::BottomUp,
            BranchLayoutMode::IndentOutline => Self::IndentOutline,
            BranchLayoutMode::Radial => Self::Radial(MindmapRadialOptions::default()),
            _ => Self::Right,
        }
    }
}

/// Anchor and solve scope for automatic reflow. Explicit tidy commands always
/// use the full, root-preserving layout.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub enum ReflowPolicy {
    /// Keep each affected tree root fixed (or honor an explicit per-command anchor on resize) and solve the full tree.
    #[default]
    KeepRoot,
    /// Pin the edited/focal node and solve the full tree around it.
    KeepEditedNode,
    /// Pin the edited/focal node and absorb local sibling slack on eligible single-card inserts/resizes before falling back to a full tree solve.
    LocalSlackFirst,
}

/// Spacing presets for mindmap placement in canvas units.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub enum MindmapDensity {
    Compact,
    Comfortable,
    Airy,
}

impl MindmapDensity {
    pub const fn spacing(self) -> LayoutSpacing {
        let (nodesep, ranksep, edgesep) = match self {
            Self::Compact => (24., 88., 20.),
            Self::Comfortable => (36., 120., 24.),
            Self::Airy => (48., 152., 30.),
        };
        LayoutSpacing {
            nodesep,
            ranksep,
            edgesep,
        }
    }

    pub const fn root_rank_gap(self) -> Option<f32> {
        Some(match self {
            Self::Compact => 112.,
            Self::Comfortable => 148.,
            Self::Airy => 184.,
        })
    }
}

/// Initial anchor for an external card dropped into a container.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ContainerDropPlacement {
    #[default]
    ClampToRelease,
    /// Keep a finite host-provided anchor before fitting the container.
    PreserveProvidedPosition,
}

/// Stateless editor defaults. Authored choices belong to the graph's nodes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct MindmapPolicy {
    pub layout: MindmapLayout,
    pub reflow: ReflowPolicy,
    pub spacing: LayoutSpacing,
    /// Tree-only separation or indentation from a root to its direct children.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_rank_gap: Option<f32>,
    pub default_card_size: CanvasSize,
    pub blank_drag: BlankDragBehavior,
    #[serde(default)]
    pub container_drop_placement: ContainerDropPlacement,
    pub container_fit: Option<ContainerFitOptions>,
    pub compute_edge_routes: bool,
    pub balance_on_first_attach: bool,
    /// Deterministic work limit shared by a local reflow attempt and its full-solve fallback.
    pub budget: LayoutBudget,
}
impl MindmapPolicy {
    /// Build the same tree or radial solve used for edits and fold compaction.
    #[must_use]
    pub fn layout_algorithm(&self, balance: BilateralBalancePolicy) -> LayoutAlgorithm {
        let mode = match self.layout {
            MindmapLayout::Bilateral => TreeMode::Bilateral,
            MindmapLayout::Right => TreeMode::Right,
            MindmapLayout::Left => TreeMode::Left,
            MindmapLayout::TopDown => TreeMode::TopDown,
            MindmapLayout::BottomUp => TreeMode::BottomUp,
            MindmapLayout::IndentOutline => TreeMode::IndentOutline,
            MindmapLayout::Radial(options) => {
                let mut radial = RadialOptions::default()
                    .with_direction(options.direction)
                    .with_source(options.source);
                radial.node_gap = self.spacing.nodesep;
                radial.rank_gap = self.spacing.ranksep;
                radial.component_gap = self.spacing.edgesep;
                radial.margin = options.margin;
                radial.include_containers = options.include_containers;
                return LayoutAlgorithm::Radial(radial);
            }
        };
        LayoutAlgorithm::Tree(
            TreeOptions::new(mode)
                .with_forest_policy(TreeForestPolicy::PreserveRootPositions)
                .with_gaps(self.spacing.nodesep, self.spacing.ranksep)
                .with_root_rank_gap(self.root_rank_gap)
                .with_balance_policy(balance),
        )
    }

    /// Synchronizes a [`jellyflow::CanvasProfile`]'s branch drop orientation with this policy.
    pub fn sync_profile(&self, profile: &mut jellyflow::CanvasProfile) {
        profile.drop.orientation = self.layout.branch_layout_mode();
    }
}

impl Default for MindmapPolicy {
    fn default() -> Self {
        Self {
            layout: MindmapLayout::default(),
            reflow: ReflowPolicy::default(),
            spacing: LayoutSpacing {
                nodesep: 34.,
                ranksep: 86.,
                edgesep: 22.,
            },
            root_rank_gap: None,
            default_card_size: CanvasSize::new(256., 120.),
            blank_drag: BlankDragBehavior::KeepParentWithOffset,
            container_drop_placement: ContainerDropPlacement::default(),
            container_fit: None,
            compute_edge_routes: false,
            balance_on_first_attach: true,
            budget: LayoutBudget::default(),
        }
    }
}
impl MindmapPolicy {
    #[must_use]
    pub const fn with_container_drop_placement(
        mut self,
        placement: ContainerDropPlacement,
    ) -> Self {
        self.container_drop_placement = placement;
        self
    }

    #[must_use]
    pub const fn with_density(mut self, density: MindmapDensity) -> Self {
        self.spacing = density.spacing();
        self.root_rank_gap = density.root_rank_gap();
        self
    }

    #[must_use]
    pub const fn with_root_rank_gap(mut self, gap: Option<f32>) -> Self {
        self.root_rank_gap = gap;
        self
    }

    pub(crate) fn rank_gap_for_parent(&self, is_root: bool) -> f32 {
        if is_root && !self.layout.is_radial() {
            self.root_rank_gap.unwrap_or(self.spacing.ranksep)
        } else {
            self.spacing.ranksep
        }
    }

    #[must_use]
    pub const fn with_budget(mut self, budget: LayoutBudget) -> Self {
        self.budget = budget;
        self
    }

    #[must_use]
    pub const fn with_reflow(mut self, reflow: ReflowPolicy) -> Self {
        self.reflow = reflow;
        self
    }

    #[must_use]
    pub fn with_layout(mut self, layout: MindmapLayout) -> Self {
        self.layout = layout;
        self
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum BlankDragBehavior {
    KeepParentWithOffset,
    DetachToRoot,
    /// Only an explicit detach zone severs the branch. Blank drags retain an offset.
    DetachZone,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum BranchDeleteMode {
    PromoteChildren,
    DeleteSubtree,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum SiblingPosition {
    Before,
    After,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum SiblingDirection {
    Prev,
    Next,
}
