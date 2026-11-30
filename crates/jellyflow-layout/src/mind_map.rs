use std::collections::BTreeMap;
use std::f32::consts::{PI, TAU};

use jellyflow::{CanvasPoint, NodeId};

use crate::projection::{
    CoordinateFrame, Placements, PreparedInput, SpanningForestComponent, build_spanning_forest,
    placements_from_centers,
};
use crate::{LayoutDirection, LayoutError};

#[derive(Debug, Clone, Copy)]
struct NodeInfo {
    diag: f32,
    half_width: f32,
    current_center: CanvasPoint,
    arc_demand: f32,
    pinned: bool,
}

struct Component {
    root: NodeId,
    children: BTreeMap<NodeId, Vec<NodeId>>,
    demand: BTreeMap<NodeId, f32>,
    ring_radii: Vec<f32>,
    outer_radius: f32,
    has_pinned: bool,
}

struct Frame {
    node: NodeId,
    origin: CanvasPoint,
    start_angle: f32,
    end_angle: f32,
    depth: usize,
    anchored: bool,
}

#[derive(Default)]
struct ComponentPositions {
    anchored: Vec<(NodeId, CanvasPoint)>,
    movable: Vec<(NodeId, CanvasPoint)>,
}

pub(crate) fn run(input: &PreparedInput) -> Result<Placements, LayoutError> {
    if input.nodes.is_empty() {
        return Ok(Placements {
            nodes: BTreeMap::new(),
            edge_routes: Vec::new(),
            frame: CoordinateFrame::NormalizeToMargin,
        });
    }

    let gap = input.spacing.nodesep.max(0.0);
    let rank_gap = input.spacing.ranksep.max(0.0);
    let rank_denom = rank_gap.max(1.0);

    let mut infos = BTreeMap::new();
    for node in &input.nodes {
        let diag = node.size.width.hypot(node.size.height);
        let arc_demand = ((diag + gap) / rank_denom).max(1.0);
        infos.insert(
            node.id,
            NodeInfo {
                diag,
                half_width: node.size.width * 0.5,
                current_center: node.current_center,
                arc_demand,
                pinned: node.pinned,
            },
        );
    }

    let max_diag = infos.values().map(|i| i.diag).fold(0.0_f32, f32::max);
    let min_ring_step = (max_diag + rank_gap.max(gap)).max(1.0);

    let components: Vec<Component> = build_spanning_forest(input)
        .into_iter()
        .map(|c| {
            let max_depth = c.depth.values().copied().max().unwrap_or(0);
            let demand = subtree_demand(&c, &infos);
            let has_pinned = c
                .depth
                .keys()
                .any(|nid| infos.get(nid).is_some_and(|i| i.pinned));

            let mut depth_arc_sum = vec![0.0_f32; max_depth + 1];
            let mut depth_max_diag = vec![0.0_f32; max_depth + 1];
            for (&nid, &d) in &c.depth {
                if let Some(info) = infos.get(&nid) {
                    depth_arc_sum[d] += info.diag + gap;
                    depth_max_diag[d] = depth_max_diag[d].max(info.diag);
                }
            }

            // Compute required radius from ACTUAL allocated sector widths so asymmetric subtrees
            // with dense leaf fanout never overlap along a narrow sector arc.
            let mut depth_sector_radius = vec![0.0_f32; max_depth + 1];
            let mut span_stack = vec![(c.root, TAU, 0_usize)];
            while let Some((nid, span, depth)) = span_stack.pop() {
                if depth > 0
                    && let Some(info) = infos.get(&nid)
                {
                    let eff_span = span.max(1e-3);
                    // Chord spacing `2 * r * sin(span / 2) >= diag + gap` for small/medium sectors.
                    let chord_denom = if eff_span < PI {
                        2.0 * (eff_span * 0.5).sin().max(1e-3)
                    } else {
                        eff_span
                    };
                    let required = ((info.diag + gap) / chord_denom) * 1.08;
                    depth_sector_radius[depth] = depth_sector_radius[depth].max(required);
                }
                if let Some(children) = c.children.get(&nid)
                    && !children.is_empty()
                {
                    let total: f32 = children
                        .iter()
                        .map(|ch| demand.get(ch).copied().unwrap_or(1.0))
                        .sum::<f32>()
                        .max(1.0);
                    for &child in children {
                        let d = demand.get(&child).copied().unwrap_or(1.0);
                        span_stack.push((child, span * (d / total), depth + 1));
                    }
                }
            }

            let mut ring_radii = vec![0.0_f32; max_depth + 1];
            for d in 1..=max_depth {
                let radial_clearance =
                    (depth_max_diag[d - 1] + depth_max_diag[d]) * 0.5 + rank_gap.max(gap);
                let step_radius = ring_radii[d - 1] + radial_clearance.max(min_ring_step * 0.5);
                let circum_radius = (depth_arc_sum[d] / TAU) * 1.15;
                ring_radii[d] = step_radius.max(circum_radius).max(depth_sector_radius[d]);
            }
            let outer_radius = ring_radii.last().copied().unwrap_or(0.0) + max_diag * 0.5;
            Component {
                root: c.root,
                children: c.children,
                demand,
                ring_radii,
                outer_radius,
                has_pinned,
            }
        })
        .collect();

    let angle_offset = match input.direction {
        LayoutDirection::TopToBottom => -PI / 2.0,
        LayoutDirection::BottomToTop => PI / 2.0,
        LayoutDirection::LeftToRight => 0.0,
        LayoutDirection::RightToLeft => PI,
    };

    let comp_gap = input.spacing.edgesep.max(gap);
    let mut placements = BTreeMap::new();
    let mut occupied_x = Vec::new();
    let mut movable_clusters = Vec::new();
    for comp in &components {
        let root = infos[&comp.root];
        let root_center = if root.pinned || (components.len() == 1 && comp.has_pinned) {
            root.current_center
        } else {
            CanvasPoint::default()
        };
        let ComponentPositions { anchored, movable } =
            place_component(comp, &infos, root_center, angle_offset);
        if !anchored.is_empty() {
            let (left, right) = horizontal_bounds(&anchored, &infos);
            occupied_x.push((left - comp_gap, right + comp_gap));
            placements.extend(anchored);
        }
        if components.len() == 1 {
            placements.extend(movable);
        } else if !movable.is_empty() {
            let band = if comp.has_pinned {
                horizontal_bounds(&movable, &infos)
            } else {
                (-comp.outer_radius, comp.outer_radius)
            };
            movable_clusters.push((band, movable));
        }
    }
    occupied_x.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut occupied_x = occupied_x.into_iter().peekable();

    let mut cursor_x = 0.0_f32;
    for ((left, right), cluster) in movable_clusters {
        let width = right - left;
        while let Some((_, end)) = occupied_x.next_if(|&(start, _)| cursor_x + width > start) {
            cursor_x = cursor_x.max(end);
        }
        let offset = CanvasPoint::new(cursor_x - left, 0.0);
        placements.extend(
            cluster
                .into_iter()
                .map(|(id, center)| (id, center.offset(offset))),
        );
        cursor_x = cursor_x + width + comp_gap;
    }

    let frame = if input.has_pinned_nodes() {
        CoordinateFrame::PreserveCanvasCoordinates
    } else {
        CoordinateFrame::NormalizeToMargin
    };
    placements_from_centers(placements, &input.edges, frame)
}

