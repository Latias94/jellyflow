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

/// Which canvas position automatic reflow preserves. Explicit tidy commands
/// always use the full, root-preserving layout.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub enum ReflowAnchorPolicy {
    /// Honor the command anchor and the legacy [EditAnchorMode].
    #[default]
    Auto,
    /// Keep each affected root fixed, even for an explicitly anchored resize.
    KeepRoot,
    /// Pin the command's focal node, falling back to the first resized card.
    KeepEditedNode,
    /// Pin the focal node and consume sibling slack on eligible single-card resizes and inserts.
    LocalSlackFirst,
}

/// Scope override for hosts that temporarily need a full layout with the same anchor.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub enum ReflowScopePolicy {
    /// Allow the selected [ReflowAnchorPolicy] to choose the scope.
    #[default]
    Auto,
    /// Always solve each affected tree in full.
    FullTree,
}

/// Stateless editor defaults. Authored choices belong to the graph's nodes.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct MindmapPolicy {
    pub default_layout: BranchLayoutMode,
    pub layout_strategy: MindmapLayoutStrategy,
    pub edit_anchor_mode: EditAnchorMode,
    pub reflow_anchor: ReflowAnchorPolicy,
    pub reflow_scope: ReflowScopePolicy,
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
        profile.drop.orientation = self.default_layout;
    }
}

impl Default for MindmapPolicy {
    fn default() -> Self {
        Self {
            default_layout: BranchLayoutMode::Bilateral,
            layout_strategy: MindmapLayoutStrategy::Tree,
            edit_anchor_mode: EditAnchorMode::default(),
            reflow_anchor: ReflowAnchorPolicy::Auto,
            reflow_scope: ReflowScopePolicy::Auto,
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
    pub fn with_reflow_anchor(mut self, anchor: ReflowAnchorPolicy) -> Self {
        self.reflow_anchor = anchor;
        self
    }

    #[must_use]
    pub fn with_reflow_scope(mut self, scope: ReflowScopePolicy) -> Self {
        self.reflow_scope = scope;
        self
    }

    #[must_use]
    pub fn with_layout_strategy(mut self, strategy: MindmapLayoutStrategy) -> Self {
        if matches!(strategy, MindmapLayoutStrategy::Radial(_)) {
            self.default_layout = BranchLayoutMode::Radial;
        }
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
