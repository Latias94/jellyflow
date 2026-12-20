use std::collections::{BTreeMap, BTreeSet};

use jellyflow::{
    BranchLayoutMode, CanvasPoint, CanvasRect, CanvasSize, Graph, GraphChange, Node, NodeId,
};
use jellyflow_layout::{
    BilateralBalancePolicy, ContainerFitGeometry, ContainerFitMode, ContainerFitOptions,
    GroupPadding, LayoutAlgorithm, LayoutApplyOptions, LayoutConstraints, LayoutError,
    LayoutGeometry, LayoutRequest, LayoutScope, LayoutSpacing, RadialOptions, ShoalOptions,
    TreeForestPolicy, TreeMode, TreeOptions, fit_containers, layout,
};
use jellyflow_mindmap::{MindmapLayoutStrategy, MindmapPolicy};

use super::{StudyCard, StudyPreset};

const CARD_SIZE: CanvasSize = CanvasSize::new(256.0, 120.0);
const SPACING: LayoutSpacing = LayoutSpacing {
    nodesep: 34.0,
    ranksep: 86.0,
    edgesep: 22.0,
};
const FRAME_PADDING: GroupPadding = GroupPadding {
    top: 60.0,
    right: 24.0,
    bottom: 22.0,
    left: 24.0,
};

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum ActiveLayout {
    #[default]
    Bilateral,
    Right,
    Outline,
    ShoalDag,
    TopDown,
    Radial(RadialOptions),
}

impl ActiveLayout {
    pub fn orientation(self) -> BranchLayoutMode {
        match self {
            Self::Bilateral | Self::Radial(_) => BranchLayoutMode::Bilateral,
            Self::TopDown => BranchLayoutMode::TopDown,
            Self::Right | Self::ShoalDag => BranchLayoutMode::Right,
            Self::Outline => BranchLayoutMode::IndentOutline,
        }
    }

    pub fn policy(self) -> MindmapPolicy {
        let mut policy = MindmapPolicy::default();
        policy.default_layout = self.orientation();
        if let Self::Radial(options) = self {
            policy.layout_strategy = MindmapLayoutStrategy::Radial(options);
        }
        policy.default_card_size = CARD_SIZE;
        policy.spacing = SPACING;
        policy.container_fit = Some(ContainerFitOptions::new(
            ContainerFitMode::Tight,
            FRAME_PADDING,
        ));
        policy
    }

    fn algorithm(self) -> LayoutAlgorithm {
        let mode = match self {
            Self::Bilateral => TreeMode::Bilateral,
            Self::TopDown => TreeMode::TopDown,
            Self::Radial(options) => return LayoutAlgorithm::Radial(options),
            Self::Right => TreeMode::Right,
            Self::Outline => TreeMode::IndentOutline,
            Self::ShoalDag => {
                let mut options = ShoalOptions::default().with_include_branch_hierarchy(true);
                options.spacing = SPACING;
                return LayoutAlgorithm::Shoal(options);
            }
        };
        LayoutAlgorithm::Tree(
            TreeOptions::new(mode)
                .with_forest_policy(TreeForestPolicy::PreserveRootPositions)
                .with_balance_policy(BilateralBalancePolicy::KeepExistingSide)
                .with_gaps(SPACING.nodesep, SPACING.ranksep),
        )
    }
}

pub struct StudyLayout {
    pub root: NodeId,
    pub preset: &'static StudyPreset,
    pub mode: ActiveLayout,
    pub sizes: BTreeMap<NodeId, CanvasSize>,
}

impl StudyLayout {
    pub fn new(root: NodeId) -> Self {
        Self {
            root,
            preset: StudyPreset::study_cards(),
            mode: ActiveLayout::default(),
            sizes: BTreeMap::new(),
        }
    }

    pub fn set_preset(&mut self, preset: &'static StudyPreset) {
        self.preset = preset;
        self.mode = match preset.theme.layout_strategy() {
            MindmapLayoutStrategy::Radial(options) => ActiveLayout::Radial(options),
            _ if preset.theme.skeleton.default_layout == BranchLayoutMode::TopDown => {
                ActiveLayout::TopDown
            }
            _ => ActiveLayout::Bilateral,
        };
    }

    pub fn geometry(&self) -> LayoutGeometry {
        LayoutGeometry::default()
            .with_default_node_size(CARD_SIZE)
            .with_node_sizes(self.sizes.clone())
    }

