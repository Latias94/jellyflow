use rustc_hash::{FxHashMap, FxHashSet};
use std::cmp::Reverse;
use std::collections::BinaryHeap;

use jellyflow::{CanvasRect, CanvasSize, GraphSource, NodeId};
use serde::{Deserialize, Serialize};

use crate::projection::{
    Centers, CoordinateFrame, Placements, Point64, PreparedInput, checked_f32, checked_point,
    placements_from_centers, rect_at,
};
use crate::work::WorkBudget;
use crate::{
    LayoutAlgorithm, LayoutError, LayoutNodePosition, LayoutRequest, LayoutResult, TimelineAxis,
    TimelineItemSpec, TimelineOptions, TimelinePosition, TimelineScale,
};

// Both dense buffers coexist during projection. At 65,536 lanes their combined
// payload is at most 2.5 MiB on 32- and 64-bit targets, even for a single sparse item.
const MAX_DENSE_TIMELINE_LANES: usize = 65_536;

/// Optional document binding for one timeline lane, in lane-index order.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct TimelineLane {
    /// An expanded, visible container whose geometry follows the solved lane band.
    pub container: Option<NodeId>,
}

impl TimelineLane {
    #[must_use]
    pub const fn with_container(mut self, container: NodeId) -> Self {
        self.container = Some(container);
        self
    }
}

fn buffer<T>(len: usize) -> Result<Vec<T>, LayoutError> {
    let mut values = Vec::new();
    values
        .try_reserve_exact(len)
        .map_err(|_| LayoutError::InvalidOptions("timeline capacity exceeded"))?;
    Ok(values)
}

/// Padded backdrop of a single swimlane, including all of its tracks.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct TimelineLaneBand {
    pub lane: usize,
    pub rect: CanvasRect,
}

/// A swimlane band on a timeline.
pub type TimelineBand = TimelineLaneBand;

/// The occupied interval along the time axis for cards starting at one tick.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct TimelineTickSpan {
    pub time: f64,
    pub start: f32,
    pub end: f32,
}

impl TimelineTickSpan {
    pub fn center(self) -> f32 {
        self.start + (self.end - self.start) * 0.5
    }

    pub fn width(self) -> f32 {
        (self.end - self.start).max(0.0)
    }
}

/// Shared canvas coordinates for drawing lane backgrounds and time dividers.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct TimelineGeometry {
    pub axis: TimelineAxis,
    /// In lane index order, including empty lanes.
    pub lanes: Vec<TimelineLaneBand>,
    /// Sorted (time, canvas coordinate) pairs for dated points and both span endpoints.
    pub ticks: Vec<(f64, f32)>,
    /// Occupied intervals in tick order. A tick with no starting card has zero width.
    pub tick_spans: Vec<TimelineTickSpan>,
    /// Leading edge of the first undated card, if any.
    pub undated_start: Option<f32>,
    /// Content range along the axis, including undated cards and excluding lane padding.
    pub axis_bounds: (f32, f32),
}

impl TimelineGeometry {
    /// Interpolate between strictly increasing tick starts, independently of card widths.
    /// Tick times round-trip exactly. Times outside the dated range return
    /// the corresponding axis bound.
    pub fn coord_for_time(&self, time: f64) -> Option<f32> {
        if !time.is_finite() {
            return None;
        }
        let tick_index = self.ticks.partition_point(|&(tick, _)| tick < time);
        let Some(&(next_time, next_coord)) = self.ticks.get(tick_index) else {
            return self.ticks.last().map(|_| self.axis_bounds.1);
        };
        if time == next_time {
            return Some(next_coord);
        }
        if tick_index == 0 {
            return Some(self.axis_bounds.0);
        }
        let (prev_time, prev_coord) = self.ticks[tick_index - 1];
        let elapsed = next_time - prev_time;
        let fraction = if elapsed.is_finite() {
            (time - prev_time) / elapsed
        } else {
            (time * 0.5 - prev_time * 0.5) / (next_time * 0.5 - prev_time * 0.5)
        };
        let start = f64::from(prev_coord);
        let coord = (start + (f64::from(next_coord) - start) * fraction) as f32;
        Some(coord.min(next_coord))
    }

