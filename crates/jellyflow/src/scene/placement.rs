//! Placement works entirely in pane-local logical pixels. Only reusable storage
//! crosses frame boundaries. A placement never retains references into a plan.
use super::{FrameHits, FramePlan, hit::circle_bounds};
use crate::{
    DocumentKey, EdgeId, HandlePosition, InteractionPresentation, NodeId, ViewPoint, ViewRect,
    ViewSize, geometry::contains_rect,
};
use HandlePosition::{Bottom, Left, Right, Top};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum OverlayObstacleKind {
    Node,
    GroupHeader,
    Hud,
    StructuralBranch,
}
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct OverlayObstacle {
    pub rect: ViewRect,
    pub kind: OverlayObstacleKind,
}
impl OverlayObstacle {
    pub const fn new(rect: ViewRect, kind: OverlayObstacleKind) -> Self {
        Self { rect, kind }
    }
    fn hard(self) -> bool {
        self.kind != OverlayObstacleKind::StructuralBranch
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct OverlayPlacementRequest<'a> {
    pub anchor: ViewRect,
    pub size: ViewSize,
    pub safe_area: ViewRect,
    pub obstacles: &'a [OverlayObstacle],
    pub previous: Option<ViewRect>,
    pub gap_px: f32,
    pub margin_px: f32,
    /// Maximum additional cost in square pixels for keeping the previous position.
    pub hysteresis_margin: f32,
}
impl<'a> OverlayPlacementRequest<'a> {
    pub const fn new(
        anchor: ViewRect,
        size: ViewSize,
        safe_area: ViewRect,
        obstacles: &'a [OverlayObstacle],
    ) -> Self {
        Self {
            anchor,
            size,
            safe_area,
            obstacles,
            previous: None,
            gap_px: 8.,
            margin_px: 0.,
            hysteresis_margin: 32.,
        }
    }
    fn valid(&self, r: ViewRect) -> bool {
        r.size == self.size
            && r.is_positive_finite()
            && self
                .safe_area
                .shrink(self.margin_px.max(0.))
                .is_some_and(|area| contains_rect(area, r))
            && !r.intersects(self.anchor)
            && !self
                .obstacles
                .iter()
                .any(|o| o.hard() && o.rect.intersects(r))
    }
    fn cost(&self, r: ViewRect, preferred: ViewPoint) -> f32 {
        let obstruction: f32 = self
            .obstacles
            .iter()
            .filter(|o| !o.hard())
            .filter_map(|o| o.rect.intersect(r))
            .map(|v| v.size.width * v.size.height)
            .sum();
        obstruction + 2. * r.origin.distance_to(preferred)
    }
    fn fallback(&self, origin: ViewPoint) -> OverlayPlacementOutcome {
        let safe = self
            .safe_area
            .shrink(self.margin_px.max(0.))
            .unwrap_or(self.safe_area);
        let size = ViewSize::new(
            self.size.width.min(safe.size.width),
            self.size.height.min(safe.size.height),
        );
        let fallback = safe.clamp_child(ViewRect::new(origin, size), 0.);
        OverlayPlacementOutcome::DockSuggested {
            fallback: if fallback.is_positive_finite() {
                fallback
            } else {
                ViewRect::default()
            },
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct PlacedOverlay {
    pub rect: ViewRect,
    pub side: HandlePosition,
}
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum OverlayPlacementOutcome {
    Floating(PlacedOverlay),
    DockSuggested { fallback: ViewRect },
}
impl OverlayPlacementOutcome {
    pub const fn rect(self) -> ViewRect {
        match self {
            Self::Floating(p) => p.rect,
            Self::DockSuggested { fallback } => fallback,
        }
    }
    pub const fn floating_rect(self) -> Option<ViewRect> {
        match self {
            Self::Floating(p) => Some(p.rect),
            Self::DockSuggested { .. } => None,
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct OverlayPlacementOptions {
    pub gap_px: f32,
    pub margin_px: f32,
    pub previous: Option<ViewRect>,
    pub hysteresis_margin: f32,
    pub align_end: bool,
}
impl Default for OverlayPlacementOptions {
    fn default() -> Self {
        Self {
            gap_px: 8.,
            margin_px: 0.,
            previous: None,
            // Absorb the standard 24px handle retreat when hover moves onto chrome.
            hysteresis_margin: 64.,
            align_end: false,
        }
    }
}

fn preferred_origin(req: &OverlayPlacementRequest<'_>, end: bool) -> ViewPoint {
    let a = req.anchor;
    let gap = req.gap_px.max(0.);
    let top = a.top() - gap - req.size.height;
    let x = if end {
        a.right() - req.size.width
    } else {
        a.left() + (a.size.width - req.size.width) * 0.5
    };
    let y = if top < req.safe_area.top() + req.margin_px.max(0.) {
        a.bottom() + gap
    } else {
        top
    };
    ViewPoint::new(x, y)
}

/// Generate tangent positions independently for each side. Requiring a shared
/// projection keeps the toolbar attached even when a distant rail is empty.
fn candidates(
    req: &OverlayPlacementRequest<'_>,
    end: bool,
    handles: &[ViewRect],
    mut emit: impl FnMut(PlacedOverlay),
) -> ViewPoint {
    let a = req.anchor;
    let w = req.size.width;
    let h = req.size.height;
    let gap = req.gap_px.max(0.);
    let preferred = preferred_origin(req, end);
    let Some(safe) = req.safe_area.shrink(req.margin_px.max(0.)) else {
        return preferred;
    };
    if !a.is_positive_finite()
        || !req.size.is_positive_finite()
        || w > safe.size.width
        || h > safe.size.height
    {
        return preferred;
    }
    for side in [Top, Bottom, Right, Left] {
        let horizontal = matches!(side, Top | Bottom);
        let span = |r: ViewRect| {
            if horizontal {
                (r.left(), r.right())
            } else {
                (r.top(), r.bottom())
            }
        };
        let (lo, hi) = span(a);
        let (start, stop) = span(safe);
        let len = if horizontal { w } else { h };
        let mut normal = match side {
            Top => a.top() - gap - h,
            Bottom => a.bottom() + gap,
            Right => a.right() + gap,
            Left => a.left() - gap - w,
        };
        // A card nested inside an ordinary backdrop must clear the backdrop
        // itself, including on the side opposite an already reserved bar.
        for obstacle in req
            .obstacles
            .iter()
            .filter(|o| o.kind == OverlayObstacleKind::Node && contains_rect(o.rect, a))
        {
            let r = obstacle.rect;
            normal = match side {
                Top => normal.min(r.top() - gap - h),
                Bottom => normal.max(r.bottom() + gap),
                Left => normal.min(r.left() - gap - w),
                Right => normal.max(r.right() + gap),
            };
        }
        // A handle can retreat a candidate into a second row of blockers.
        // Include boundaries along the whole sweep, including that final row.
        let retreat = |n: f32, r: ViewRect| match side {
            Top if r.top() <= a.top() && r.bottom() >= normal => n.min(r.top() - gap - h),
            Bottom if r.bottom() >= a.bottom() && r.top() <= normal + h => n.max(r.bottom() + gap),
            Left if r.left() <= a.left() && r.right() >= normal => n.min(r.left() - gap - w),
            Right if r.right() >= a.right() && r.left() <= normal + w => n.max(r.right() + gap),
            _ => n,
        };
        let far = handles.iter().copied().fold(normal, retreat);
        let mut test = |t: f32| {
            let t = t.clamp(start, (stop - len).max(start));
            if t >= hi || t + len <= lo {
                return;
            }
            let mut n = normal;
            for &r in handles {
                let (l, u) = span(r);
                if t + len < l || t > u {
                    continue;
                }
                n = retreat(n, r);
            }
            let origin = if horizontal {
                ViewPoint::new(t, n)
            } else {
                ViewPoint::new(n, t)
            };
            let rect = ViewRect::new(origin, req.size);
            if req.valid(rect) {
                emit(PlacedOverlay { rect, side });
            }
        };
        for t in [(lo + hi - len) * 0.5, lo, hi - len] {
            test(t);
        }
        for obstacle in req.obstacles {
            let r = obstacle.rect;
            let (l, u) = span(r);
            if l >= hi + len || u <= lo - len {
                continue;
            }
            if horizontal && (r.top() >= normal.max(far) + h || r.bottom() <= normal.min(far))
                || !horizontal && (r.left() >= normal.max(far) + w || r.right() <= normal.min(far))
            {
                continue;
            }
            test(l - len);
            test(u);
        }
    }
    preferred
}
pub(super) fn edge_action_limit(size: ViewSize) -> f32 {
    96. + 0.5 * size.width.hypot(size.height)
}
fn previous(req: &OverlayPlacementRequest<'_>) -> Option<PlacedOverlay> {
    let rect = req.previous.filter(|&r| req.valid(r))?;
    let a = req.anchor;
    if !a.origin.is_finite() {
        return None;
    }
    let (side, gap) = if rect.bottom() <= a.top() {
        (Top, a.top() - rect.bottom())
    } else if rect.top() >= a.bottom() {
        (Bottom, rect.top() - a.bottom())
    } else if rect.right() <= a.left() {
        (Left, a.left() - rect.right())
    } else {
        (Right, rect.left() - a.right())
    };
    if a.size == ViewSize::default() {
        // Edge actions use a point anchor and a radial displacement bound.
        if rect.center()?.distance_to(a.origin) > edge_action_limit(rect.size) {
            return None;
        }
    } else {
        let attached = match side {
            Top | Bottom => rect.left() < a.right() && rect.right() > a.left(),
            Left | Right => rect.top() < a.bottom() && rect.bottom() > a.top(),
        };
        // Allow a standard handle retreat and 48px of normal motion.
        if !a.is_positive_finite() || !attached || gap > req.gap_px.max(0.) + 24. + 48. {
            return None;
        }
    }
    Some(PlacedOverlay { rect, side })
}
fn finish(
    req: &OverlayPlacementRequest<'_>,
    preferred: ViewPoint,
    best: Option<(PlacedOverlay, f32)>,
    prior: Option<(PlacedOverlay, f32)>,
) -> OverlayPlacementOutcome {
    let Some((best, best_cost)) = best else {
        return req.fallback(preferred);
    };
    if let Some((p, cost)) = prior
        && cost <= best_cost + req.hysteresis_margin.max(0.)
    {
        return OverlayPlacementOutcome::Floating(p);
    }
    OverlayPlacementOutcome::Floating(best)
}
/// Four-sided placement with hard exclusion, soft branch costs and threshold hysteresis.
#[must_use]
pub fn place_overlay_avoiding_obstacles(
    req: &OverlayPlacementRequest<'_>,
) -> OverlayPlacementOutcome {
    let mut best = None;
    let preferred = preferred_origin(req, false);
    candidates(req, false, &[], |p| {
        let cost = req.cost(p.rect, preferred);
        if best.is_none_or(|(_, c)| cost < c) {
            best = Some((p, cost));
        }
    });
    finish(
        req,
        preferred,
        best,
        previous(req).map(|p| (p, req.cost(p.rect, preferred))),
    )
}

/// Owners include the selection identity so a new selection never inherits an old position.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum OverlayKind {
    Selection(u64),
    NodeHover(NodeId),
    EdgeHover(EdgeId),
}
impl OverlayKind {
    pub fn selection(nodes: &[NodeId]) -> Self {
        use std::hash::{Hash, Hasher};
        let mut hash = rustc_hash::FxHasher::default();
        nodes.hash(&mut hash);
        Self::Selection(hash.finish())
    }
}
/// Stage one of these on the stack and promote it to pane memory on accepted publication.
#[derive(Debug, Default, Clone, Copy)]
pub struct OverlayPlacementMemory {
    document: Option<DocumentKey>,
    focus_root: Option<NodeId>,
    entries: [Option<(OverlayKind, OverlayPlacementOutcome)>; 4],
    rects: [ViewRect; 4],
    len: usize,
}
impl OverlayPlacementMemory {
    pub fn new(document: DocumentKey) -> Self {
        Self::in_focus(document, None)
    }
    /// A different focus root projects the same document into a different scene.
    pub fn for_focus(self, focus_root: Option<NodeId>) -> Self {
        if self.focus_root == focus_root {
            self
        } else {
            Self::default()
        }
    }
    pub fn in_focus(document: DocumentKey, focus_root: Option<NodeId>) -> Self {
        Self {
            focus_root,
            document: Some(document),
            ..Self::default()
        }
    }
    pub fn previous(&self, document: DocumentKey, owner: OverlayKind) -> Option<ViewRect> {
        self.outcome(document, owner)?.floating_rect()
    }
    pub fn outcome(
        &self,
        document: DocumentKey,
        owner: OverlayKind,
    ) -> Option<OverlayPlacementOutcome> {
        if self.document != Some(document) {
            return None;
        }
        self.entries
            .iter()
            .flatten()
            .find(|(key, _)| *key == owner)
            .map(|(_, result)| *result)
    }
    /// Reserve only floating placements, retaining dock suggestions for host feedback.
    pub fn record(
        &mut self,
        owner: OverlayKind,
        outcome: OverlayPlacementOutcome,
    ) -> Option<ViewRect> {
        let entry = self.entries.iter_mut().find(|e| e.is_none())?;
        *entry = Some((owner, outcome));
        let rect = outcome.floating_rect()?;
        self.rects[self.len] = rect;
        self.len += 1;
        Some(rect)
    }
    /// Drop owners invalidated while publishing native hits. Call only on a
    /// successful publication, before replacing the pane's previous memory.
    pub fn published(self, frame: &FramePlan) -> Self {
        let mut result = Self {
            document: self.document,
            focus_root: self.focus_root,
            ..Self::default()
        };
        for (kind, outcome) in self.entries.into_iter().flatten() {
            let current = match kind {
                OverlayKind::Selection(_) => frame.selection_screen_bounds.is_some(),
                OverlayKind::NodeHover(id) => frame
                    .hovered_node_rect
                    .is_some_and(|(owner, _)| owner == id),
                OverlayKind::EdgeHover(id) => frame
                    .hovered_edge_midpoint
                    .is_some_and(|(owner, _)| owner == id),
            };
            if current {
                result.record(kind, outcome);
            }
        }
        result
    }
    pub fn placed(&self) -> &[ViewRect] {
        &self.rects[..self.len]
    }
}
const CHUNK: usize = 8;
// A conservative half stroke plus halo, in logical pixels.
const DEFAULT_CLEARANCE: f32 = 6.;
const SCAN_LIMIT: usize = 512;
#[derive(Debug, Clone, Copy)]
struct Segment(ViewPoint, ViewPoint);
impl Segment {
    fn length_in(self, r: ViewRect) -> f32 {
        let Self(a, b) = self;
        let (mut lo, mut hi) = (0f32, 1f32);
        for (pos, delta, min, max) in [
            (a.x, b.x - a.x, r.left(), r.right()),
            (a.y, b.y - a.y, r.top(), r.bottom()),
        ] {
            if delta == 0. {
                if pos < min || pos > max {
                    return 0.;
                }
                continue;
            }
            let t = (min - pos) / delta;
            let u = (max - pos) / delta;
            lo = lo.max(t.min(u));
            hi = hi.min(t.max(u));
            if lo >= hi {
                return 0.;
            }
        }
        (hi - lo) * a.distance_to(b)
    }
}
/// Screen-space chunks keyed by the paint arena generation. Each shared trunk is visited once.
#[derive(Default, Debug)]
pub struct EdgeCorridorCache {
    generation: Option<u64>,
    clearance: Option<f32>,
    indexed_clearance: f32,
    segments: Vec<Segment>,
    chunks: Vec<ViewRect>,
    fine: Vec<crate::EdgePathSegment>,
    scans: usize,
    chunk_scans: usize,
}
impl EdgeCorridorCache {
    pub fn segments_scanned(&self) -> usize {
        self.scans
    }
    pub fn chunks_scanned(&self) -> usize {
        self.chunk_scans
    }
    pub fn segment_count(&self) -> usize {
        self.segments.len()
    }
    fn prepare(&mut self, frame: &FramePlan) {
        let plan = &frame.edge_plan;
        let clearance = self.clearance.unwrap_or(DEFAULT_CLEARANCE);
        if self.generation == Some(plan.generation()) {
            if clearance != self.indexed_clearance {
                self.build_bounds(clearance);
            }
            return;
        }
        self.generation = Some(plan.generation());
        self.scans = 0;
        self.chunk_scans = 0;
        self.segments.clear();
        let mut append = |segments: &[crate::EdgePathSegment]| {
            for seg in segments {
                if let (Some(a), Some(b)) = (
                    frame.viewport.screen_point_for_canvas(seg.from),
                    frame.viewport.screen_point_for_canvas(seg.to),
                ) {
                    self.segments.push(Segment(a, b));
                }
            }
        };
        for t in &plan.shared_trunks {
            if let Some(commands) = plan.trunk_commands(t)
                && crate::flatten_commands_into(commands, Default::default(), &mut self.fine)
                    .is_ok()
            {
                append(&self.fine);
            }
        }
        for item in plan.resting_edges.iter().chain(&plan.elevated_edges) {
            if let Some(span) = plan.paint_span(item) {
                append(span);
            }
        }
        self.build_bounds(clearance);
    }
    fn build_bounds(&mut self, clearance: f32) {
        self.indexed_clearance = clearance;
        self.chunks.clear();
        for chunk in self.segments.chunks(CHUNK) {
            let (mut x, mut y, mut u, mut v) = (
                f32::INFINITY,
                f32::INFINITY,
                f32::NEG_INFINITY,
                f32::NEG_INFINITY,
            );
            for &Segment(a, b) in chunk {
                x = x.min(a.x).min(b.x);
                y = y.min(a.y).min(b.y);
                u = u.max(a.x).max(b.x);
                v = v.max(a.y).max(b.y);
            }
            self.chunks.push(ViewRect::new(
                ViewPoint::new(x - clearance, y - clearance),
                ViewSize::new(u - x + 2. * clearance, v - y + 2. * clearance),
            ));
        }
    }
    // Every candidate, including the previous rectangle, samples the same strata.
    // Reserve at most one third of the frame budget per toolbar.
    fn precision(&self, count: usize) -> (usize, usize) {
        if count == 0 || self.chunks.is_empty() {
            return (0, 0);
        }
        let allowance = (SCAN_LIMIT - self.scans).min(SCAN_LIMIT / 3) / count;
        let chunks = self
            .chunks
            .len()
            .min((256 - self.chunk_scans) / count)
            .min(allowance.div_ceil(CHUNK));
        // For many slide positions, thin each sampled chunk uniformly instead
        // of dropping all wire costs when a full chunk no longer fits.
        (chunks, (allowance / chunks.max(1)).min(CHUNK))
    }
    fn cost(&mut self, r: ViewRect, (n, samples): (usize, usize)) -> f32 {
        if n == 0 {
            return 0.;
        }
        let clearance = self.clearance.unwrap_or(DEFAULT_CLEARANCE);
        let expanded = ViewRect::new(
            ViewPoint::new(r.left() - clearance, r.top() - clearance),
            ViewSize::new(
                r.size.width + 2. * clearance,
                r.size.height + 2. * clearance,
            ),
        );
        let mut length = 0.;
        for i in 0..n {
            let index = i * self.chunks.len() / n;
            self.chunk_scans += 1;
            if !self.chunks[index].intersects(r) {
                continue;
            }
            let start = index * CHUNK;
            let chunk = &self.segments[start..(start + CHUNK).min(self.segments.len())];
            let k = samples.min(chunk.len());
            let mut partial = 0.;
            for j in 0..k {
                self.scans += 1;
                partial += chunk[j * chunk.len() / k].length_in(expanded);
            }
            length += partial * chunk.len() as f32 / k as f32;
        }
        length * 2. * clearance * self.chunks.len() as f32 / n as f32
    }
}
#[derive(Default, Debug)]
pub struct PlacementScratch {
    pub(crate) panels: Vec<ViewRect>,
    pub(crate) next: Vec<ViewRect>,
    pub(crate) areas: Vec<ViewRect>,
    pub(crate) presentation: InteractionPresentation,
    obstacles: Vec<OverlayObstacle>,
    handles: Vec<ViewRect>,
    candidates: Vec<PlacedOverlay>,
    corridors: EdgeCorridorCache,
    visual_handle_radius: f32,
}
impl PlacementScratch {
    /// Logical pixel extents for the current frame. A clearance change rebuilds
    /// the corridor bounds without replenishing the frame scan budget.
    pub fn set_clearances(
        &mut self,
        edge_corridor_half_width_px: f32,
        visual_handle_radius_px: f32,
    ) {
        self.visual_handle_radius = if visual_handle_radius_px.is_finite() {
            visual_handle_radius_px.max(0.)
        } else {
            0.
        };
        let width = if edge_corridor_half_width_px.is_finite() {
            edge_corridor_half_width_px.max(0.)
        } else {
            DEFAULT_CLEARANCE
        };
        self.corridors.clearance = Some(width);
    }
    pub fn edge_corridors(&self) -> &EdgeCorridorCache {
        &self.corridors
    }
    fn prepare(&mut self, frame: &FramePlan, hits: &FrameHits, placed: &[ViewRect]) {
        self.corridors.prepare(frame);
        self.candidates.clear();
        self.obstacles.clear();
        self.handles.clear();
        use OverlayObstacleKind::*;
        self.obstacles.extend(
            frame.node_obstacles().map(|(r, header)| {
                OverlayObstacle::new(r, if header { GroupHeader } else { Node })
            }),
        );
        self.obstacles.extend(
            hits.header_rects()
                .map(|r| OverlayObstacle::new(r, GroupHeader)),
        );
        let hud = |r| OverlayObstacle::new(r, Hud);
        self.obstacles.extend(
            frame
                .hud_obstacles()
                .chain(placed.iter().copied())
                .chain(hits.label_obstacle_rects())
                .chain(hits.editor_rect())
                .chain(frame.editing_node.and_then(|id| {
                    frame
                        .foreground_nodes
                        .iter()
                        .chain(&frame.backdrop_nodes)
                        .find(|n| n.id == id)
                        .map(|n| n.screen_rect())
                }))
                .chain(hits.adornment_debug_rects())
                .map(hud),
        );
        let radius = frame.handle_radius().max(self.visual_handle_radius).max(1.);
        self.handles.extend(frame.hit_plan.resize_band_rects());
        self.handles.extend(
            frame.connect_handles().iter().map(|h| {
                circle_bounds(h.screen_pos, h.hit_radius_px.max(self.visual_handle_radius))
            }),
        );
        self.handles.extend(
            frame
                .resize_handles()
                .iter()
                .chain(frame.group_resize_handles())
                .map(|h| circle_bounds(h.screen_pos, radius)),
        );
        self.handles.extend(
            frame
                .bend_handles()
                .iter()
                .map(|h| circle_bounds(h.screen_pos, radius)),
        );
        self.handles.extend(
            frame
                .reconnect_knobs()
                .iter()
                .map(|h| circle_bounds(h.screen_pos, radius)),
        );
        self.handles.extend(
            frame
                .branch_reconnect_knobs()
                .iter()
                .map(|&(_, p)| circle_bounds(p, radius)),
        );
        self.obstacles.extend(self.handles.iter().copied().map(hud));
    }
}
fn score(
    req: &OverlayPlacementRequest<'_>,
    preferred: ViewPoint,
    choices: &[PlacedOverlay],
    cache: &mut EdgeCorridorCache,
) -> OverlayPlacementOutcome {
    let prior = previous(req);
    let precision = cache.precision(choices.len() + usize::from(prior.is_some()));
    let mut evaluate = |p: PlacedOverlay| {
        (
            p,
            req.cost(p.rect, preferred) + cache.cost(p.rect, precision),
        )
    };
    let best = choices
        .iter()
        .copied()
        .map(&mut evaluate)
        .min_by(|a, b| a.1.total_cmp(&b.1));
    finish(req, preferred, best, prior.map(evaluate))
}
fn add_unique(choices: &mut Vec<PlacedOverlay>, p: PlacedOverlay) {
    if !choices.contains(&p) {
        choices.push(p);
    }
}
#[allow(clippy::too_many_arguments)]
impl FramePlan {
    /// Place against current geometry and native hits without retaining either.
    /// Pass earlier floating rectangles in paint order and reuse one scratch per pane.
    pub fn place_anchored_overlay(
        &self,
        safe: ViewRect,
        anchor: ViewRect,
        size: ViewSize,
        options: OverlayPlacementOptions,
        hits: &FrameHits,
        placed: &[ViewRect],
        scratch: &mut PlacementScratch,
    ) -> OverlayPlacementOutcome {
        scratch.prepare(self, hits, placed);
        let mut req = OverlayPlacementRequest {
            anchor,
            size,
            safe_area: safe,
            obstacles: &scratch.obstacles,
            previous: options.previous,
            margin_px: options.margin_px,
            gap_px: options.gap_px,
            hysteresis_margin: options.hysteresis_margin,
        };
        let preferred = candidates(&req, options.align_end, &scratch.handles, |p| {
            add_unique(&mut scratch.candidates, p)
        });
        // A pointer over the previous button grants a bounded tolerance, without
        // moving the preferred point away from the actual anchor.
        if let Some(prior) = previous(&req)
            && self
                .pointer_view_pos
                .is_some_and(|p| prior.rect.contains_point(p))
        {
            // Allow a half-button slide plus handle retreat at two cost units
            // per pixel. Keep the bonus finite even for a full-width toolbar.
            let span = match prior.side {
                Top | Bottom => size.width,
                Left | Right => size.height,
            };
            req.hysteresis_margin += (span + 48.).min(192.);
        }
        score(&req, preferred, &scratch.candidates, &mut scratch.corridors)
    }
    /// An absent selection or active gesture returns None. Crowding requests docking.
    pub fn place_selection_overlay_avoiding(
        &self,
        safe: ViewRect,
        size: ViewSize,
        margin_px: f32,
        previous: Option<ViewRect>,
        hits: &FrameHits,
        placed: &[ViewRect],
        scratch: &mut PlacementScratch,
    ) -> Option<OverlayPlacementOutcome> {
        let anchor = self.selection_screen_bounds?;
        if self.presentation.has_active_gesture()
            || !anchor.is_positive_finite()
            || !size.is_positive_finite()
            || !safe.is_positive_finite()
        {
            return None;
        }
        Some(self.place_anchored_overlay(
            safe,
            anchor,
            size,
            OverlayPlacementOptions {
                margin_px,
                previous,
                ..Default::default()
            },
            hits,
            placed,
            scratch,
        ))
    }
    pub fn place_selection_overlay(
        &self,
        safe: ViewRect,
        size: ViewSize,
        margin_px: f32,
    ) -> Option<ViewRect> {
        self.place_selection_overlay_avoiding(
            safe,
            size,
            margin_px,
            None,
            &self.hit_plan.hits,
            &[],
            &mut PlacementScratch::default(),
        )?
        .floating_rect()
    }
    /// Prefer the trailing end of the hovered card and avoid earlier toolbars.
    pub fn place_node_hover_chrome_avoiding(
        &self,
        safe: ViewRect,
        size: ViewSize,
        margin_px: f32,
        previous: Option<ViewRect>,
        hits: &FrameHits,
        placed: &[ViewRect],
        scratch: &mut PlacementScratch,
    ) -> Option<(NodeId, ViewRect, OverlayPlacementOutcome)> {
        let (node, anchor) = self.hovered_node_rect?;
        if self
            .foreground_nodes
            .iter()
            .chain(&self.backdrop_nodes)
            .any(|item| item.id == node && !item.accepts_adornments())
        {
            return None;
        }
        if self.presentation.has_active_gesture()
            || !anchor.is_positive_finite()
            || !size.is_positive_finite()
            || !safe.is_positive_finite()
        {
            return None;
        }
        Some((
            node,
            anchor,
            self.place_anchored_overlay(
                safe,
                anchor,
                size,
                OverlayPlacementOptions {
                    margin_px,
                    previous,
                    gap_px: 4.,
                    align_end: true,
                    ..Default::default()
                },
                hits,
                placed,
                scratch,
            ),
        ))
    }
    pub fn place_node_hover_chrome(
        &self,
        safe: ViewRect,
        size: ViewSize,
        margin_px: f32,
    ) -> Option<(NodeId, ViewRect, ViewRect)> {
        let (id, r, p) = self.place_node_hover_chrome_avoiding(
            safe,
            size,
            margin_px,
            None,
            &self.hit_plan.hits,
            &[],
            &mut PlacementScratch::default(),
        )?;
        Some((id, r, p.floating_rect()?))
    }
    /// Preserve the geometric midpoint as the owner even for an offset action.
    pub fn place_edge_hover_action_avoiding(
        &self,
        safe: ViewRect,
        size: ViewSize,
        previous: Option<ViewRect>,
        hits: &FrameHits,
        placed: &[ViewRect],
        scratch: &mut PlacementScratch,
    ) -> Option<(EdgeId, ViewPoint, OverlayPlacementOutcome)> {
        let (edge, p) = self.hovered_edge_midpoint?;
        if self.presentation.has_active_gesture()
            || !safe.is_positive_finite()
            || !size.is_positive_finite()
            || !super::viewport_rect(self.viewport_size).contains_point(p)
            || self.hud_obstacles().any(|r| r.contains_point(p))
        {
            return None;
        }
        scratch.prepare(self, hits, placed);
        for label in self
            .edge_labels()
            .iter()
            .filter(|l| l.edge == edge && !hits.label_reported(edge, l.label_index))
        {
            scratch.obstacles.push(OverlayObstacle::new(
                circle_bounds(label.screen_pos, self.handle_radius().max(6.)),
                OverlayObstacleKind::Hud,
            ));
        }
        let mut req = OverlayPlacementRequest::new(
            ViewRect::new(p, ViewSize::default()),
            size,
            safe,
            &scratch.obstacles,
        );
        req.previous = previous;
        let t = self.hovered_edge_tangent.unwrap_or(ViewPoint::new(1., 0.));
        let preferred = ViewPoint::new(p.x - size.width * 0.5, p.y - size.height * 0.5);
        let limit = edge_action_limit(size);
        let within = |r: ViewRect| r.center().is_some_and(|c| c.distance_to(p) <= limit);
        let center = safe.clamp_child(ViewRect::new(preferred, size), 0.);
        // A clear midpoint is the action's home. Its own wire must not dislodge
        // it on the second frame when placement memory becomes available.
        if within(center) && req.valid(center) {
            let prior = previous.filter(|&r| {
                within(r)
                    && req.valid(r)
                    && r.origin.distance_to(center.origin) * 2. <= req.hysteresis_margin
            });
            return Some((
                edge,
                p,
                OverlayPlacementOutcome::Floating(PlacedOverlay {
                    rect: prior.unwrap_or(center),
                    side: Top,
                }),
            ));
        }
        for (x, y) in [(-t.y, t.x), (t.y, -t.x), (t.x, t.y), (-t.x, -t.y)] {
            let side = if x.abs() > y.abs() {
                if x > 0. { Right } else { Left }
            } else if y > 0. {
                Bottom
            } else {
                Top
            };
            let step = 0.5 * (x.abs() * size.width + y.abs() * size.height)
                + self.handle_radius().max(scratch.visual_handle_radius)
                + 4.;
            for i in 0..=12 {
                let d = step + i as f32 * 8.;
                let rect = ViewRect::new(
                    ViewPoint::new(preferred.x + d * x, preferred.y + d * y),
                    size,
                );
                if !within(rect) {
                    break;
                }
                if req.valid(rect) {
                    add_unique(&mut scratch.candidates, PlacedOverlay { rect, side });
                    break;
                }
            }
        }
        Some((
            edge,
            p,
            score(&req, preferred, &scratch.candidates, &mut scratch.corridors),
        ))
    }
    pub fn place_edge_hover_action(
        &self,
        safe: ViewRect,
        size: ViewSize,
    ) -> Option<(EdgeId, ViewPoint, ViewRect)> {
        let (edge, p, outcome) = self.place_edge_hover_action_avoiding(
            safe,
            size,
            None,
            &self.hit_plan.hits,
            &[],
            &mut PlacementScratch::default(),
        )?;
        Some((edge, p, outcome.floating_rect()?))
    }
}
