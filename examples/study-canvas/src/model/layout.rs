use std::collections::{BTreeMap, BTreeSet};

use jellyflow::{
    BranchLayoutMode, CanvasPoint, CanvasRect, CanvasSize, GraphChange, Node, NodeId, NodeSizing,
};
use jellyflow_layout::{
    BilateralBalancePolicy, ContainerFitGeometry, ContainerFitMode, ContainerFitOptions,
    GroupPadding, LayoutAlgorithm, LayoutApplyOptions, LayoutConstraints, LayoutError,
    LayoutGeometry, LayoutRequest, LayoutScope, LayoutSpacing, RadialOptions, ShoalOptions,
    TreeForestPolicy, TreeMode, TreeOptions, fit_containers, layout,
};
use jellyflow_mindmap::{MindmapLayout, MindmapPolicy, MindmapRadialOptions};

use super::{StudyGraph, StudyPreset};

const CARD_SIZE: CanvasSize = CanvasSize::new(272.0, 74.0);
const SPACING: LayoutSpacing = LayoutSpacing {
    nodesep: 28.0,
    ranksep: 118.0,
    edgesep: 20.0,
};
const FRAME_PADDING: GroupPadding = GroupPadding {
    top: 38.0,
    right: 14.0,
    bottom: 14.0,
    left: 14.0,
};
const CLUSTER_CARD_GAP: f32 = 10.0;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum ActiveLayout {
    #[default]
    Bilateral,
    Right,
    Left,
    Outline,
    ShoalDag,
    TopDown,
    Radial(MindmapRadialOptions),
}

impl ActiveLayout {
    pub fn orientation(self) -> BranchLayoutMode {
        match self {
            Self::Bilateral => BranchLayoutMode::Bilateral,
            Self::Radial(_) => BranchLayoutMode::Radial,
            Self::TopDown => BranchLayoutMode::TopDown,
            Self::Left => BranchLayoutMode::Left,
            Self::Right | Self::ShoalDag => BranchLayoutMode::Right,
            Self::Outline => BranchLayoutMode::IndentOutline,
        }
    }

