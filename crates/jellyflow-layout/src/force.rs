use std::collections::HashMap;

use jellyflow::{CanvasRect, CanvasSize, NodeId};
use manatee::algo::fcose::{
    FcoseRandomPolicy, FcoseRandomSource, IndexedCompound, IndexedEdge, IndexedFcoseOptions,
    IndexedGraph, IndexedNode, layout_indexed_with_random_policy_and_work_control,
};

use crate::containers::{anchored_bounds, children_first, padded_bounds};
use crate::freeform::{CenterBounds, resolve_overlaps};
use crate::projection::{
    Centers, CoordinateFrame, Placements, Point64, PreparedInput, PreparedNode,
    placements_from_centers, rect_at, rect_at_center,
};
use crate::work::WorkBudget;
use crate::{GroupPadding, LayoutDirection, LayoutError};

pub(crate) fn run(input: &PreparedInput, work: &mut WorkBudget) -> Result<Placements, LayoutError> {
    work.charge(input.nodes.len())?;
    work.charge(input.edges.len())?;
    if input.nodes.is_empty() {
        return Ok(Placements::new(
            Centers::new(),
            CoordinateFrame::NormalizeToMargin,
        ));
    }
    let (groups, mut cards): (Vec<_>, Vec<_>) = input
        .nodes
        .iter()
        .copied()
        .map(|node| input.pin_anchor(node))
        .partition(|node| node.is_container);
    let group_indices: HashMap<_, _> = groups
        .iter()
        .enumerate()
        .map(|(index, node)| (node.id, index))
        .collect();
    let card_indices: HashMap<_, _> = cards
        .iter()
        .enumerate()
        .map(|(index, node)| (node.id, index))
        .collect();
    let parent = |node: &PreparedNode| {
        node.container
            .and_then(|id| group_indices.get(&id).copied())
    };
    let membership = Membership::new(
        groups.iter().map(parent).collect(),
        cards.iter().map(parent).collect(),
    )?;
    let length = f64::from(input.spacing.ranksep.max(1.0));
    let mut graph = IndexedGraph {
        nodes: cards
            .iter()
            .copied()
            .zip(&membership.cards)
            .map(|(node, &parent)| simulation_node(node, parent))
            .collect(),
        compounds: membership
            .groups
            .iter()
            .map(|&parent| IndexedCompound { parent })
            .collect(),
        edges: Vec::new(),
    };
    let mut proxies = vec![Proxies::default(); groups.len()];
    for (card, parent) in membership.cards.iter().copied().enumerate() {
        if let Some(parent) = parent {
            proxies[parent].insert(card, &cards);
        }
    }
    for &index in &membership.order {
        let proxy = proxies[index];
        if let Some(parent) = membership.groups[index] {
            for card in proxy.cards.into_iter().flatten() {
                proxies[parent].insert(card, &cards);
            }
        }
    }
    for edge in &input.edges {
        let endpoints = |node| {
            card_indices.get(&node).map_or_else(
                || proxies[group_indices[&node]].cards,
                |&index| [Some(index), None],
            )
        };
        let [from, alternate_source] = endpoints(edge.source);
        let [to, alternate_target] = endpoints(edge.target);
        let (Some(mut source), Some(mut target)) = (from, to) else {
            return Err(LayoutError::AlgorithmFailed(format!(
                "fCoSE edge {} has an empty container endpoint",
                edge.id
            )));
        };
        if source == target && edge.source != edge.target {
            // Pick different representatives when an endpoint is already the nearest proxy.
            if let Some(alternate) = alternate_source {
                source = alternate;
            } else if let Some(alternate) = alternate_target {
                target = alternate;
            }
        }
        graph.edges.push(IndexedEdge {
            source,
            target,
            label_width: None,
            label_height: None,
            source_anchor: None,
            target_anchor: None,
            curve_style_segments: false,
            ideal_length: length,
            elasticity: 0.0,
        });
    }

    // Represent empty frames as sized leaves so they still repel their siblings.
    for (index, &node) in groups.iter().enumerate() {
        if membership.empty[index] {
            graph.nodes.push(simulation_node(node, Some(index)));
        }
    }

    let options = IndexedFcoseOptions {
        node_separation: Some(f64::from(input.spacing.nodesep)),
        default_edge_length: Some(length),
        compound_padding: Some(f64::from(input.spacing.nodesep) * 0.5),
        ..IndexedFcoseOptions::default()
    };
    let solved = layout_indexed_with_random_policy_and_work_control(
        &graph,
        &options,
        FcoseRandomPolicy::seeded(FcoseRandomSource::XorShift64Star, options.random_seed),
        work,
    )
    .map_err(|error| match error {
        manatee::Error::WorkFailure(manatee::WorkFailure::Interrupted) => {
            LayoutError::WorkBudgetExceeded
        }
        _ => LayoutError::AlgorithmFailed(format!("fCoSE: {error}")),
    })?;
    if solved.node_positions.len() < cards.len() || solved.compound_bounds.len() != groups.len() {
        return Err(LayoutError::AlgorithmFailed(
            "fCoSE returned incomplete geometry".into(),
        ));
    }

    let pinned = cards.iter().chain(&groups).any(|node| node.pinned);
    for (node, point) in cards.iter_mut().zip(solved.node_positions) {
        if !node.pinned {
            node.current_center = Point64::new(point.x, point.y);
        }
    }
    let mut group_centers: Vec<_> = groups
        .iter()
        .zip(solved.compound_bounds)
        .map(|(node, rect)| {
            if node.pinned {
                node.current_center
            } else {
                Point64::new(rect.left + rect.width * 0.5, rect.top + rect.height * 0.5)
            }
        })
        .collect();
    let padding = input.group_padding;
    let (centers, frame) = if pinned {
        let interiors = shift_into_pinned_frames(
            &mut cards,
            &groups,
            &mut group_centers,
            &membership,
            padding,
            work,
        )?;
        // Manatee has no absolute position constraints. Resolve collisions against fixed cards
        // after moving their siblings into the pinned frames' interiors.
        let centers = resolve_overlaps(
            cards.iter().copied(),
            input.spacing.nodesep,
            input.direction,
            |node, size| {
                let interior = membership.cards[card_indices[&node]]
                    .map_or_else(Interior::default, |parent| interiors[parent]);
                (
                    interior.push_direction(input.direction),
                    interior.center_bounds(size),
                )
            },
            work,
        )?;
        (centers, CoordinateFrame::PreserveCanvasCoordinates)
    } else {
        let centers = cards
            .iter()
            .map(|node| (node.id, node.current_center))
            .collect();
        (centers, CoordinateFrame::NormalizeToMargin)
    };
    let mut placements = Placements::new(centers, frame);
    place_groups(
        &mut placements,
        &cards,
        &groups,
        &group_centers,
        &membership,
        padding,
    )?;
    let mut result = placements_from_centers(placements.nodes, input.route_edges(), frame)?;
    result.sizes = placements.sizes;
    Ok(result)
}

