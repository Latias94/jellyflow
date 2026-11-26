use std::collections::{BTreeMap, BTreeSet};
use std::f32::consts::{PI, TAU};

use jellyflow::{CanvasPoint, CanvasSize, NodeId};

use crate::projection::{
    CoordinateFrame, Placements, PreparedInput, SpanningForestComponent, build_spanning_forest,
    placements_from_centers,
};
use crate::{LayoutDirection, LayoutError};

#[derive(Debug, Clone, Copy)]
struct NodeInfo {
    size: CanvasSize,
    current_center: CanvasPoint,
    arc_demand: f32,
    pinned: bool,
}

struct Component {
    root: NodeId,
    children: BTreeMap<NodeId, Vec<NodeId>>,
    demand: BTreeMap<NodeId, f32>,
    max_depth: usize,
}

struct Frame {
    node: NodeId,
    center: CanvasPoint,
    start_angle: f32,
    end_angle: f32,
    depth: usize,
}

pub(crate) fn run(input: &PreparedInput) -> Result<Placements, LayoutError> {
    if input.nodes.is_empty() {
        return Ok(Placements {
            nodes: BTreeMap::new(),
            edge_routes: Vec::new(),
            frame: CoordinateFrame::NormalizeToMargin,
        });
    }

    let mut infos = BTreeMap::new();
    let mut visible = BTreeSet::new();
    let mut outgoing = BTreeMap::new();
    let baseline = input.spacing.nodesep.max(24.0);
    let rank_denom = input.spacing.ranksep.max(1.0);

    for node in &input.nodes {
        let arc_demand = ((node.size.width.max(node.size.height) + baseline) / rank_denom).max(1.0);
        infos.insert(
            node.id,
            NodeInfo {
                size: node.size,
                current_center: node.current_center,
                arc_demand,
                pinned: node.pinned,
            },
        );
        visible.insert(node.id);
        let out = input.outgoing(node.id);
        if !out.is_empty() {
            outgoing.insert(node.id, out.to_vec());
        }
    }

    let components: Vec<Component> = build_spanning_forest(&visible, &outgoing)
        .into_iter()
        .map(|c| {
            let max_depth = c.depth.values().copied().max().unwrap_or(0);
            let demand = subtree_demand(&c, &infos);
            Component {
                root: c.root,
                children: c.children,
                demand,
                max_depth,
            }
        })
        .collect();

    let widest = infos
        .values()
        .map(|i| i.size.width.max(i.size.height))
        .fold(0.0_f32, f32::max);
    let ring_gap = (widest * 1.25 + input.spacing.ranksep.max(baseline)).max(80.0);
    let component_radius = if components.len() <= 1 {
        0.0
    } else {
        let max_depth = components.iter().map(|c| c.max_depth).max().unwrap_or(0);
        ring_gap * (max_depth as f32 + 2.0) * 2.0 + widest.max(ring_gap)
    };
    let angle_offset = match input.direction {
        LayoutDirection::TopToBottom => -PI / 2.0,
        LayoutDirection::BottomToTop => PI / 2.0,
        LayoutDirection::LeftToRight => 0.0,
        LayoutDirection::RightToLeft => PI,
    };

    let mut placements = BTreeMap::new();
    let comp_count = components.len().max(1) as f32;

    for (idx, comp) in components.iter().enumerate() {
        let root_center = if infos.get(&comp.root).is_some_and(|i| i.pinned) {
            infos[&comp.root].current_center
        } else if components.len() == 1 {
            CanvasPoint::default()
        } else {
            polar(
                CanvasPoint::default(),
                component_radius,
                angle_offset + TAU * (idx as f32 / comp_count),
            )
        };

        let mut stack = vec![Frame {
            node: comp.root,
            center: root_center,
            start_angle: angle_offset,
            end_angle: angle_offset + TAU,
            depth: 0,
        }];
        while let Some(frame) = stack.pop() {
            let Some(&info) = infos.get(&frame.node) else {
                continue;
            };
            let final_center = if info.pinned {
                info.current_center
            } else {
                frame.center
            };
            placements.insert(frame.node, final_center);
            let Some(children) = comp.children.get(&frame.node) else {
                continue;
            };
            if children.is_empty() {
                continue;
            }
            let total: f32 = children
                .iter()
                .map(|c| comp.demand.get(c).copied().unwrap_or(1.0))
                .sum::<f32>()
                .max(1.0);
            let span = frame.end_angle - frame.start_angle;
            let mut cursor = frame.start_angle;
            let mut child_frames = Vec::with_capacity(children.len());
            for &child in children {
                let d = comp.demand.get(&child).copied().unwrap_or(1.0);
                let child_span = span * (d / total);
                let angle = cursor + child_span * 0.5;
                child_frames.push(Frame {
                    node: child,
                    center: polar(final_center, ring_gap * (frame.depth as f32 + 1.0), angle),
                    start_angle: cursor,
                    end_angle: cursor + child_span,
                    depth: frame.depth + 1,
                });
                cursor += child_span;
            }
            stack.extend(child_frames.into_iter().rev());
        }
    }

    let frame = if input.has_pinned_nodes() {
        CoordinateFrame::PreserveCanvasCoordinates
    } else {
        CoordinateFrame::NormalizeToMargin
    };
    placements_from_centers(placements, &input.edges, frame)
}

fn subtree_demand(
    component: &SpanningForestComponent,
    infos: &BTreeMap<NodeId, NodeInfo>,
) -> BTreeMap<NodeId, f32> {
    let mut demand = BTreeMap::new();
    let mut stack = vec![(component.root, false)];
    while let Some((node, expanded)) = stack.pop() {
        if !expanded {
            stack.push((node, true));
            if let Some(children) = component.children.get(&node) {
                for &c in children.iter().rev() {
                    stack.push((c, false));
                }
            }
            continue;
        }
        let mut total = infos.get(&node).map_or(1.0, |i| i.arc_demand);
        if let Some(children) = component.children.get(&node) {
            for c in children {
                total += demand.get(c).copied().unwrap_or(1.0);
            }
        }
        demand.insert(node, total);
    }
    demand
}

fn polar(center: CanvasPoint, radius: f32, angle: f32) -> CanvasPoint {
    CanvasPoint::new(
        center.x + radius * angle.cos(),
        center.y + radius * angle.sin(),
    )
}
