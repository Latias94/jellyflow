use jellyflow::{BranchLayoutMode, CanvasSize};
use jellyflow_layout::{ContainerFitOptions, LayoutSpacing};
use serde::{Deserialize, Serialize};

/// Stateless editor defaults. Authored choices belong to the graph's nodes.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct MindmapPolicy {
    pub default_layout: BranchLayoutMode,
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
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum BlankDragBehavior {
    KeepParentWithOffset,
    DetachToRoot,
    /// Only an explicit detach zone severs the branch. Blank drags retain an offset.
    DetachZone,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BranchDeleteMode {
    PromoteChildren,
    DeleteSubtree,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SiblingPosition {
    Before,
    After,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SiblingDirection {
    Prev,
    Next,
}
