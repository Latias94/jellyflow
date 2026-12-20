use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

use jellyflow::{CanvasRect, CanvasSize, GraphSource, NodeId};

use crate::projection::{
    Centers, CoordinateFrame, Placements, Point64, PreparedInput, checked_f32, checked_point,
    placements_from_centers,
};
use crate::work::WorkBudget;
use crate::{
    LayoutAlgorithm, LayoutError, LayoutRequest, LayoutResult, TimelineAxis, TimelineItemSpec,
    TimelineOptions, TimelinePosition, TimelineScale,
};

/// Padded backdrop of a single swimlane, including all of its tracks.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct TimelineLaneBand {
    pub lane: usize,
    pub rect: CanvasRect,
}

/// A swimlane band on a timeline.
pub type TimelineBand = TimelineLaneBand;

/// Shared canvas coordinates for drawing lane backgrounds and time dividers.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct TimelineGeometry {
    pub axis: TimelineAxis,
    /// In lane index order, including empty lanes.
    pub lanes: Vec<TimelineLaneBand>,
    /// Sorted (time, canvas coordinate) pairs for dated points and both span endpoints.
    pub ticks: Vec<(f64, f32)>,
    /// Leading edge of the first undated card, if any.
    pub undated_start: Option<f32>,
    /// Content range along the axis, including undated cards and excluding lane padding.
    pub axis_bounds: (f32, f32),
}

/// Returns the solved bands for a timeline request, or an empty vector for other layouts.
/// The result captures the original measurements and translation, so this does not read
/// the graph again. Borrow [`LayoutResult::timeline`] directly to avoid copying bands.
#[must_use]
pub fn compute_timeline_bands<S: GraphSource + ?Sized>(
    _source: &S,
    request: &LayoutRequest,
    result: &LayoutResult,
) -> Vec<TimelineLaneBand> {
    match (&request.algorithm, &result.timeline) {
        (LayoutAlgorithm::Timeline(_), Some(geometry)) => geometry.lanes.clone(),
        _ => Vec::new(),
    }
}

impl TimelineAxis {
    // Solve once in (time, cross-axis) coordinates. Transposition is its own inverse.
    fn orient(self, a: f64, b: f64) -> (f64, f64) {
        match self {
            Self::Horizontal => (a, b),
            Self::Vertical => (b, a),
        }
    }

    fn dimensions(self, size: CanvasSize) -> (f64, f64) {
        self.orient(size.width.into(), size.height.into())
    }
}

/// Retain double precision until projection applies the scope or anchor translation.
pub(crate) struct TimelinePlan {
    axis: TimelineAxis,
    padding: f64,
    end: f64,
    lanes: Vec<(f64, f64)>,
    ticks: Vec<(f64, f64)>,
    undated_start: Option<f64>,
}

impl TimelinePlan {
    pub(crate) fn finish(self, shift: Point64) -> Result<TimelineGeometry, LayoutError> {
        let (along, across) = self.axis.orient(shift.x, shift.y);
        let canvas = |v| checked_f32(v).ok_or(LayoutError::InvalidBounds);
        let project = |v| canvas(along + v);
        let mut lanes = Vec::with_capacity(self.lanes.len());
        for (lane, (offset, breadth)) in self.lanes.into_iter().enumerate() {
            let (x, y) = self.axis.orient(along, across + offset);
            let (w, h) = self.axis.orient(self.end + self.padding, breadth);
            let rect = CanvasRect::new(
                checked_point(x, y).ok_or(LayoutError::InvalidBounds)?,
                CanvasSize::new(canvas(w)?, canvas(h)?),
            );
            if !rect.is_finite() {
                return Err(LayoutError::InvalidBounds);
            }
            lanes.push(TimelineLaneBand { lane, rect });
        }
        let mut ticks = Vec::with_capacity(self.ticks.len());
        for (time, offset) in self.ticks {
            let coordinate = project(offset)?;
            if ticks.last().is_some_and(|&(_, prev)| prev >= coordinate) {
                return Err(LayoutError::InvalidBounds);
            }
            ticks.push((time, coordinate));
        }
        let undated_start = self.undated_start.map(project).transpose()?;
        if let Some(start) = undated_start
            && start >= project(self.end)?
        {
            return Err(LayoutError::InvalidBounds);
        }
        Ok(TimelineGeometry {
            axis: self.axis,
            lanes,
            ticks,
            undated_start,
            axis_bounds: (project(self.padding)?, project(self.end)?),
        })
    }
}

fn validate(options: &TimelineOptions) -> Result<(), LayoutError> {
    if [
        options.column_gap,
        options.undated_gap,
        options.min_lane_breadth,
        options.lane_padding.width,
        options.lane_padding.height,
    ]
    .iter()
    .any(|&v| !v.is_finite() || v < 0.0)
    {
        return Err(LayoutError::InvalidOptions(
            "timeline distances must be finite and non-negative",
        ));
    }
    if let TimelineScale::Linear {
        pixels_per_unit,
        min_step_px,
        max_gap_px,
    } = options.scale
        && (!pixels_per_unit.is_finite()
            || pixels_per_unit <= 0.0
            || !min_step_px.is_finite()
            || min_step_px < 0.0
            || max_gap_px.is_some_and(|max| !max.is_finite() || max <= 0.0 || max < min_step_px))
    {
        return Err(LayoutError::InvalidOptions(
            "invalid linear timeline scale or step bounds",
        ));
    }
    Ok(())
}