    pub fn policy(self) -> MindmapPolicy {
        let mut policy = MindmapPolicy::default();
        policy.layout = match self {
            Self::Bilateral => MindmapLayout::Bilateral,
            Self::Right | Self::ShoalDag => MindmapLayout::Right,
            Self::Left => MindmapLayout::Left,
            Self::Outline => MindmapLayout::IndentOutline,
            Self::TopDown => MindmapLayout::TopDown,
            Self::Radial(options) => MindmapLayout::Radial(options),
        };
        policy.default_card_size = CARD_SIZE;
        policy.spacing = if policy.layout.is_radial() {
            LayoutSpacing::default()
        } else {
            SPACING
        };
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
            Self::Radial(options) => {
                let spacing = self.policy().spacing;
                let mut radial = RadialOptions::default()
                    .with_direction(options.direction)
                    .with_source(options.source);
                radial.node_gap = spacing.nodesep;
                radial.rank_gap = spacing.ranksep;
                radial.component_gap = spacing.edgesep;
                radial.margin = options.margin;
                radial.include_containers = options.include_containers;
                return LayoutAlgorithm::Radial(radial);
            }
            Self::Right => TreeMode::Right,
            Self::Left => TreeMode::Left,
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

#[derive(Clone)]
pub struct StudyLayout {
    pub root: NodeId,
    pub preset: StudyPreset,
    pub mode: ActiveLayout,
    pub sizes: BTreeMap<NodeId, CanvasSize>,
}

impl StudyLayout {
    pub fn new(root: NodeId) -> Self {
        Self {
            root,
            preset: StudyPreset::study_cards().clone(),
            mode: ActiveLayout::default(),
            sizes: BTreeMap::new(),
        }
    }

    pub fn set_preset(&mut self, preset: &StudyPreset) {
        self.preset = preset.clone();
        self.mode = match preset.theme.layout() {
            MindmapLayout::Radial(options) => ActiveLayout::Radial(options),
            MindmapLayout::Right => ActiveLayout::Right,
            MindmapLayout::Left => ActiveLayout::Left,
            MindmapLayout::TopDown => ActiveLayout::TopDown,
            MindmapLayout::IndentOutline => ActiveLayout::Outline,
            _ => ActiveLayout::Bilateral,
        };
    }

    pub fn swap_palette(&mut self, colors: &StudyPreset) {
        self.preset.theme = self
            .preset
            .theme
            .clone()
            .with_palette(colors.theme.palette.clone());
    }

    pub fn geometry(&self) -> LayoutGeometry {
        LayoutGeometry::default()
            .with_default_node_size(CARD_SIZE)
            .with_node_sizes(self.sizes.clone())
    }

    pub fn layout_changes(
        &self,
        graph: &StudyGraph,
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
        let fit = ContainerFitOptions::new(ContainerFitMode::Tight, FRAME_PADDING);

        // Step 1: Stack cards cleanly inside each spatial cluster and compute exact cluster bounds.
        let mut cluster_members: BTreeMap<NodeId, Vec<(i64, NodeId)>> = BTreeMap::new();
        for (&id, node) in &target.nodes {
            if let Some(container) = node.container
                && target.nodes.get(&container).is_some_and(|c| c.is_container)
                && node.hierarchy_parent().is_none()
            {
                cluster_members
                    .entry(container)
                    .or_default()
                    .push((node.sibling_order, id));
            }
        }
        let mut stack_moves = Vec::new();
        let mut frame_resizes = Vec::new();
        for (&frame_id, members) in &mut cluster_members {
            members.sort_unstable();
            let frame_pos = target.nodes[&frame_id].pos;
            let mut cursor_y = frame_pos.y + FRAME_PADDING.top;
            let mut max_w = 240.0_f32;
            for &(_, member_id) in members.iter() {
                let member = &target.nodes[&member_id];
                let sz = member
                    .sizing
                    .resolve(geometry.node_sizes.get(&member_id).copied(), CARD_SIZE);
                max_w = max_w.max(sz.width);
                let next_pos = CanvasPoint::new(frame_pos.x + FRAME_PADDING.left, cursor_y);
                if (member.pos - next_pos).length() > 0.25 {
                    stack_moves.push((member_id, next_pos));
                }
                cursor_y += sz.height + CLUSTER_CARD_GAP;
            }
            if !members.is_empty() {
                cursor_y -= CLUSTER_CARD_GAP;
                let frame_size = CanvasSize::new(
                    max_w + FRAME_PADDING.left + FRAME_PADDING.right,
                    (cursor_y - frame_pos.y) + FRAME_PADDING.bottom,
                );
                geometry.node_sizes.insert(frame_id, frame_size);
                frame_resizes.push(GraphChange::ResizeNode {
                    node: frame_id,
                    sizing: NodeSizing::fixed(frame_size.width, frame_size.height),
                });
            }
        }
        if !stack_moves.is_empty() {
            let change = GraphChange::MoveNodes(stack_moves);
            apply_geometry_changes(&mut target, vec![change.clone()]);
            changes.push(change);
        }
        if !frame_resizes.is_empty() {
            apply_geometry_changes(&mut target, frame_resizes.clone());
            changes.extend(frame_resizes);
        }

        // Snapshot frame positions before laying out the bilateral cluster tree.
        let frame_pos_before: BTreeMap<NodeId, CanvasPoint> = target
            .nodes
            .iter()
            .filter(|(_, n)| n.is_container)
            .map(|(&id, n)| (id, n.pos))
            .collect();

        // Step 2: Lay out container cluster branches around the root when present.
        let mut left_clusters = Vec::new();
        let mut right_clusters = Vec::new();
        for (&id, node) in &target.nodes {
            if node.is_container && node.branch_parent == Some(self.root) {
                let sz = node
                    .sizing
                    .resolve(geometry.node_sizes.get(&id).copied(), CARD_SIZE);
                let item = (node.sibling_order, id, sz);
                if node.branch_side == jellyflow::BranchSide::Left {
                    left_clusters.push(item);
                } else {
                    right_clusters.push(item);
                }
            }
        }
        left_clusters.sort_unstable_by_key(|&(ord, id, _)| (ord, id));
        right_clusters.sort_unstable_by_key(|&(ord, id, _)| (ord, id));

        if !left_clusters.is_empty() || !right_clusters.is_empty() {
            let root_node = &target.nodes[&self.root];
            let root_pos = root_node.pos;
            let root_size = root_node
                .sizing
                .resolve(geometry.node_sizes.get(&self.root).copied(), CARD_SIZE);
            let root_cy = root_pos.y + root_size.height * 0.5;
            let gap_y = SPACING.nodesep;
            let gap_x = SPACING.ranksep;
            let mut cluster_moves = Vec::new();

            match self.mode {
                ActiveLayout::Bilateral | ActiveLayout::Radial(_) => {
                    let left_h: f32 = left_clusters.iter().map(|(_, _, s)| s.height).sum::<f32>()
                        + gap_y * left_clusters.len().saturating_sub(1) as f32;
                    let mut y = root_cy - left_h * 0.5;
                    for &(_, id, sz) in &left_clusters {
                        let next = CanvasPoint::new(root_pos.x - gap_x - sz.width, y);
                        if (target.nodes[&id].pos - next).length() > 0.25 {
                            cluster_moves.push((id, next));
                        }
                        y += sz.height + gap_y;
                    }
                    let right_h: f32 = right_clusters.iter().map(|(_, _, s)| s.height).sum::<f32>()
                        + gap_y * right_clusters.len().saturating_sub(1) as f32;
                    let mut y = root_cy - right_h * 0.5;
                    for &(_, id, sz) in &right_clusters {
                        let next = CanvasPoint::new(root_pos.x + root_size.width + gap_x, y);
                        if (target.nodes[&id].pos - next).length() > 0.25 {
                            cluster_moves.push((id, next));
                        }
                        y += sz.height + gap_y;
                    }
                }
                ActiveLayout::Left | ActiveLayout::Right | ActiveLayout::ShoalDag => {
                    let all: Vec<_> = left_clusters
                        .iter()
                        .chain(&right_clusters)
                        .copied()
                        .collect();
                    let total_h: f32 = all.iter().map(|(_, _, s)| s.height).sum::<f32>()
                        + gap_y * all.len().saturating_sub(1) as f32;
                    let mut y = root_cy - total_h * 0.5;
                    let x = root_pos.x + root_size.width + gap_x;
                    for (_, id, sz) in all {
                        let next = CanvasPoint::new(
                            if self.mode == ActiveLayout::Left {
                                root_pos.x - gap_x - sz.width
                            } else {
                                x
                            },
                            y,
                        );
                        if (target.nodes[&id].pos - next).length() > 0.25 {
                            cluster_moves.push((id, next));
                        }
                        y += sz.height + gap_y;
                    }
                }
                ActiveLayout::TopDown => {
                    let all: Vec<_> = left_clusters
                        .iter()
                        .chain(&right_clusters)
                        .copied()
                        .collect();
                    let total_w: f32 = all.iter().map(|(_, _, s)| s.width).sum::<f32>()
                        + gap_y * all.len().saturating_sub(1) as f32;
                    let mut x = root_pos.x + root_size.width * 0.5 - total_w * 0.5;
                    let y = root_pos.y + root_size.height + 72.0;
                    for (_, id, sz) in all {
                        let next = CanvasPoint::new(x, y);
                        if (target.nodes[&id].pos - next).length() > 0.25 {
                            cluster_moves.push((id, next));
                        }
                        x += sz.width + gap_y;
                    }
                }
                ActiveLayout::Outline => {
                    let mut all: Vec<_> = left_clusters
                        .iter()
                        .chain(&right_clusters)
                        .copied()
                        .collect();
                    all.sort_unstable_by_key(|&(order, id, _)| (order, id));
                    let x = root_pos.x + 56.;
                    let mut y = root_pos.y + root_size.height + 24.0;
                    for (_, id, sz) in all {
                        let next = CanvasPoint::new(x, y);
                        if (target.nodes[&id].pos - next).length() > 0.25 {
                            cluster_moves.push((id, next));
                        }
                        y += sz.height + gap_y;
                    }
                }
            }
            if !cluster_moves.is_empty() {
                let change = GraphChange::MoveNodes(cluster_moves);
                apply_geometry_changes(&mut target, vec![change.clone()]);
                changes.push(change);
            }
        }

        // Step 3: Lay out any standard non-container branch trees with FlexTree / Radial / Shoal.
        let has_non_container_branches = target
            .nodes
            .values()
            .any(|n| !n.is_container && n.hierarchy_parent().is_some());
        if has_non_container_branches {
            let mut constraints = LayoutConstraints::default();
            constraints.anchor_node = anchor;
            let request = LayoutRequest::new(self.mode.algorithm())
                .with_scope(LayoutScope::Branches(roots))
                .with_geometry(geometry.clone())
                .with_edge_routes(self.mode == ActiveLayout::ShoalDag)
                .with_constraints(constraints);
            let result = layout(&target, &request)?;
            let placements =
                result.into_changes(&target, &LayoutApplyOptions::fitted(&request.geometry, fit));
            apply_geometry_changes(&mut target, placements.clone());
            changes.extend(placements);
        }

        // Shift stacked cards along with any cluster frame moved during layout.
        let mut member_shifts = Vec::new();
        for (&frame_id, members) in &cluster_members {
            let Some(&old_pos) = frame_pos_before.get(&frame_id) else {
                continue;
            };
            let delta = target.nodes[&frame_id].pos - old_pos;
            if delta.length() > 0.25 {
                for &(_, member_id) in members {
                    let next_pos = target.nodes[&member_id].pos + delta;
                    member_shifts.push((member_id, next_pos));
                }
            }
        }
        if !member_shifts.is_empty() {
            let change = GraphChange::MoveNodes(member_shifts);
            apply_geometry_changes(&mut target, vec![change.clone()]);
            changes.push(change);
        }

        // Only reposition unattached standalone containers (not cluster branches) below the tree.
        if let Some(shift) = self.reposition_synthesis_frame_below_map(&target, &geometry) {
            changes.push(shift);
        }
        Ok(changes)
    }

    fn reposition_synthesis_frame_below_map(
        &self,
        graph: &StudyGraph,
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
            } else if node.is_container
                || node.container.is_some_and(|c| {
                    graph
                        .nodes
                        .get(&c)
                        .is_some_and(|parent| parent.hierarchy_parent().is_none())
                })
            {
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
        graph: &StudyGraph,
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

pub fn apply_geometry_changes(graph: &mut StudyGraph, changes: Vec<GraphChange>) {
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
