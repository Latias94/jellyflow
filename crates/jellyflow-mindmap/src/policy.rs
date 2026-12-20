use jellyflow::{BranchLayoutMode, CanvasSize};
use jellyflow_layout::{ContainerFitOptions, LayoutSpacing, RadialOptions};
use serde::{Deserialize, Serialize};

/// Placement algorithm shared by document edits and view-local compaction.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum MindmapLayoutStrategy {
    #[default]
    Tree,
    Radial(RadialOptions),
}

/// Which world position to preserve for an edit without an explicit anchor.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub enum EditAnchorMode {
    /// Preserve the root and let the initiating view compensate for the reported shift.
    #[default]
    KeepRootFixed,
    /// Preserve the first node in the size-change command.
    KeepEditedNodeFixed,
}

/// Stateless editor defaults. Authored choices belong to the graph's nodes.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct MindmapPolicy {
    pub default_layout: BranchLayoutMode,
    pub layout_strategy: MindmapLayoutStrategy,
    pub edit_anchor_mode: EditAnchorMode,
    pub spacing: LayoutSpacing,
    pub default_card_size: CanvasSize,
    pub blank_drag: BlankDragBehavior,
    pub container_fit: Option<ContainerFitOptions>,
    pub compute_edge_routes: bool,
    pub balance_on_first_attach: bool,
}
impl Default for MindmapPolicy {
    fn default() -> Self {
        Self {
            default_layout: BranchLayoutMode::Bilateral,
            layout_strategy: MindmapLayoutStrategy::Tree,
            edit_anchor_mode: EditAnchorMode::default(),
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
    pub fn with_layout_strategy(mut self, strategy: MindmapLayoutStrategy) -> Self {
        self.layout_strategy = strategy;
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
