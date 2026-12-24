use std::f64::consts::{PI, TAU};

use jellyflow::{EdgeKind, GraphSource, NodeId};

use crate::flextree::Forest;
use crate::projection::{
    Centers, CoordinateFrame, Placements, Point64, PreparedInput, placements_from_centers,
};
use crate::work::WorkBudget;
use crate::{LayoutDirection, LayoutError, TreeSource};

#[derive(Clone, Copy, Default)]
struct RadialNode {
    diag: f64,
    demand: f64,
    children_demand: f64,
    depth: usize,
    height: usize,
    summary_depth: usize,
    sibling_index: usize,
    displacement: Point64,
    start: f64,
    span: f64,
    origin: Point64,
    in_pin_band: bool,
    on_anchor_path: bool,
}

impl RadialNode {
    fn offset(self, radii: &[f64]) -> Point64 {
        let (sin, cos) = (self.start + self.span * 0.5).sin_cos();
        let radius = radii[self.depth];
        Point64::new(radius * cos, radius * sin).offset(self.displacement)
    }
}

#[derive(Default)]
struct Ring {
    arc_sum: f64,
    max_diag: f64,
    sector_radius: f64,
}

#[derive(Default)]
struct ComponentPositions {
    anchored: Vec<(NodeId, f64, Point64)>,
    movable: Vec<(NodeId, f64, Point64)>,
}

pub(crate) fn run<S: GraphSource + ?Sized>(
    source: &S,
    input: &PreparedInput,
    tree_source: TreeSource,
    forest: &mut Forest,
    work: &mut WorkBudget,
) -> Result<Placements, LayoutError> {
    let gap = f64::from(input.spacing.nodesep);
    let rank_gap = f64::from(input.spacing.ranksep);
    let gap_between_rings = rank_gap.max(gap);
    work.charge(input.nodes.len())?;
    let mut max_diag: f64 = 0.0;
    let mut plan: Vec<_> = input
        .nodes
        .iter()
        .map(|node| {
            let diag = f64::from(node.size.width).hypot(f64::from(node.size.height));
            max_diag = max_diag.max(diag);
            RadialNode {
                diag,
                demand: ((diag + gap) / rank_gap.max(1.0)).max(1.0),
                ..RadialNode::default()
            }
        })
        .collect();
    let min_ring_step = (max_diag + gap_between_rings).max(1.0);
    let angle_offset = match input.direction {
        LayoutDirection::TopToBottom => -PI / 2.0,
        LayoutDirection::BottomToTop => PI / 2.0,
        LayoutDirection::LeftToRight => 0.0,
        LayoutDirection::RightToLeft => PI,
    };

    forest.prepare(source, input, tree_source, work)?;
    let comp_gap = f64::from(input.spacing.edgesep).max(gap);
    let mut centers = Centers::with_capacity_and_hasher(input.nodes.len(), Default::default());
    let mut occupied_x = Vec::new();
    let mut movable_clusters = Vec::new();
    for component in forest.components() {
        let radii = prepare_rings(
            input,
            forest,
            component,
            &mut plan,
            angle_offset,
            min_ring_step,
            work,
        )?;
        let ComponentPositions { anchored, movable } = place_component(
            input,
            forest,
            component,
            &mut plan,
            &radii,
            tree_source,
            work,
        )?;
        work.charge(anchored.len())?;
        work.charge(movable.len())?;
        if !anchored.is_empty() {
            let (left, right) = horizontal_bounds(&anchored);
            occupied_x.push((left - comp_gap, right + comp_gap));
            centers.extend(anchored.into_iter().map(|(node, _, center)| (node, center)));
        }
        if forest.roots.len() == 1 && occupied_x.is_empty() {
            centers.extend(movable.into_iter().map(|(node, _, center)| (node, center)));
        } else if !movable.is_empty() {
            movable_clusters.push((horizontal_bounds(&movable), movable));
        }
    }
    let frame = if occupied_x.is_empty() {
        CoordinateFrame::NormalizeToMargin
    } else {
        CoordinateFrame::PreserveCanvasCoordinates
    };

    work.charge(occupied_x.len())?;
    occupied_x.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    // A pinned band can straddle other bands. Pack each free cluster on the first
    // available interval, retaining an occupied interval until the cursor passes it.
    let mut occupied_x = occupied_x.into_iter().peekable();
    let mut cursor_x: f64 = 0.0;
    for ((left, right), cluster) in movable_clusters {
        work.charge(cluster.len())?;
        if forest.roots.len() == 1 {
            cursor_x = left;
        }
        let width = right - left;
        while let Some((_, end)) = occupied_x.next_if(|&(start, _)| cursor_x + width > start) {
            work.charge(1)?;
            cursor_x = cursor_x.max(end);
        }
        let offset = Point64::new(cursor_x - left, 0.0);
        centers.extend(
            cluster
                .into_iter()
                .map(|(node, _, center)| (node, center.offset(offset))),
        );
        cursor_x += width + comp_gap;
    }

    work.charge(input.route_edges().len())?;
    let edges = input
        .route_edges()
        .iter()
        .filter(|edge| edge.kind != EdgeKind::Reference);
    placements_from_centers(centers, edges, frame)
}