struct Card {
    node: NodeId,
    lane: usize,
    order: Order,
    tie_break: i64,
    length: f64,
    breadth: f64,
    start: f64,
    track: usize,
}

// A span's end contributes a tick even if no card begins there.
fn columns(
    items: impl Iterator<Item = (TimelinePosition, f64)>,
    options: &TimelineOptions,
    padding: f64,
) -> Result<Vec<(f64, f64)>, LayoutError> {
    let mut values = Vec::new();
    for (position, length) in items {
        let (start, end) = match position {
            TimelinePosition::Point(at) => (at, at),
            TimelinePosition::Span { start, end } => (start, end),
            TimelinePosition::Undated { .. } => continue,
        };
        if !start.is_finite() || !end.is_finite() || start > end {
            return Err(LayoutError::InvalidOptions(
                "timeline times must be finite and spans ordered",
            ));
        }
        values.push((start, length));
        if end != start {
            values.push((end, 0.0));
        }
    }
    values.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    let mut ticks = Vec::new();
    let mut offset = padding;
    let mut previous: Option<(f64, f64)> = None;
    for group in values.chunk_by(|a, b| a.0 == b.0) {
        let time = group[0].0;
        if let Some((prior, width)) = previous {
            offset += match options.scale {
                TimelineScale::Compressed => {
                    (width + f64::from(options.column_gap.max(options.item_gap))).max(1.0)
                }
                TimelineScale::Linear {
                    pixels_per_unit,
                    min_step_px,
                    max_gap_px,
                } => {
                    let delta: f64 = time - prior;
                    (delta * f64::from(pixels_per_unit))
                        .max(f64::from(min_step_px))
                        .min(max_gap_px.map_or(f64::INFINITY, f64::from))
                }
            };
        }
        ticks.push((time, offset));
        let width = group.iter().map(|&(_, length)| length).fold(0.0, f64::max);
        previous = Some((time, width));
    }
    Ok(ticks)
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Order {
    Dated(usize, usize),
    Undated(i64),
}

fn rank(ticks: &[(f64, f64)], time: f64) -> usize {
    ticks.partition_point(|&(value, _)| value < time)
}

// Both heaps use integer keys. The first releases tracks at the first eligible tick,
// and the second reuses the lowest free track regardless of release order.
fn pack_lane(cards: &mut [Card], plan: &mut TimelinePlan, options: &TimelineOptions) -> Vec<f64> {
    let gap = f64::from(options.item_gap);
    let mut busy = BinaryHeap::new();
    let mut free = BinaryHeap::new();
    let mut breadths: Vec<f64> = Vec::new();
    let mut cursor = plan.undated_start.unwrap_or(plan.padding);
    for card in cards {
        if let Order::Dated(first, last) = card.order {
            while let Some(&Reverse((release, track))) = busy.peek() {
                if release > first {
                    break;
                }
                busy.pop();
                free.push(Reverse(track));
            }
            card.track = free.pop().map_or(breadths.len(), |Reverse(track)| track);
            let until = (card.start + card.length).max(plan.ticks[last].1) + gap;
            let release = plan
                .ticks
                .partition_point(|&(_, at)| at < until)
                .max(last + 1);
            busy.push(Reverse((release, card.track)));
        } else {
            card.start = cursor;
            cursor += card.length + gap;
        }
        plan.end = plan.end.max(card.start + card.length);
        if card.track == breadths.len() {
            breadths.push(card.breadth);
        } else {
            breadths[card.track] = breadths[card.track].max(card.breadth);
        }
    }
    breadths
}

fn prepare(
    input: &PreparedInput,
    options: &TimelineOptions,
    work: &mut WorkBudget,
) -> Result<(TimelinePlan, Vec<Card>), LayoutError> {
    validate(options)?;
    work.charge(options.items.len())?;
    work.charge(input.nodes.len())?;
    let specs: HashMap<_, _> = options.items.iter().map(|spec| (spec.node, spec)).collect();
    let (padding, _) = options.axis.dimensions(options.lane_padding);
    let items: Vec<_> = input
        .nodes
        .iter()
        .enumerate()
        .map(|(index, node)| {
            let spec = specs.get(&node.id).copied().cloned().unwrap_or_else(|| {
                TimelineItemSpec::new(
                    node.id,
                    0,
                    TimelinePosition::Undated {
                        relative_order: index as i64,
                    },
                )
            });
            (spec, options.axis.dimensions(node.size))
        })
        .collect();
    let ticks = columns(
        items
            .iter()
            .map(|(spec, (length, _))| (spec.position, *length)),
        options,
        padding,
    )?;
    let mut end = ticks.last().map_or(padding, |&(_, offset)| offset);
    let mut has_undated = false;
    let mut count = options.lane_count.unwrap_or(0);
    let mut cards = Vec::with_capacity(items.len());
    for (spec, (length, breadth)) in items {
        let lane = spec.lane;
        count = count.max(
            lane.checked_add(1)
                .ok_or(LayoutError::InvalidOptions("timeline lane index overflow"))?,
        );
        let order = match spec.position {
            TimelinePosition::Point(at) => {
                let index = rank(&ticks, at);
                Order::Dated(index, index)
            }
            TimelinePosition::Span { start, end } => {
                Order::Dated(rank(&ticks, start), rank(&ticks, end))
            }
            TimelinePosition::Undated { relative_order } => Order::Undated(relative_order),
        };
        let start = match order {
            Order::Dated(first, _) => {
                let start = ticks[first].1;
                end = end.max(start + length);
                start
            }
            Order::Undated(_) => {
                has_undated = true;
                0.0
            }
        };
        cards.push(Card {
            node: spec.node,
            lane,
            order,
            tie_break: spec.tie_break,
            length,
            breadth,
            start,
            track: 0,
        });
    }
    work.charge(count)?;
    let mut lanes = Vec::new();
    lanes
        .try_reserve_exact(count)
        .map_err(|_| LayoutError::InvalidOptions("too many timeline lanes"))?;
    cards.sort_unstable_by_key(|c| (c.lane, c.order, c.tie_break, c.node));
    let undated_start = has_undated.then(|| {
        if ticks.is_empty() {
            padding
        } else {
            end + f64::from(options.undated_gap.max(options.item_gap))
        }
    });
    lanes.resize(count, (0.0, 0.0));
    let plan = TimelinePlan {
        axis: options.axis,
        padding,
        end,
        lanes,
        ticks,
        undated_start,
    };
    Ok((plan, cards))
}

pub(crate) fn run(
    input: &PreparedInput,
    options: &TimelineOptions,
    work: &mut WorkBudget,
) -> Result<Placements, LayoutError> {
    let (mut plan, mut cards) = prepare(input, options, work)?;
    let (_, inset) = options.axis.dimensions(options.lane_padding);
    let mut centers = Centers::with_capacity(cards.len());
    let mut cross = 0.0;
    let mut remaining = cards.as_mut_slice();
    for lane in 0..plan.lanes.len() {
        let len = remaining.partition_point(|card| card.lane == lane);
        let (group, rest) = remaining.split_at_mut(len);
        remaining = rest;
        let mut tracks = pack_lane(group, &mut plan, options);
        let mut offset = cross + inset;
        for (index, track) in tracks.iter_mut().enumerate() {
            if index != 0 {
                offset += f64::from(options.track_gap);
            }
            let breadth = *track;
            *track = offset;
            offset += breadth;
        }
        for card in group {
            let (x, y) = options.axis.orient(
                card.start + card.length * 0.5,
                tracks[card.track] + card.breadth * 0.5,
            );
            centers.insert(card.node, Point64::new(x, y));
        }
        let breadth = (offset - cross + inset).max(f64::from(options.min_lane_breadth));
        plan.lanes[lane] = (cross, breadth);
        cross += breadth + f64::from(options.lane_gap);
    }
    let mut placements = placements_from_centers(
        centers,
        input.route_edges(),
        CoordinateFrame::NormalizeToMargin,
    )?;
    placements.timeline = Some(plan);
    Ok(placements)
}

#[cfg(test)]
mod tests {
    use super::*;
    use TimelinePosition::{Point, Span, Undated};

    #[test]
    fn linear_steps_use_elapsed_time_and_cap_even_overflowing_deltas() {
        let options = TimelineOptions::default().with_scale(TimelineScale::Linear {
            pixels_per_unit: 4.0,
            min_step_px: 2.0,
            max_gap_px: Some(64.0),
        });
        let items = [
            (Point(5.0), 100.),
            (Point(2.0), 90.),
            (Point(2.25), 120.),
            (Point(2000.0), 80.),
        ];
        assert_eq!(
            columns(items.into_iter(), &options, 10.).unwrap(),
            [(2., 10.), (2.25, 12.), (5., 23.), (2000., 87.)]
        );
        let extreme = [(
            Span {
                start: -f64::MAX,
                end: f64::MAX,
            },
            20.,
        )];
        assert_eq!(
            columns(extreme.into_iter(), &options, 0.).unwrap()[1].1,
            64.
        );
    }

    #[test]
    fn compressed_columns_merge_signed_zero_and_skip_undated_cards() {
        let options = TimelineOptions::default()
            .with_column_gap(0.)
            .with_item_gap(0.);
        let items = [
            (Point(-0.0), 64.),
            (
                Span {
                    start: 0.0,
                    end: 2.0,
                },
                90.,
            ),
            (Undated { relative_order: 1 }, 240.),
            (Point(3.0), 36.),
        ];
        let ticks = columns(items.into_iter(), &options, 0.).unwrap();
        assert_eq!(ticks.len(), 3);
        assert_eq!(ticks[0], (0., 0.));
        assert_eq!(ticks[1], (2., 90.));
        assert!(ticks[2].1 > ticks[1].1);
    }
}
