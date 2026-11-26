use std::collections::{BTreeMap, BTreeSet};

use jellyflow::{CanvasPoint, CanvasSize, NodeId};

use crate::projection::{
    CoordinateFrame, Placements, PreparedInput, SpanningForestComponent, build_spanning_forest,
    placements_from_centers,
};
use crate::{LayoutDirection, LayoutError};

#[derive(Debug, Clone, Copy)]
struct TreeCoords {
    main: f32,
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

    let sizes: BTreeMap<NodeId, CanvasSize> = input.nodes.iter().map(|n| (n.id, n.size)).collect();
    let visible: BTreeSet<NodeId> = sizes.keys().copied().collect();
    let mut outgoing = BTreeMap::new();
    for node in &input.nodes {
        let out = input.outgoing(node.id);
        if !out.is_empty() {
            outgoing.insert(node.id, out.to_vec());
        }
    }
    let components = build_spanning_forest(&visible, &outgoing);

    let max_width = sizes.values().map(|s| s.width).fold(0.0_f32, f32::max);
    let max_height = sizes.values().map(|s| s.height).fold(0.0_f32, f32::max);
    let sibling_gap = input.spacing.nodesep.max(0.0);
    let layer_gap = input.spacing.ranksep.max(0.0);
    let sibling_stride = (max_width + sibling_gap).max(1.0);
    let layer_stride = (max_height + layer_gap).max(1.0);
    let component_gap = (input.spacing.edgesep.max(sibling_gap) + max_width).max(1.0);

    let mut placements = BTreeMap::new();
    let mut component_offset = 0.0_f32;

    for component in &components {
        let coords = compute_component_coords(component, sibling_stride);
        let mut min_main = f32::INFINITY;
        let mut max_main = f32::NEG_INFINITY;
        for c in coords.values() {
            min_main = min_main.min(c.main);
            max_main = max_main.max(c.main);
        }
        let span = if min_main.is_finite() && max_main.is_finite() {
            (max_main - min_main + max_width).max(max_width)
        } else {
            max_width
        };

        for (node, c) in coords {
            let main = component_offset + c.main + max_width * 0.5;
            let cross = c.depth as f32 * layer_stride + max_height * 0.5;
            let center = match input.direction {
                LayoutDirection::TopToBottom => CanvasPoint::new(main, cross),
                LayoutDirection::BottomToTop => CanvasPoint::new(main, -cross),
                LayoutDirection::LeftToRight => CanvasPoint::new(cross, main),
                LayoutDirection::RightToLeft => CanvasPoint::new(-cross, main),
            };
            placements.insert(node, center);
        }
        component_offset += span + component_gap;
    }

    placements_from_centers(placements, &input.edges, CoordinateFrame::NormalizeToMargin)
}

fn compute_component_coords(
    component: &SpanningForestComponent,
    sibling_stride: f32,
) -> BTreeMap<NodeId, TreeCoords> {
    let mut coords: BTreeMap<NodeId, TreeCoords> = BTreeMap::new();
    let mut next_leaf = 0.0_f32;
    let mut stack = vec![(component.root, false)];

    while let Some((node, expanded)) = stack.pop() {
        if !expanded {
            stack.push((node, true));
            if let Some(children) = component.children.get(&node) {
                for &child in children.iter().rev() {
                    stack.push((child, false));
                }
            }
            continue;
        }
        let depth = component.depth.get(&node).copied().unwrap_or(0);
        let main = match component.children.get(&node) {
            Some(children) if !children.is_empty() => {
                let first = children
                    .first()
                    .and_then(|c| coords.get(c))
                    .map_or(next_leaf, |c| c.main);
                let last = children
                    .last()
                    .and_then(|c| coords.get(c))
                    .map_or(first, |c| c.main);
                (first + last) * 0.5
            }
            _ => {
                let m = next_leaf;
                next_leaf += sibling_stride;
                m
            }
        };
        coords.insert(node, TreeCoords { main, depth });
    }

    let min_main = coords
        .values()
        .map(|c| c.main)
        .fold(f32::INFINITY, f32::min);
    if min_main.is_finite() && min_main != 0.0 {
        for c in coords.values_mut() {
            c.main -= min_main;
        }
    }
    coords
}