fn prepare_rings(
    input: &PreparedInput,
    forest: &Forest,
    component: &[u32],
    plan: &mut [RadialNode],
    angle_offset: f64,
    min_ring_step: f64,
    work: &mut WorkBudget,
) -> Result<Vec<f64>, LayoutError> {
    // Reserve outer rings bottom-up. A summary uses its targets' sector and
    // contributes no independent wedge to its parent's angular demand.
    let targets = |index: u32| {
        input
            .summaries
            .get(&input.nodes[index as usize].id)
            .into_iter()
            .flat_map(|summary| &summary.targets)
            .filter_map(|id| forest.indices.get(id).copied())
            .filter(move |&target| forest.parent(target) == forest.parent(index))
    };
    let mut siblings = Vec::new();
    for &index in component.iter().rev() {
        work.charge(1)?;
        if !input.summaries.is_empty() {
            siblings.clear();
            for child in forest.children(index) {
                work.charge(1)?;
                if !input
                    .summaries
                    .contains_key(&input.nodes[child as usize].id)
                {
                    plan[child as usize].sibling_index = siblings.len();
                    siblings.push(child);
                }
            }
        }
        let mut height = 0;
        let mut demand = 0.0;
        let mut outer = 0;
        for child in forest.children(index) {
            let entry = plan[child as usize];
            if let Some(summary) = input.summaries.get(&input.nodes[child as usize].id) {
                work.charge(summary.targets.len())?;
                // A bilateral summary spans the angular sectors of intervening siblings too.
                let mut indices = targets(child)
                    .filter(|&t| !input.summaries.contains_key(&input.nodes[t as usize].id))
                    .map(|t| plan[t as usize].sibling_index);
                if let Some(first) = indices.next() {
                    let (lo, hi) =
                        indices.fold((first, first), |(lo, hi), i| (lo.min(i), hi.max(i)));
                    work.charge(hi - lo + 1)?;
                    let depth = siblings[lo..=hi]
                        .iter()
                        .map(|&t| plan[t as usize].height)
                        .max()
                        .unwrap_or(0);
                    let ring = (depth + 2).max(outer + 1);
                    plan[child as usize].summary_depth = ring;
                    outer = ring + entry.height;
                    height = height.max(outer);
                    continue;
                }
            }
            demand += entry.demand + entry.children_demand;
            height = height.max(1 + entry.height);
        }
        plan[index as usize].height = height;
        plan[index as usize].children_demand = demand;
    }

    let gap = f64::from(input.spacing.nodesep);
    let root = &mut plan[component[0] as usize];
    root.start = angle_offset;
    root.span = TAU;
    let mut rings = Vec::<Ring>::new();
    for &index in component {
        work.charge(1)?;
        let node = plan[index as usize];
        if rings.len() <= node.depth {
            rings.resize_with(node.depth + 1, Ring::default);
        }
        let ring = &mut rings[node.depth];
        ring.arc_sum += node.diag + gap;
        ring.max_diag = ring.max_diag.max(node.diag);
        if node.depth > 0 {
            let denom = if node.span < PI {
                2.0 * (node.span * 0.5).sin()
            } else {
                node.span
            };
            let required = ((node.diag + gap) / denom) * 1.08;
            if !required.is_finite() {
                return Err(LayoutError::InvalidBounds);
            }
            ring.sector_radius = ring.sector_radius.max(required);
        }
        let mut start = node.start;
        for child in forest.children(index) {
            work.charge(1)?;
            let child = &mut plan[child as usize];
            if child.summary_depth != 0 {
                continue;
            }
            let span = node.span * ((child.demand + child.children_demand) / node.children_demand);
            if !span.is_finite() || span <= 0.0 {
                return Err(LayoutError::InvalidBounds);
            }
            child.start = start;
            child.span = span;
            child.depth = node.depth + 1;
            start += span;
        }
        for child in forest.children(index) {
            if plan[child as usize].summary_depth == 0 {
                continue;
            }
            let mut start = f64::INFINITY;
            let mut end = f64::NEG_INFINITY;
            for target in targets(child) {
                work.charge(1)?;
                let target = plan[target as usize];
                start = start.min(target.start);
                end = end.max(target.start + target.span);
            }
            let child = &mut plan[child as usize];
            child.start = start;
            child.span = end - start;
            child.depth = node.depth + child.summary_depth;
        }
    }

    let gap_between_rings = f64::from(input.spacing.ranksep).max(gap);
    let mut radii = vec![0.0; rings.len()];
    for (d, pair) in rings.windows(2).enumerate() {
        work.charge(1)?;
        let [previous, current] = [&pair[0], &pair[1]];
        let clearance = (previous.max_diag + current.max_diag) * 0.5 + gap_between_rings;
        let radius = (radii[d] + clearance.max(min_ring_step * 0.5))
            .max((current.arc_sum / TAU) * 1.15)
            .max(current.sector_radius);
        if !radius.is_finite() {
            return Err(LayoutError::InvalidBounds);
        }
        radii[d + 1] = radius;
    }
    Ok(radii)
}