fn place_component(
    comp: &Component,
    infos: &BTreeMap<NodeId, NodeInfo>,
    root_center: CanvasPoint,
    angle_offset: f32,
) -> ComponentPositions {
    let mut positions = ComponentPositions::default();
    let mut stack = vec![Frame {
        node: comp.root,
        origin: root_center,
        start_angle: angle_offset,
        end_angle: angle_offset + TAU,
        depth: 0,
        anchored: false,
    }];

    while let Some(frame) = stack.pop() {
        let Some(&info) = infos.get(&frame.node) else {
            continue;
        };
        let radius = comp.ring_radii.get(frame.depth).copied().unwrap_or(0.0);
        let angle = (frame.start_angle + frame.end_angle) * 0.5;
        let offset = CanvasPoint::new(radius * angle.cos(), radius * angle.sin());
        let final_center = if info.pinned {
            info.current_center
        } else {
            frame.origin.offset(offset)
        };
        let anchored = frame.anchored || info.pinned;
        if anchored {
            positions.anchored.push((frame.node, final_center));
        } else {
            positions.movable.push((frame.node, final_center));
        }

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
        let next_origin = if info.pinned {
            CanvasPoint::new(final_center.x - offset.x, final_center.y - offset.y)
        } else {
            frame.origin
        };
        let mut child_frames = Vec::with_capacity(children.len());
        for &child in children {
            let d = comp.demand.get(&child).copied().unwrap_or(1.0);
            let child_span = span * (d / total);
            child_frames.push(Frame {
                node: child,
                origin: next_origin,
                start_angle: cursor,
                end_angle: cursor + child_span,
                depth: frame.depth + 1,
                anchored,
            });
            cursor += child_span;
        }
        stack.extend(child_frames.into_iter().rev());
    }
    positions
}

fn horizontal_bounds(
    nodes: &[(NodeId, CanvasPoint)],
    infos: &BTreeMap<NodeId, NodeInfo>,
) -> (f32, f32) {
    nodes.iter().fold(
        (f32::INFINITY, f32::NEG_INFINITY),
        |(left, right), (id, center)| {
            let half_width = infos[id].half_width;
            (
                left.min(center.x - half_width),
                right.max(center.x + half_width),
            )
        },
    )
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