    /// Invert the tick-start interpolation, clamping at the first and last ticks.
    pub fn time_for_coord(&self, coord: f32) -> Option<f64> {
        if !coord.is_finite() {
            return None;
        }
        let tick_index = self.ticks.partition_point(|&(_, tick)| tick < coord);
        let Some(&(next_time, next_coord)) = self.ticks.get(tick_index) else {
            return self.ticks.last().map(|&(time, _)| time);
        };
        if coord == next_coord || tick_index == 0 {
            return Some(next_time);
        }
        let (prev_time, prev_coord) = self.ticks[tick_index - 1];
        let start = f64::from(prev_coord);
        let fraction = (f64::from(coord) - start) / (f64::from(next_coord) - start);
        let elapsed = next_time - prev_time;
        let time = if elapsed.is_finite() {
            prev_time + elapsed * fraction
        } else {
            let start = prev_time * 0.5;
            (start + (next_time * 0.5 - start) * fraction) * 2.0
        };
        Some(time.min(next_time))
    }

    /// Return the divider leading into the first tick at or after `time`.
    /// Outside the dividers between ticks, use the padded lane edge when available.
    pub fn divider_before_time(&self, time: f64) -> Option<f32> {
        if !time.is_finite() || self.tick_spans.is_empty() {
            return None;
        }
        let i = self.tick_spans.partition_point(|tick| tick.time < time);
        if i == 0 {
            return Some(
                self.lanes
                    .first()
                    .map_or(self.axis_bounds.0, |lane| self.axis.edges(lane.rect).0)
                    .min(self.tick_spans[0].start),
            );
        }
        if i == self.tick_spans.len() {
            return Some(
                self.lanes
                    .first()
                    .map_or(self.axis_bounds.1, |lane| self.axis.edges(lane.rect).2)
                    .max(self.tick_spans[i - 1].start),
            );
        }
        let next = self.tick_spans[i].start;
        // Use the gap midpoint when there is room, or the next start for
        // overlapping columns. Each divider stays between consecutive starts.
        Some(self.tick_spans[i - 1].end.min(next).midpoint(next))
    }
}

/// Returns the solved bands for a timeline request, or an empty vector for other layouts.
/// The result captures the original measurements and translation, so this does not read
/// the graph again. Borrow [`LayoutResult::timeline_bands`] to avoid copying bands.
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

    fn edges(self, rect: CanvasRect) -> (f32, f32, f32, f32) {
        match self {
            Self::Horizontal => (rect.left(), rect.top(), rect.right(), rect.bottom()),
            Self::Vertical => (rect.top(), rect.left(), rect.bottom(), rect.right()),
        }
    }

    fn dimensions(self, size: CanvasSize) -> (f64, f64) {
        self.orient(size.width.into(), size.height.into())
    }
}

/// Retain double precision until projection applies the scope or anchor translation.
pub(crate) struct TimelinePlan {
    axis: TimelineAxis,
    lane_gap: f32,
    track_gap: f32,
    item_gap: f32,
    undated_gap: f32,
    padding: f64,
    end: f64,
    lanes: Vec<(f64, f64)>,
    ticks: Vec<(f64, f64)>,
    undated_start: Option<f64>,
    cards: Vec<Card>,
    rects: Vec<CanvasRect>,
}

impl TimelinePlan {
    // Projection emits rectangles in input order, including the exact authored anchor.
    pub(crate) fn record_rect(&mut self, rect: CanvasRect) {
        self.rects.push(rect);
    }