#[derive(Clone, Copy, Default)]
struct Proxies {
    // Keep the two lowest card IDs so a group-to-member edge can use a different card.
    cards: [Option<usize>; 2],
}

impl Proxies {
    fn insert(&mut self, card: usize, cards: &[PreparedNode]) {
        if self.cards.contains(&Some(card)) {
            return;
        }
        if self.cards[0].is_none_or(|best| cards[card].id < cards[best].id) {
            self.cards[1] = self.cards[0];
            self.cards[0] = Some(card);
        } else if self.cards[1].is_none_or(|next| cards[card].id < cards[next].id) {
            self.cards[1] = Some(card);
        }
    }
}

struct Membership {
    groups: Vec<Option<usize>>,
    cards: Vec<Option<usize>>,
    order: Vec<usize>,
    empty: Vec<bool>,
}

impl Membership {
    fn new(groups: Vec<Option<usize>>, cards: Vec<Option<usize>>) -> Result<Self, LayoutError> {
        let order = children_first(&groups);
        if order.len() != groups.len() {
            return Err(LayoutError::AlgorithmFailed(
                "container membership contains a cycle".into(),
            ));
        }
        let mut empty = vec![true; groups.len()];
        for &parent in groups.iter().chain(&cards).flatten() {
            empty[parent] = false;
        }
        Ok(Self {
            groups,
            cards,
            order,
            empty,
        })
    }
}

