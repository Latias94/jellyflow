use jellyflow::{BranchLayoutMode, CanvasSize};
use jellyflow_layout::{ContainerFitOptions, LayoutSpacing, RadialOptions};
use serde::{Deserialize, Serialize};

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
    Radial(RadialOptions),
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

    pub const fn radial_options(self) -> Option<RadialOptions> {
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
            BranchLayoutMode::Radial => Self::Radial(RadialOptions::default()),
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

/// Stateless editor defaults. Authored choices belong to the graph's nodes.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct MindmapPolicy {
    pub layout: MindmapLayout,
    pub reflow: ReflowPolicy,
    pub spacing: LayoutSpacing,
    pub default_card_size: CanvasSize,
    pub blank_drag: BlankDragBehavior,
    pub container_fit: Option<ContainerFitOptions>,
    pub compute_edge_routes: bool,
    pub balance_on_first_attach: bool,
}
impl MindmapPolicy {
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
            default_card_size: CanvasSize::new(256., 120.),
            blank_drag: BlankDragBehavior::KeepParentWithOffset,
            container_fit: None,
            compute_edge_routes: false,
            balance_on_first_attach: true,
        }
    }
}
impl MindmapPolicy {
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