    pub(crate) fn finish(
        self,
        shift: Point64,
        work: &mut WorkBudget,
    ) -> Result<TimelineGeometry, LayoutError> {
        work.charge(self.lanes.len())?;
        work.charge(self.ticks.len().saturating_mul(2))?;
        work.charge(self.cards.len().saturating_mul(3))?;
        let (along, across) = self.axis.orient(shift.x, shift.y);
        let canvas = |v| checked_f32(v).ok_or(LayoutError::InvalidBounds);
        let project = |v| canvas(along + v);
        let mut lanes = buffer(self.lanes.len())?;
        let mut previous_band_end = f32::NEG_INFINITY;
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
            let (_, start, _, end) = self.axis.edges(rect);
            if gap_collapsed(previous_band_end, start, self.lane_gap) {
                return Err(LayoutError::InvalidBounds);
            }
            previous_band_end = end;
            lanes.push(TimelineLaneBand { lane, rect });
        }
        let mut ticks = buffer(self.ticks.len())?;
        for (time, offset) in self.ticks {
            let coordinate = project(offset)?;
            if ticks.last().is_some_and(|&(_, prev)| prev >= coordinate) {
                return Err(LayoutError::InvalidBounds);
            }
            ticks.push((time, coordinate));
        }
        validate_cards(
            self.axis,
            &lanes,
            &self.cards,
            &self.rects,
            &ticks,
            (self.item_gap, self.track_gap, self.undated_gap),
        )?;
        let mut tick_spans = buffer(ticks.len())?;
        tick_spans.extend(ticks.iter().map(|&(time, start)| TimelineTickSpan {
            time,
            start,
            end: start,
        }));
        for card in self.cards {
            if let Order::Dated(first, _) = card.order {
                let span = &mut tick_spans[first];
                span.end = span
                    .end
                    .max(self.axis.edges(self.rects[card.input_index]).2);
            }
        }
        let undated_start = self.undated_start.map(project).transpose()?;
        if let Some(start) = undated_start
            && (start >= project(self.end)?
                || ticks
                    .last()
                    .is_some_and(|&(_, end)| gap_collapsed(end, start, self.undated_gap)))
        {
            return Err(LayoutError::InvalidBounds);
        }
        Ok(TimelineGeometry {
            axis: self.axis,
            lanes,
            ticks,
            tick_spans,
            undated_start,
            axis_bounds: (project(self.padding)?, project(self.end)?),
        })
    }
}

fn gap_collapsed(end: f32, start: f32, gap: f32) -> bool {
    end > start || (end == start && gap > 0.)
}

