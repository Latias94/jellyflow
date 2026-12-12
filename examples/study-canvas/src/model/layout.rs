use std::collections::{BTreeMap, BTreeSet};

use jellyflow::{CanvasSize, Graph, GraphChange, NodeId};
use jellyflow_layout::{
    ContainerFitGeometry, ContainerFitMode, ContainerFitOptions, GroupPadding, LayoutAlgorithm,
    LayoutApplyOptions, LayoutConstraints, LayoutError, LayoutGeometry, LayoutRequest, LayoutScope,
    LayoutSpacing, ShoalOptions, TreeMode, TreeOptions, fit_containers, layout,
};

use super::StudyCard;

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

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ActiveLayout {
    #[default]
    Bilateral,
    Right,
    Outline,
    ShoalDag,
}

impl ActiveLayout {
    fn algorithm(self) -> LayoutAlgorithm {
        let mode = match self {
            Self::Bilateral => TreeMode::Bilateral,
            Self::Right => TreeMode::Right,
            Self::Outline => TreeMode::IndentOutline,
            Self::ShoalDag => {
                let mut options = ShoalOptions::default();
                options.spacing = SPACING;
                return LayoutAlgorithm::Shoal(options);
            }
        };
        LayoutAlgorithm::Tree(TreeOptions::new(mode).with_gaps(SPACING.nodesep, SPACING.ranksep))
    }
}

pub struct StudyLayout {
    pub root: NodeId,
    pub mode: ActiveLayout,
    pub sizes: BTreeMap<NodeId, CanvasSize>,
}

impl StudyLayout {
    pub fn new(root: NodeId) -> Self {
        Self {
            root,
            mode: ActiveLayout::default(),
            sizes: BTreeMap::new(),
        }
    }

    pub fn layout_changes(
        &self,
        graph: &Graph<StudyCard>,
        anchor: Option<NodeId>,
        new_size: Option<(NodeId, CanvasSize)>,
    ) -> Result<Vec<GraphChange>, LayoutError> {
        let parents: BTreeSet<_> = graph
            .nodes
            .values()
            .filter_map(|n| n.branch_parent)
            .collect();
        let roots: Vec<_> = graph
            .nodes
            .values()
            .filter(|n| {
                !n.is_container
                    && n.branch_parent.is_none()
                    && (n.id == self.root || parents.contains(&n.id))
            })
            .map(|n| n.id)
            .collect();
        let Some(first_root) = roots.first().copied() else {
            return Ok(Vec::new());
        };
        let mut sizes = self.sizes.clone();
        sizes.extend(new_size);
        let geometry = LayoutGeometry::default()
            .with_default_node_size(CARD_SIZE)
            .with_node_sizes(sizes);
        let mut constraints = LayoutConstraints::default();
        constraints.anchor_node = anchor.or_else(|| {
            (self.mode != ActiveLayout::ShoalDag).then_some(if roots.contains(&self.root) {
                self.root
            } else {
                first_root
            })
        });
        let request = LayoutRequest::new(self.mode.algorithm())
            .with_scope(LayoutScope::Branches(roots))
            .with_geometry(geometry)
            .with_constraints(constraints);
        let result = layout(graph, &request)?;
        let fit = ContainerFitOptions::new(ContainerFitMode::Tight, FRAME_PADDING);
        Ok(result.into_changes(graph, &LayoutApplyOptions::fitted(&request.geometry, fit)))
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

    pub fn reflow_and_fit(
        &self,
        graph: &mut Graph<StudyCard>,
        anchor: Option<NodeId>,
        new_size: Option<(NodeId, CanvasSize)>,
    ) -> Result<(), LayoutError> {
        let moves = self.layout_changes(graph, anchor, new_size)?;
        apply_geometry_changes(graph, moves);
        let fits = self.fit_changes(graph, new_size);
        apply_geometry_changes(graph, fits);
        Ok(())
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
            GraphChange::ResizeNode { node, sizing } => {
                if let Some(node) = graph.nodes.get_mut(&node) {
                    node.sizing = sizing;
                }
            }
            _ => {}
        }
    }
}
