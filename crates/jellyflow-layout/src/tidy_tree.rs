use std::collections::BTreeMap;

use jellyflow::{CanvasPoint, NodeId};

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

    let components = build_spanning_forest(input);

    let max_width = input
        .nodes
        .iter()
        .map(|n| n.size.width)
        .fold(0.0_f32, f32::max);
    let max_height = input
        .nodes
        .iter()
        .map(|n| n.size.height)
        .fold(0.0_f32, f32::max);

    // Siblings fan out along `main`, layers advance along `cross`.
    // For TopToBottom/BottomToTop: main = X (width), cross = Y (height).
    // For LeftToRight/RightToLeft: main = Y (height), cross = X (width).
    let (sibling_extent, layer_extent) = match input.direction {
        LayoutDirection::TopToBottom | LayoutDirection::BottomToTop => (max_width, max_height),
        LayoutDirection::LeftToRight | LayoutDirection::RightToLeft => (max_height, max_width),
    };
    let sibling_gap = input.spacing.nodesep.max(0.0);
    let layer_gap = input.spacing.ranksep.max(0.0);
    let sibling_stride = (sibling_extent + sibling_gap).max(1.0);
    let layer_stride = (layer_extent + layer_gap).max(1.0);
    let component_gap = input.spacing.edgesep.max(sibling_gap);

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
            (max_main - min_main + sibling_extent).max(sibling_extent)
        } else {
            sibling_extent
        };

        for (node, c) in coords {
            let main = component_offset + (c.main - min_main) + sibling_extent * 0.5;
            let cross = c.depth as f32 * layer_stride + layer_extent * 0.5;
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
                let first = coords
                    .get(&children[0])
                    .map_or(next_leaf, |coord| coord.main);
                let last = coords
                    .get(children.last().unwrap_or(&children[0]))
                    .map_or(first, |coord| coord.main);
                (first + last) * 0.5
            }
            _ => {
                let leaf = next_leaf;
                next_leaf += sibling_stride;
                leaf
            }
        };
        coords.insert(node, TreeCoords { main, depth });
    }
    coords
}