fn simulation_node(node: PreparedNode, parent: Option<usize>) -> IndexedNode {
    IndexedNode {
        parent,
        width: f64::from(node.size.width),
        height: f64::from(node.size.height),
        x: node.current_center.x,
        y: node.current_center.y,
        bounds_extras: manatee::graph::BoundsExtras::default(),
    }
}

#[derive(Clone, Copy)]
struct Interval {
    min: f64,
    max: f64,
}

impl Default for Interval {
    fn default() -> Self {
        Self {
            min: f64::NEG_INFINITY,
            max: f64::INFINITY,
        }
    }
}

impl Interval {
    fn around(center: f64, length: f32) -> Self {
        let half = f64::from(length) * 0.5;
        Self {
            min: center - half,
            max: center + half,
        }
    }

    fn encloses(self, other: Self) -> bool {
        let tolerance = boundary_tolerance(other.max - other.min);
        other.min >= self.min - tolerance && other.max <= self.max + tolerance
    }

    fn anchored(self, pos: f32, origin: f32, min_size: f32) -> Option<Self> {
        let (pos, origin, min_size) = (f64::from(pos), f64::from(origin), f64::from(min_size));
        if !self.encloses(Self {
            min: pos - origin * min_size,
            max: pos + (1.0 - origin) * min_size,
        }) {
            return None;
        }
        let before = if origin == 0.0 {
            f64::INFINITY
        } else {
            (pos - self.min) / origin
        };
        let after = if origin == 1.0 {
            f64::INFINITY
        } else {
            (self.max - pos) / (1.0 - origin)
        };
        let size = before.min(after).max(min_size);
        Some(Self {
            min: if origin == 0.0 {
                pos
            } else {
                pos - origin * size
            },
            max: if origin == 1.0 {
                pos
            } else {
                pos + (1.0 - origin) * size
            },
        })
    }

    fn inset(self, before: f64, after: f64) -> Self {
        Self {
            min: self.min + before,
            max: self.max - after,
        }
    }

    fn shift_to_enclose(self, other: Self) -> Self {
        Self {
            min: self.min - other.min,
            max: self.max - other.max,
        }
    }

    fn coalesce_roundoff(self, scale: f32) -> Self {
        if self.min > self.max && self.min - self.max <= boundary_tolerance(f64::from(scale)) {
            Self {
                min: self.min,
                max: self.min,
            }
        } else {
            self
        }
    }

    fn min_shift(self, scale: f32) -> Option<f64> {
        let bounds = self.coalesce_roundoff(scale);
        (bounds.min <= bounds.max).then(|| 0.0_f64.clamp(bounds.min, bounds.max))
    }
}

fn boundary_tolerance(scale: f64) -> f64 {
    // Canvas dimensions and padding originate as f32 even though the solver uses f64.
    1e-4 * scale.max(1.0)
}

fn rect_intervals(rect: CanvasRect) -> (Interval, Interval) {
    let left = f64::from(rect.left());
    let top = f64::from(rect.top());
    (
        Interval {
            min: left,
            max: left + f64::from(rect.size.width),
        },
        Interval {
            min: top,
            max: top + f64::from(rect.size.height),
        },
    )
}

#[derive(Clone, Copy, Default)]
struct Interior {
    x: Interval,
    y: Interval,
    owner: Option<usize>,
}

impl Interior {
    fn center_bounds(self, size: CanvasSize) -> Option<CenterBounds> {
        let x = self
            .x
            .inset(f64::from(size.width) * 0.5, f64::from(size.width) * 0.5)
            .coalesce_roundoff(size.width);
        let y = self
            .y
            .inset(f64::from(size.height) * 0.5, f64::from(size.height) * 0.5)
            .coalesce_roundoff(size.height);
        self.owner.map(|_| CenterBounds {
            min: Point64::new(x.min, y.min),
            max: Point64::new(x.max, y.max),
        })
    }