// Cards arrive in chronological order on each track. Distinct ticks alone do
// not guarantee separation after rounding the translated card origins.
fn validate_cards(
    axis: TimelineAxis,
    lanes: &[TimelineLaneBand],
    cards: &[Card],
    rects: &[CanvasRect],
    ticks: &[(f64, f32)],
    (item_gap, track_gap, undated_gap): (f32, f32, f32),
) -> Result<(), LayoutError> {
    let mut dated_end = f32::NEG_INFINITY;
    let mut undated_start = f32::INFINITY;
    let mut tracks = Vec::new();
    for group in cards.chunk_by(|a, b| a.lane == b.lane) {
        let (left, top, right, bottom) = axis.edges(lanes[group[0].lane].rect);
        tracks.clear();
        tracks
            .try_reserve_exact(group.len())
            .map_err(|_| LayoutError::InvalidOptions("too many timeline tracks"))?;
        for card in group {
            let (start, low, end, high) = axis.edges(rects[card.input_index]);
            if start >= end
                || low >= high
                || start < left
                || end > right
                || low < top
                || high > bottom
            {
                return Err(LayoutError::InvalidBounds);
            }
            if card.track == tracks.len() {
                tracks.push((f32::NEG_INFINITY, f32::INFINITY, f32::NEG_INFINITY));
            }
            let (last, min, max) = &mut tracks[card.track];
            if gap_collapsed(*last, start, item_gap) {
                return Err(LayoutError::InvalidBounds);
            }
            *last = end;
            *min = min.min(low);
            *max = max.max(high);
            match card.order {
                Order::Dated(first, _) => {
                    if start != ticks[first].1 {
                        return Err(LayoutError::InvalidBounds);
                    }
                    dated_end = dated_end.max(end);
                }
                Order::Undated(_) => undated_start = undated_start.min(start),
            }
        }
        if tracks
            .windows(2)
            .any(|pair| gap_collapsed(pair[0].2, pair[1].1, track_gap))
        {
            return Err(LayoutError::InvalidBounds);
        }
    }
    if gap_collapsed(dated_end, undated_start, undated_gap) {
        return Err(LayoutError::InvalidBounds);
    }
    Ok(())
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
    input_index: usize,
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
    items: impl ExactSizeIterator<Item = (TimelinePosition, f64)>,
    options: &TimelineOptions,
    padding: f64,
    work: &mut WorkBudget,
) -> Result<Vec<(f64, f64)>, LayoutError> {
    work.charge(items.len())?;
    let mut values = buffer(items.len().saturating_mul(2))?;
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
    work.charge_sort(values.len())?;
    values.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    work.charge(values.len())?;
    let mut ticks = buffer(values.len())?;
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

fn rank(ticks: &[(f64, f64)], time: f64, work: &mut WorkBudget) -> Result<usize, LayoutError> {
    work.charge_log(ticks.len())?;
    Ok(ticks.partition_point(|&(value, _)| value < time))
}

// Both heaps use integer keys. The first releases tracks at the first eligible tick,
// and the second reuses the lowest free track regardless of release order.
fn pack_lane(
    cards: &mut [Card],
    plan: &mut TimelinePlan,
    options: &TimelineOptions,
    work: &mut WorkBudget,
) -> Result<Vec<f64>, LayoutError> {
    let gap = f64::from(options.item_gap);
    let mut busy = BinaryHeap::new();
    let mut free = BinaryHeap::new();
    let mut breadths: Vec<f64> = Vec::new();
    let mut cursor = plan.undated_start.unwrap_or(plan.padding);
    for card in cards {
        work.charge(1)?;
        if let Order::Dated(first, last) = card.order {
            while let Some(&Reverse((release, track))) = busy.peek() {
                if release > first {
                    break;
                }
                work.charge_log(busy.len())?;
                work.charge_log(free.len().saturating_add(1))?;
                busy.pop();
                free.push(Reverse(track));
            }
            work.charge_log(free.len())?;
            card.track = free.pop().map_or(breadths.len(), |Reverse(track)| track);
            let until = (card.start + card.length).max(plan.ticks[last].1) + gap;
            work.charge_log(plan.ticks.len())?;
            let release = plan
                .ticks
                .partition_point(|&(_, at)| at < until)
                .max(last + 1);
            work.charge_log(busy.len().saturating_add(1))?;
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
    Ok(breadths)
}

fn prepare(
    input: &PreparedInput,
    options: &TimelineOptions,
    work: &mut WorkBudget,
) -> Result<(TimelinePlan, Vec<Card>), LayoutError> {
    validate(options)?;
    let mut count = options.lane_count.unwrap_or(0).max(options.lanes.len());
    if count > MAX_DENSE_TIMELINE_LANES {
        return Err(LayoutError::InvalidOptions("timeline exceeds 65,536 lanes"));
    }
    work.charge(options.items.len())?;
    work.charge(input.nodes.len())?;
    let mut specs = FxHashMap::default();
    specs
        .try_reserve(options.items.len())
        .map_err(|_| LayoutError::InvalidOptions("too many timeline items"))?;
    specs.extend(options.items.iter().map(|spec| (spec.node, spec)));
    let (padding, _) = options.axis.dimensions(options.lane_padding);
    let mut items = buffer(input.nodes.len())?;
    for (index, node) in input.nodes.iter().enumerate() {
        let spec = specs.get(&node.id).copied().cloned().unwrap_or_else(|| {
            TimelineItemSpec::new(
                node.id,
                0,
                TimelinePosition::Undated {
                    relative_order: index as i64,
                },
            )
        });

        if spec.lane >= MAX_DENSE_TIMELINE_LANES {
            return Err(LayoutError::InvalidOptions(
                "timeline lane must be below 65,536",
            ));
        }
        count = count.max(spec.lane + 1);
        items.push((spec, options.axis.dimensions(node.size)));
    }
    work.charge(count)?;
    let ticks = columns(
        items
            .iter()
            .map(|(spec, (length, _))| (spec.position, *length)),
        options,
        padding,
        work,
    )?;
    let mut end = ticks.last().map_or(padding, |&(_, offset)| offset);
    let mut has_undated = false;
    let mut cards = buffer(items.len())?;
    for (input_index, (spec, (length, breadth))) in items.into_iter().enumerate() {
        let lane = spec.lane;
        let order = match spec.position {
            TimelinePosition::Point(at) => {
                let index = rank(&ticks, at, work)?;
                Order::Dated(index, index)
            }
            TimelinePosition::Span { start, end } => {
                Order::Dated(rank(&ticks, start, work)?, rank(&ticks, end, work)?)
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
            input_index,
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
    let mut lanes = buffer(count)?;
    work.charge_sort(cards.len())?;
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
        lane_gap: options.lane_gap,
        track_gap: options.track_gap,
        item_gap: options.item_gap,
        undated_gap: options.undated_gap.max(options.item_gap),
        padding,
        end,
        lanes,
        ticks,
        undated_start,
        cards: Vec::new(),
        rects: buffer(cards.len())?,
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
    let mut centers = Centers::default();
    centers
        .try_reserve(cards.len())
        .map_err(|_| LayoutError::InvalidOptions("too many timeline cards"))?;
    let mut cross = 0.0;
    let mut remaining = cards.as_mut_slice();
    for lane in 0..plan.lanes.len() {
        work.charge(1)?;
        work.charge_log(remaining.len())?;
        let len = remaining.partition_point(|card| card.lane == lane);
        let (group, rest) = remaining.split_at_mut(len);
        remaining = rest;
        let mut tracks = pack_lane(group, &mut plan, options, work)?;
        work.charge(tracks.len())?;
        work.charge(group.len())?;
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
    plan.cards = cards;
    placements.timeline = Some(plan);
    Ok(placements)
}

pub(crate) fn bind_containers<S: GraphSource + ?Sized>(
    source: &S,
    request: &LayoutRequest,
    options: &TimelineOptions,
    bound_containers: &FxHashSet<NodeId>,
    result: &mut LayoutResult,
    work: &mut WorkBudget,
) -> Result<(), LayoutError> {
    work.charge(options.lanes.len())?;
    if !options.lanes.iter().any(|lane| lane.container.is_some()) {
        return Ok(());
    }
    work.charge(options.items.len())?;
    let items: FxHashMap<_, _> = options
        .items
        .iter()
        .map(|item| (item.node, item.lane))
        .collect();
    let mut seen = FxHashSet::default();
    let mut visibility = crate::projection::ContainerVisibility::default();
    for (index, lane) in options.lanes.iter().enumerate() {
        let Some(id) = lane.container else { continue };
        if !bound_containers.contains(&id) {
            continue;
        }
        if !seen.insert(id) || items.contains_key(&id) {
            return Err(LayoutError::InvalidOptions(
                "timeline containers must bind one lane and cannot be items",
            ));
        }
        let node = source.node(id).ok_or(LayoutError::InvalidOptions(
            "missing timeline lane container",
        ))?;
        if !node.is_container
            || request.geometry.is_container_collapsed(&node)
            || !visibility.is_visible(source, &node, &request.geometry, work)?
        {
            return Err(LayoutError::InvalidOptions(
                "timeline lane bindings require visible expanded containers",
            ));
        }
        if result.pinned_nodes.contains(&id) {
            return Err(LayoutError::UnsupportedPin(id));
        }
        if result.anchor_node == Some(id) {
            return Err(LayoutError::InvalidOptions(
                "timeline lane containers cannot be anchors",
            ));
        }
        let rect = result
            .timeline
            .as_ref()
            .and_then(|timeline| timeline.lanes.get(index))
            .map(|lane| lane.rect)
            .ok_or(LayoutError::InvalidBounds)?;
        if !rect.is_positive_finite() || !jellyflow::model::valid_origin(node.origin) {
            return Err(LayoutError::InvalidGeometry);
        }
        let pos = checked_point(
            f64::from(rect.left()) + f64::from(rect.size.width) * f64::from(node.origin.0),
            f64::from(rect.top()) + f64::from(rect.size.height) * f64::from(node.origin.1),
        )
        .ok_or(LayoutError::InvalidGeometry)?;
        let rect = rect_at(pos, rect.size, node.origin).ok_or(LayoutError::InvalidGeometry)?;
        if let Some(timeline) = &mut result.timeline {
            timeline.lanes[index].rect = rect;
        }
        result.nodes.push(LayoutNodePosition::new(
            id,
            pos,
            rect.center().ok_or(LayoutError::InvalidBounds)?,
            rect.size,
        ));
        result.solved_containers.insert(id);
        result.bounds = Some(match result.bounds {
            Some(bounds) => bounds.union(rect).ok_or(LayoutError::InvalidBounds)?,
            None => rect,
        });
    }
    let timeline = result.timeline.as_ref().ok_or(LayoutError::InvalidBounds)?;
    work.charge(timeline.lanes.len())?;
    if timeline.lanes.windows(2).any(|pair| {
        gap_collapsed(
            timeline.axis.edges(pair[0].rect).3,
            timeline.axis.edges(pair[1].rect).1,
            options.lane_gap,
        )
    }) {
        return Err(LayoutError::InvalidBounds);
    }
    work.charge(result.nodes.len())?;
    for placed in &result.nodes {
        if seen.contains(&placed.node) {
            continue;
        }
        let node = source
            .node(placed.node)
            .ok_or(LayoutError::InvalidGeometry)?;
        let size = if result.collapsed_containers.contains_key(&placed.node) {
            if node.is_container
                && let Some(&rect) = request.geometry.view_container_rects.get(&placed.node)
                && rect.is_positive_finite()
            {
                rect.size
            } else {
                node.sizing.resolve(
                    request
                        .geometry
                        .node_sizes
                        .get(&placed.node)
                        .copied()
                        .filter(|size| size.is_positive_finite()),
                    request.geometry.default_node_size,
                )
            }
        } else {
            placed.size
        };
        let rect = rect_at(
            placed.pos,
            size,
            jellyflow::model::normalized_origin(node.origin),
        )
        .map(|rect| CanvasRect::new(rect.origin, placed.size))
        .ok_or(LayoutError::InvalidGeometry)?;
        let lane = items.get(&placed.node).copied().unwrap_or(0);
        if !timeline
            .lanes
            .get(lane)
            .is_some_and(|band| band.rect.contains_rect(rect))
        {
            return Err(LayoutError::InvalidBounds);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout;
    use TimelinePosition::{Point, Span, Undated};
    use jellyflow::{CanvasPoint, Graph, Node};

    #[test]
    fn tick_spans_and_queries_match_solved_cards_on_both_axes() {
        for axis in [TimelineAxis::Horizontal, TimelineAxis::Vertical] {
            let mut graph: Graph = Graph::new();
            let [short, wide, next, undated] = [24., 116., 40., 86.].map(|length| {
                let (w, h) = axis.orient(length, 20.);
                graph.add_node(
                    Node::new("card", CanvasPoint::default(), ())
                        .with_fixed_size(CanvasSize::new(w as f32, h as f32)),
                )
            });
            let options = TimelineOptions::default()
                .with_axis(axis)
                .with_lane_padding(CanvasSize::new(8., 10.))
                .with_column_gap(26.)
                .with_item_gap(10.)
                .with_items([
                    TimelineItemSpec::new(short, 0, Point(10.)),
                    TimelineItemSpec::new(
                        wide,
                        1,
                        Span {
                            start: 10.,
                            end: 50.,
                        },
                    ),
                    TimelineItemSpec::new(next, 0, Point(20.)),
                    TimelineItemSpec::new(undated, 1, Undated { relative_order: 0 }),
                ]);
            let result = layout(&graph, &LayoutRequest::timeline(options)).unwrap();
            let geo = result.timeline.unwrap();
            let [first, second, last] = geo.tick_spans.as_slice() else {
                panic!("expected three ticks");
            };
            assert_eq!(
                geo.ticks,
                [(10., first.start), (20., second.start), (50., last.start)]
            );
            assert_eq!(
                [first.width(), second.width(), last.width()],
                [116., 40., 0.]
            );
            assert_eq!(last.start, last.end);
            assert!(last.end < geo.undated_start.unwrap());

            let (leading, _, trailing, _) = axis.edges(geo.lanes[0].rect);
            assert_eq!(geo.divider_before_time(10.), Some(leading));
            assert_eq!(geo.divider_before_time(12.), Some(first.end + 13.));
            assert_eq!(geo.divider_before_time(20.), Some(second.start - 13.));
            assert_eq!(geo.divider_before_time(50.), Some(last.start - 13.));
            assert_eq!(geo.divider_before_time(51.), Some(trailing));

            assert_eq!(geo.coord_for_time(9.), Some(geo.axis_bounds.0));
            assert_eq!(geo.coord_for_time(51.), Some(geo.axis_bounds.1));
            assert_eq!(
                geo.coord_for_time(15.),
                Some(first.start.midpoint(second.start))
            );
            for tick in &geo.tick_spans {
                assert_eq!(geo.coord_for_time(tick.time), Some(tick.start));
                assert_eq!(geo.time_for_coord(tick.start), Some(tick.time));
            }
            for time in [12.5, 15., 17.5, 27.5, 35., 42.5] {
                let coord = geo.coord_for_time(time).unwrap();
                assert!((geo.time_for_coord(coord).unwrap() - time).abs() < 1e-5);
            }
            assert_eq!(geo.time_for_coord(leading), Some(first.time));
            assert_eq!(geo.time_for_coord(trailing), Some(last.time));
            assert_eq!(geo.coord_for_time(f64::NAN), None);
            assert_eq!(geo.time_for_coord(f32::INFINITY), None);
            assert_eq!(geo.divider_before_time(f64::NAN), None);
        }
    }

    #[test]
    fn wide_then_narrow_cards_across_lanes_keep_time_queries_monotonic() {
        for axis in [TimelineAxis::Horizontal, TimelineAxis::Vertical] {
            for scale in [
                TimelineScale::Linear {
                    pixels_per_unit: 1.,
                    min_step_px: 0.,
                    max_gap_px: None,
                },
                TimelineScale::Compressed,
            ] {
                let mut graph: Graph = Graph::new();
                let nodes = [100., 10., 10.].map(|length| {
                    let (width, height) = axis.orient(length, 20.);
                    graph.add_node(
                        Node::new("card", CanvasPoint::default(), ())
                            .with_fixed_size(CanvasSize::new(width as f32, height as f32)),
                    )
                });
                let options = TimelineOptions::default()
                    .with_axis(axis)
                    .with_scale(scale)
                    .with_lane_padding(CanvasSize::new(0., 0.))
                    .with_margin(CanvasSize::new(0., 0.))
                    .with_items(nodes.into_iter().enumerate().map(|(index, node)| {
                        TimelineItemSpec::new(node, index, Point(index as f64 * 10.))
                    }));
                let geometry = layout(&graph, &LayoutRequest::timeline(options))
                    .unwrap()
                    .timeline
                    .unwrap();
                assert_eq!(
                    geometry
                        .tick_spans
                        .iter()
                        .map(|span| span.width())
                        .collect::<Vec<_>>(),
                    [100., 10., 10.]
                );
                if matches!(scale, TimelineScale::Linear { .. }) {
                    assert_eq!(
                        geometry
                            .tick_spans
                            .iter()
                            .map(|span| span.center())
                            .collect::<Vec<_>>(),
                        [50., 15., 25.]
                    );
                }
                let mut previous_coord = f32::NEG_INFINITY;
                let mut previous_divider = f32::NEG_INFINITY;
                for step in 0..=8 {
                    let time = f64::from(step) * 2.5;
                    let coord = geometry.coord_for_time(time).unwrap();
                    let divider = geometry.divider_before_time(time).unwrap();
                    assert!(coord > previous_coord, "{axis:?} {scale:?} at {time}");
                    assert!(divider >= previous_divider, "{axis:?} {scale:?} at {time}");
                    assert!((geometry.time_for_coord(coord).unwrap() - time).abs() < 1e-5);
                    previous_coord = coord;
                    previous_divider = divider;
                }
                for time in [0., 10., 20.] {
                    assert_eq!(
                        geometry.time_for_coord(geometry.coord_for_time(time).unwrap()),
                        Some(time)
                    );
                }
            }
        }
    }

    #[test]
    fn timeline_queries_need_a_dated_tick() {
        let mut graph: Graph = Graph::new();
        graph.add_node(Node::new("undated", CanvasPoint::default(), ()));
        let result = layout(&graph, &LayoutRequest::timeline(TimelineOptions::default())).unwrap();
        let geo = result.timeline.unwrap();
        assert!(geo.tick_spans.is_empty());
        assert_eq!(geo.coord_for_time(0.), None);
        assert_eq!(geo.time_for_coord(0.), None);
        assert_eq!(geo.divider_before_time(0.), None);
    }

    #[test]
    fn time_queries_stay_finite_across_an_overflowing_time_difference() {
        let mut graph: Graph = Graph::new();
        let node = graph.add_node(Node::new("card", CanvasPoint::default(), ()));
        let options = TimelineOptions::default()
            .with_scale(TimelineScale::Linear {
                pixels_per_unit: 1.,
                min_step_px: 0.,
                max_gap_px: Some(64.),
            })
            .with_items([TimelineItemSpec::new(
                node,
                0,
                Span {
                    start: -f64::MAX,
                    end: f64::MAX,
                },
            )]);
        let geometry = layout(&graph, &LayoutRequest::timeline(options))
            .unwrap()
            .timeline
            .unwrap();
        let mut previous = f32::NEG_INFINITY;
        for fraction in [-1., -0.5, 0., 0.5, 1.] {
            let coord = geometry.coord_for_time(f64::MAX * fraction).unwrap();
            let time = geometry.time_for_coord(coord).unwrap();
            assert!(coord.is_finite() && coord > previous);
            assert!((time / f64::MAX - fraction).abs() < 1e-14);
            previous = coord;
        }
    }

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
            columns(items.into_iter(), &options, 10., &mut WorkBudget::new(None)).unwrap(),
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
            columns(
                extreme.into_iter(),
                &options,
                0.,
                &mut WorkBudget::new(None)
            )
            .unwrap()[1]
                .1,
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
        let ticks = columns(items.into_iter(), &options, 0., &mut WorkBudget::new(None)).unwrap();
        assert_eq!(ticks.len(), 3);
        assert_eq!(ticks[0], (0., 0.));
        assert_eq!(ticks[1], (2., 90.));
        assert!(ticks[2].1 > ticks[1].1);
    }

    #[test]
    fn divider_before_time_leading_edge_clamps_to_first_tick_when_lane_origin_shifts() {
        let mut graph: Graph = Graph::new();
        let lane0 = graph.add_node(
            Node::container_frame(
                "empty-lane",
                CanvasRect::new(CanvasPoint::default(), CanvasSize::new(100., 60.)),
                (),
            )
            .with_origin((0.3, 0.5)),
        );
        let card0 = graph.add_node(
            Node::new("t0", CanvasPoint::default(), ()).with_fixed_size(CanvasSize::new(60., 24.)),
        );
        let card1 = graph.add_node(
            Node::new("t1", CanvasPoint::default(), ()).with_fixed_size(CanvasSize::new(60., 24.)),
        );
        let options = TimelineOptions::default()
            .with_lane_padding(CanvasSize::new(0., 0.))
            .with_margin(CanvasSize::new(1000.3, 0.))
            .with_lanes([
                TimelineLane::default().with_container(lane0),
                TimelineLane::default(),
            ])
            .with_items([
                TimelineItemSpec::new(card0, 1, Point(1.0)),
                TimelineItemSpec::new(card1, 1, Point(2.0)),
            ]);
        let geo = layout(&graph, &LayoutRequest::timeline(options))
            .unwrap()
            .timeline
            .unwrap();
        let d0 = geo.divider_before_time(1.0).unwrap();
        let d_mid = geo.divider_before_time(1.5).unwrap();
        let d1 = geo.divider_before_time(2.0).unwrap();
        assert!(d0 <= geo.tick_spans[0].start);
        assert!(d0 <= d_mid && d_mid <= d1);
    }
}