fn place_component(
    input: &PreparedInput,
    forest: &Forest,
    component: &[u32],
    plan: &mut [RadialNode],
    radii: &[f64],
    tree_source: TreeSource,
    work: &mut WorkBudget,
) -> Result<ComponentPositions, LayoutError> {
    work.charge(component.len())?;
    let anchor = component
        .iter()
        .copied()
        .find(|&index| input.anchor == Some(input.nodes[index as usize].id));
    let root = input.nodes[component[0] as usize];
    let single_with_pins = forest.roots.len() == 1
        && component
            .iter()
            .any(|&index| input.nodes[index as usize].pinned);
    let anchor = anchor.or_else(|| {
        (tree_source == TreeSource::BranchHierarchy && !single_with_pins).then_some(component[0])
    });
    for &index in component {
        if let Some(parent) = forest.parent(index) {
            let offset = input.nodes[index as usize].branch_offset;
            let inherited = plan[parent as usize].displacement;
            plan[index as usize].displacement = if offset.is_finite() {
                inherited.offset(offset.into())
            } else {
                inherited
            };
        }
    }
    let root_origin = if let Some(anchor) = anchor {
        let mut path = Some(anchor);
        while let Some(index) = path {
            work.charge(1)?;
            plan[index as usize].on_anchor_path = true;
            path = forest.parent(index);
        }
        // All rings share this translation. Explicit pins can still shift their own branches.
        input.nodes[anchor as usize]
            .current_center
            .difference(plan[anchor as usize].offset(radii))
    } else if root.pinned || single_with_pins {
        root.current_center
    } else {
        Point64::default()
    };

    let mut positions = ComponentPositions::default();
    for &index in component {
        work.charge(1)?;
        let node = input.nodes[index as usize];
        let mut entry = plan[index as usize];
        let parent = forest.parent(index).map(|index| plan[index as usize]);
        entry.origin = if entry.on_anchor_path {
            root_origin
        } else {
            parent.map_or(root_origin, |parent| parent.origin)
        };
        let offset = entry.offset(radii);
        let center = if node.pinned {
            entry.origin = node.current_center.difference(offset);
            node.current_center
        } else if anchor == Some(index) {
            node.current_center
        } else {
            entry.origin.offset(offset)
        };
        if !center.is_finite() {
            return Err(LayoutError::InvalidBounds);
        }
        entry.in_pin_band =
            anchor.is_some() || node.pinned || parent.is_some_and(|parent| parent.in_pin_band);
        plan[index as usize] = entry;
        let band = if entry.in_pin_band {
            &mut positions.anchored
        } else {
            &mut positions.movable
        };
        band.push((node.id, f64::from(node.size.width) * 0.5, center));
    }
    Ok(positions)
}

fn horizontal_bounds(nodes: &[(NodeId, f64, Point64)]) -> (f64, f64) {
    nodes.iter().fold(
        (f64::INFINITY, f64::NEG_INFINITY),
        |(left, right), &(_, half_width, center)| {
            (
                left.min(center.x - half_width),
                right.max(center.x + half_width),
            )
        },
    )
}