    fn constrain(
        self,
        shifts: &mut [(Interval, Interval)],
        node: PreparedNode,
        center: Point64,
    ) -> Result<(), LayoutError> {
        let Some(owner) = self.owner else {
            return Ok(());
        };
        let x = Interval::around(center.x, node.size.width);
        let y = Interval::around(center.y, node.size.height);
        if node.pinned {
            if !self.x.encloses(x) || !self.y.encloses(y) {
                return Err(LayoutError::AlgorithmFailed(format!(
                    "pinned member {} is outside its container interior",
                    node.id
                )));
            }
        } else {
            let x = self.x.shift_to_enclose(x);
            let y = self.y.shift_to_enclose(y);
            let (dx, dy) = &mut shifts[owner];
            dx.min = dx.min.max(x.min);
            dx.max = dx.max.min(x.max);
            dy.min = dy.min.max(y.min);
            dy.max = dy.max.min(y.max);
        }
        Ok(())
    }

    fn push_direction(self, preferred: LayoutDirection) -> LayoutDirection {
        [
            preferred,
            LayoutDirection::LeftToRight,
            LayoutDirection::TopToBottom,
            LayoutDirection::RightToLeft,
            LayoutDirection::BottomToTop,
        ]
        .into_iter()
        .find(|direction| match direction {
            LayoutDirection::LeftToRight => self.x.max.is_infinite(),
            LayoutDirection::RightToLeft => self.x.min.is_infinite(),
            LayoutDirection::TopToBottom => self.y.max.is_infinite(),
            LayoutDirection::BottomToTop => self.y.min.is_infinite(),
        })
        .unwrap_or(preferred)
    }
}

fn shift_into_pinned_frames(
    cards: &mut [PreparedNode],
    groups: &[PreparedNode],
    group_centers: &mut [Point64],
    membership: &Membership,
    padding: GroupPadding,
    work: &mut WorkBudget,
) -> Result<Vec<Interior>, LayoutError> {
    work.charge(groups.len())?;
    work.charge(cards.len())?;
    let mut interiors = vec![Interior::default(); groups.len()];
    let mut shifts = vec![(Interval::default(), Interval::default()); groups.len()];
    for &index in membership.order.iter().rev() {
        let group = groups[index];
        let mut available =
            membership.groups[index].map_or_else(Interior::default, |parent| interiors[parent]);
        if membership.empty[index] {
            available.constrain(&mut shifts, group, group_centers[index])?;
        }
        if group.pinned {
            let bounds = if group.fixed_bounds {
                let rect = rect_at(group.pos, group.size, group.origin)
                    .ok_or(LayoutError::InvalidNodeGeometry(group.id))?;
                let (x, y) = rect_intervals(rect);
                (available.x.encloses(x) && available.y.encloses(y)).then_some((x, y))
            } else {
                available
                    .x
                    .anchored(group.pos.x, group.origin.0, group.size.width)
                    .zip(
                        available
                            .y
                            .anchored(group.pos.y, group.origin.1, group.size.height),
                    )
            };
            let Some((x, y)) = bounds else {
                return Err(pinned_frame_error(group.id));
            };
            available = Interior {
                x,
                y,
                owner: Some(index),
            };
        }
        interiors[index] = Interior {
            x: available
                .x
                .inset(f64::from(padding.left), f64::from(padding.right)),
            y: available
                .y
                .inset(f64::from(padding.top), f64::from(padding.bottom)),
            owner: available.owner,
        };
    }
    for (card, parent) in cards.iter().zip(&membership.cards) {
        if let Some(parent) = parent {
            interiors[*parent].constrain(&mut shifts, *card, card.current_center)?;
        }
    }
    let shifts = shifts
        .into_iter()
        .zip(groups)
        .map(|((x, y), group)| {
            Ok(Point64::new(
                x.min_shift(group.size.width)
                    .ok_or_else(|| pinned_frame_error(group.id))?,
                y.min_shift(group.size.height)
                    .ok_or_else(|| pinned_frame_error(group.id))?,
            ))
        })
        .collect::<Result<Vec<_>, LayoutError>>()?;
    let shift = |parent: Option<usize>| {
        parent
            .and_then(|parent| interiors[parent].owner)
            .map_or_else(Point64::default, |owner| shifts[owner])
    };
    for (card, &parent) in cards.iter_mut().zip(&membership.cards) {
        if !card.pinned {
            card.current_center = card.current_center.offset(shift(parent));
            if let Some(bounds) =
                parent.and_then(|parent| interiors[parent].center_bounds(card.size))
            {
                // Remove roundoff introduced when translating the simulation to a frame boundary.
                card.current_center.x = card.current_center.x.max(bounds.min.x).min(bounds.max.x);
                card.current_center.y = card.current_center.y.max(bounds.min.y).min(bounds.max.y);
            }
        }
    }
    for (index, &parent) in membership.groups.iter().enumerate() {
        if membership.empty[index] && !groups[index].pinned {
            group_centers[index] = group_centers[index].offset(shift(parent));
        }
    }
    Ok(interiors)
}