    pub fn layout_changes(
        &self,
        graph: &Graph<StudyCard>,
        anchor: Option<NodeId>,
        new_size: Option<(NodeId, CanvasSize)>,
    ) -> Result<Vec<GraphChange>, LayoutError> {
        // Solve and place the frame against the same target geometry, in one undo step.
        let mut target = graph.clone();
        let mut changes = Vec::new();
        for node in target.nodes.values_mut() {
            if node.branch_offset != CanvasPoint::default() {
                node.branch_offset = CanvasPoint::default();
                changes.push(GraphChange::SetBranchOffset {
                    node: node.id,
                    offset: node.branch_offset,
                });
            }
        }
        let parents: BTreeSet<_> = graph
            .nodes
            .values()
            .filter_map(Node::hierarchy_parent)
            .collect();
        let roots: Vec<_> = graph
            .nodes
            .values()
            .filter(|n| {
                !n.is_container
                    && n.hierarchy_parent().is_none()
                    && (n.id == self.root || parents.contains(&n.id))
            })
            .map(|n| n.id)
            .collect();
        if roots.is_empty() {
            return Ok(changes);
        }
        let mut geometry = self.geometry();
        geometry.node_sizes.extend(new_size);
        let mut constraints = LayoutConstraints::default();
        constraints.anchor_node = anchor;
        let request = LayoutRequest::new(self.mode.algorithm())
            .with_scope(LayoutScope::Branches(roots))
            .with_geometry(geometry)
            .with_edge_routes(self.mode == ActiveLayout::ShoalDag)
            .with_constraints(constraints);
        let result = layout(&target, &request)?;
        let fit = ContainerFitOptions::new(ContainerFitMode::Tight, FRAME_PADDING);
        let placements =
            result.into_changes(&target, &LayoutApplyOptions::fitted(&request.geometry, fit));
        apply_geometry_changes(&mut target, placements.clone());
        changes.extend(placements);
        if let Some(shift) = self.reposition_synthesis_frame_below_map(&target, &request.geometry) {
            changes.push(shift);
        }
        Ok(changes)
    }

    fn reposition_synthesis_frame_below_map(
        &self,
        graph: &Graph<StudyCard>,
        geometry: &LayoutGeometry,
    ) -> Option<GraphChange> {
        let mut tree = None::<CanvasRect>;
        let mut frame = None::<CanvasRect>;
        let mut members = Vec::new();
        for (&id, node) in &graph.nodes {
            let size = node
                .sizing
                .resolve(geometry.node_sizes.get(&id).copied(), CARD_SIZE);
            let rect = CanvasRect::new(node.pos, size);
            if id == self.root || node.hierarchy_parent().is_some() {
                tree = Some(tree.map_or(rect, |bounds| bounds.union(rect).unwrap_or(bounds)));
            } else if node.is_container || node.container.is_some() {
                members.push((id, node.pos));
                frame = Some(frame.map_or(rect, |bounds| bounds.union(rect).unwrap_or(bounds)));
            }
        }
        let (tree, frame) = (tree?, frame?);
        let delta = CanvasPoint::new(
            tree.center()?.x - frame.center()?.x,
            tree.bottom() + 56.0 - frame.top(),
        );
        if delta.length() < 0.5 {
            return None;
        }
        Some(GraphChange::MoveNodes(
            members
                .into_iter()
                .map(|(id, pos)| (id, pos + delta))
                .collect(),
        ))
    }

    pub fn fit_changes(
        &self,
        graph: &Graph<StudyCard>,
        new_size: Option<(NodeId, CanvasSize)>,
    ) -> Vec<GraphChange> {
        let mut sizes = self.sizes.clone();
        sizes.extend(new_size);
        let geometry =
            ContainerFitGeometry::from_sizes(graph, &sizes).with_default_node_size(CARD_SIZE);
        let fit = ContainerFitOptions::new(ContainerFitMode::Tight, FRAME_PADDING);
        fit_containers(graph, &geometry, &fit)
    }
}

pub fn apply_geometry_changes(graph: &mut Graph<StudyCard>, changes: Vec<GraphChange>) {
    for change in changes {
        match change {
            GraphChange::MoveNodes(moves) => {
                for (id, pos) in moves {
                    if let Some(node) = graph.nodes.get_mut(&id) {
                        node.pos = pos;
                    }
                }
            }
            GraphChange::SetBranchOffset { node, offset } => {
                if let Some(node) = graph.nodes.get_mut(&node) {
                    node.branch_offset = offset;
                }
            }
            GraphChange::ResizeNode { node, sizing } => {
                if let Some(node) = graph.nodes.get_mut(&node) {
                    node.sizing = sizing;
                }
            }
            _ => {}
        }
    }
}