fn place_groups(
    placements: &mut Placements,
    cards: &[PreparedNode],
    groups: &[PreparedNode],
    group_centers: &[Point64],
    membership: &Membership,
    padding: GroupPadding,
) -> Result<(), LayoutError> {
    let mut member_bounds = vec![None; groups.len()];
    for (card, &parent) in cards.iter().zip(&membership.cards) {
        if let Some(parent) = parent {
            let rect = rect_at_center(placements.nodes[&card.id], card.size)
                .ok_or(LayoutError::InvalidNodeGeometry(card.id))?;
            add_bounds(&mut member_bounds[parent], rect)?;
        }
    }
    for &index in &membership.order {
        let node = groups[index];
        let (rect, center) = if let Some(members) = member_bounds[index] {
            let padded = padded_bounds(members, padding).ok_or(LayoutError::InvalidBounds)?;
            let rect = if node.fixed_bounds {
                rect_at(node.pos, node.size, node.origin)
                    .filter(|&rect| {
                        let (x, y) = rect_intervals(rect);
                        let (padded_x, padded_y) = rect_intervals(padded);
                        x.encloses(padded_x) && y.encloses(padded_y)
                    })
                    .ok_or_else(|| pinned_frame_error(node.id))?
            } else if node.pinned {
                anchored_bounds(node.pos, node.origin, node.size, padded)
                    .ok_or_else(|| pinned_frame_error(node.id))?
            } else {
                padded
            };
            let center = Point64::new(
                f64::from(rect.left()) + f64::from(rect.size.width) * 0.5,
                f64::from(rect.top()) + f64::from(rect.size.height) * 0.5,
            );
            (rect, center)
        } else {
            let center = group_centers[index];
            let rect = rect_at_center(center, node.size)
                .ok_or(LayoutError::InvalidNodeGeometry(node.id))?;
            (rect, center)
        };
        placements.nodes.insert(node.id, center);
        if !membership.empty[index] && !node.fixed_bounds {
            placements.sizes.insert(node.id, rect.size);
        }
        if let Some(parent) = membership.groups[index] {
            add_bounds(&mut member_bounds[parent], rect)?;
        }
    }
    Ok(())
}

fn pinned_frame_error(node: NodeId) -> LayoutError {
    LayoutError::AlgorithmFailed(format!(
        "pinned container {node} cannot enclose its members at its origin"
    ))
}

fn add_bounds(bounds: &mut Option<CanvasRect>, rect: CanvasRect) -> Result<(), LayoutError> {
    *bounds = Some(match *bounds {
        Some(bounds) => bounds.union(rect).ok_or(LayoutError::InvalidBounds)?,
        None => rect,
    });
    Ok(())
}
