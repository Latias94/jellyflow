//! Single-card reflow on the authored tree. All speculative translations stay
//! here until the complete set of rounded canvas positions passes clearance checks.
use crate::{MindmapCommand, MindmapPolicy, ReflowPolicy, policy::tree_override};
use jellyflow::{
    BranchAxis, BranchLayoutMode as Mode, BranchSide, CanvasPoint, CanvasSize, GraphSource,
    NodeExtent, NodeId, model::normalized_origin, node_bounds_checked,
};
use jellyflow_layout::{LayoutBudget, LayoutGeometry, LayoutNodePosition};
use rustc_hash::FxHashSet;
use std::ops::Range;

#[derive(Debug, PartialEq)]
pub(crate) enum LocalReflowOutcome {
    Applied(Vec<LayoutNodePosition>),
    NotApplicable,
    InvalidGeometry,
    BudgetExceeded,
}

#[derive(Debug)]
enum Failure {
    NotApplicable,
    InvalidGeometry,
    BudgetExceeded,
}

type Result<T> = std::result::Result<T, Failure>;

pub(crate) struct WorkBudget(LayoutBudget);

impl WorkBudget {
    pub(crate) const fn new(budget: LayoutBudget) -> Self {
        Self(budget)
    }

    pub(crate) const fn remaining(&self) -> LayoutBudget {
        self.0
    }

    fn charge(&mut self, count: usize) -> Result<()> {
        if let Some(remaining) = &mut self.0.max_work_steps {
            *remaining = remaining
                .checked_sub(count as u64)
                .ok_or(Failure::BudgetExceeded)?;
        }
        Ok(())
    }

    fn reserve<T>(&mut self, values: &mut Vec<T>, additional: usize) -> Result<()> {
        self.charge(additional)?;
        values
            .try_reserve(additional)
            .map_err(|_| Failure::BudgetExceeded)
    }
}

// In this coordinate system x is depth and y is the sibling axis.
fn orient(point: CanvasPoint, transpose: bool) -> CanvasPoint {
    if transpose {
        CanvasPoint::new(point.y, point.x)
    } else {
        point
    }
}

struct Card {
    id: NodeId,
    pos: CanvasPoint,
    origin: CanvasPoint,
    start: CanvasPoint,
    size: CanvasPoint,
    reverse: bool,
    depth_shift: f32,
    parent: Option<usize>,
    subtree_end: usize,
    bands: Range<usize>,
}

impl Card {
    fn set_pos(&mut self, pos: CanvasPoint) -> Result<()> {
        let size = CanvasSize::new(self.size.x, self.size.y);
        self.start = node_bounds_checked(pos, size, (self.origin.x, self.origin.y))
            .ok_or(Failure::InvalidGeometry)?
            .origin;
        self.pos = pos;
        Ok(())
    }

    fn end(&self) -> CanvasPoint {
        self.start + self.size
    }

    fn parent_gap(&self, parent: &Self) -> f32 {
        if self.reverse {
            parent.start.x - self.end().x
        } else {
            self.start.x - parent.end().x
        }
    }

    fn clear_parent(&mut self, parent: &Self, edited: bool, gap: f32) -> Result<()> {
        // A child carries its whole subtree. Preserve the authored offsets
        // within it and never pull children inward on shrink.
        self.depth_shift = if edited {
            let push = (gap - self.parent_gap(parent)).max(0.);
            if self.reverse { -push } else { push }
        } else {
            parent.depth_shift
        };
        self.set_pos(CanvasPoint::new(self.pos.x + self.depth_shift, self.pos.y))?;
        let required = if edited { gap } else { 0. };
        (self.parent_gap(parent) >= required)
            .then_some(())
            .ok_or(Failure::NotApplicable)
    }
}

pub(crate) fn placements<S: GraphSource + ?Sized>(
    source: &S,
    policy: &MindmapPolicy,
    geometry: &LayoutGeometry,
    root: NodeId,
    anchor: NodeId,
    command: &MindmapCommand,
    work: &mut WorkBudget,
) -> LocalReflowOutcome {
    match try_placements(source, policy, geometry, root, anchor, command, work) {
        Ok(positions) => LocalReflowOutcome::Applied(positions),
        Err(Failure::NotApplicable) => LocalReflowOutcome::NotApplicable,
        Err(Failure::InvalidGeometry) => LocalReflowOutcome::InvalidGeometry,
        Err(Failure::BudgetExceeded) => LocalReflowOutcome::BudgetExceeded,
    }
}

fn try_placements<S: GraphSource + ?Sized>(
    source: &S,
    policy: &MindmapPolicy,
    geometry: &LayoutGeometry,
    root: NodeId,
    anchor: NodeId,
    command: &MindmapCommand,
    work: &mut WorkBudget,
) -> Result<Vec<LayoutNodePosition>> {
    let target = match command {
        MindmapCommand::ReflowOnSizeChange { changed_nodes, .. } if changed_nodes == &[anchor] => {
            anchor
        }
        MindmapCommand::InsertChild { new_node, .. }
        | MindmapCommand::InsertSibling { new_node, .. } => new_node.id,
        _ => return Err(Failure::NotApplicable),
    };
    let inserting = target != anchor;
    let gap = policy.spacing.nodesep;
    if policy.reflow != ReflowPolicy::LocalSlackFirst
        || policy.layout.is_radial()
        || policy.compute_edge_routes
    {
        return Err(Failure::NotApplicable);
    }
    if !policy.default_card_size.is_positive_finite()
        || ![
            gap,
            policy.spacing.ranksep,
            policy.rank_gap_for_parent(true),
        ]
        .into_iter()
        .all(|value| value.is_finite() && value >= 0.)
    {
        return Err(Failure::InvalidGeometry);
    }
    work.charge(1)?;
    let root_layout = source
        .node(root)
        .ok_or(Failure::InvalidGeometry)?
        .branch_layout;
    let mode = tree_override(root_layout).unwrap_or(policy.layout.branch_layout_mode());
    let transpose = mode.resolve_axes(None).sibling_axis == BranchAxis::Horizontal;
    let outline = mode == Mode::IndentOutline;
    let mut cards: Vec<Card> = Vec::new();
    let mut pending = Vec::new();
    work.reserve(&mut pending, 1)?;
    pending.push((root, None::<usize>));
    let mut seen = FxHashSet::default();
    let mut focus = None;
    while let Some((id, parent)) = pending.pop() {
        work.charge(1)?;
        let node = source.node(id).ok_or(Failure::InvalidGeometry)?;
        // A member or frame in this tree may change container geometry.
        // The full solver owns that fit, including nested and collapsed frames.
        if node.is_container || node.container.is_some() {
            return Err(Failure::NotApplicable);
        }
        let mut has_summary = false;
        source.for_each_branch_summary_child(id, &mut |_| has_summary = true);
        seen.try_reserve(1).map_err(|_| Failure::BudgetExceeded)?;
        if !seen.insert(id)
            || node.hidden
            || node.extent != NodeExtent::Unbounded
            || has_summary
            || node.branch_summary.is_some()
            || (parent.is_some() && tree_override(node.branch_layout).is_some())
        {
            return Err(Failure::NotApplicable);
        }
        let i = cards.len();
        if id == target {
            focus = Some(i);
        }
        let measured = geometry
            .node_sizes
            .get(&id)
            .copied()
            .filter(|size| size.is_positive_finite());
        let size = node.sizing.resolve(measured, policy.default_card_size);
        let (ox, oy) = normalized_origin(node.origin);
        let start = node_bounds_checked(node.pos, size, node.origin)
            .ok_or(Failure::InvalidGeometry)?
            .origin;
        let mut card = Card {
            id,
            pos: orient(node.pos, transpose),
            origin: orient(CanvasPoint::new(ox, oy), transpose),
            start: orient(start, transpose),
            size: orient(CanvasPoint::new(size.width, size.height), transpose),
            reverse: mode == Mode::Left || mode == Mode::BottomUp,
            depth_shift: 0.,
            parent,
            subtree_end: i + 1,
            bands: 0..1,
        };
        if let Some(p) = parent {
            let owner = &cards[p];
            if mode == Mode::Bilateral {
                card.reverse = if p == 0 {
                    match node.branch_side {
                        BranchSide::Left => true,
                        BranchSide::Right => false,
                        // The full solver owns the load calculation for undecided wings.
                        BranchSide::Auto if inserting => return Err(Failure::NotApplicable),
                        BranchSide::Auto => card.end().x <= owner.start.x,
                    }
                } else {
                    owner.reverse
                };
            }
            if !inserting || id != target {
                let rank = policy.rank_gap_for_parent(p == 0);
                // Only a full solve can move the parent away from a pinned resize.
                if id == target {
                    let clearance = if outline {
                        card.start.x - owner.start.x
                    } else {
                        card.parent_gap(owner)
                    };
                    if clearance < rank {
                        return Err(Failure::NotApplicable);
                    }
                }
                if !outline {
                    card.clear_parent(owner, owner.id == target, rank)?;
                }
            }
        }
        work.reserve(&mut cards, 1)?;
        cards.push(card);
        let first = pending.len();
        let mut queued = Ok(());
        source.for_each_branch_child(Some(id), &mut |child| {
            if queued.is_ok() {
                queued = work.reserve(&mut pending, 1);
                if queued.is_ok() {
                    pending.push((child, Some(i)));
                }
            }
        });
        queued?;
        pending[first..].reverse();
    }
    work.charge(cards.len())?;
    for i in (1..cards.len()).rev() {
        let p = cards[i].parent.ok_or(Failure::InvalidGeometry)?;
        cards[p].subtree_end = cards[p].subtree_end.max(cards[i].subtree_end);
    }
    let focus = focus.ok_or(Failure::NotApplicable)?;
    let pinned = if inserting {
        work.charge(cards.len())?;
        let index = cards
            .iter()
            .position(|card| card.id == anchor)
            .ok_or(Failure::NotApplicable)?;
        insert_card(&mut cards, focus, index, outline, policy)?;
        Some((index, cards[index].pos))
    } else {
        None
    };
    push_siblings(&mut cards, focus, gap, outline, work)?;
    if pinned.is_some_and(|(index, pos)| cards[index].pos != pos) {
        return Err(Failure::NotApplicable);
    }
    let mut positions = Vec::new();
    work.reserve(&mut positions, cards.len())?;
    for card in cards {
        let size = orient(card.size, transpose);
        let size = CanvasSize::new(size.x, size.y);
        let center = jellyflow::CanvasRect::new(orient(card.start, transpose), size)
            .center()
            .ok_or(Failure::InvalidGeometry)?;
        positions.push(LayoutNodePosition::new(
            card.id,
            orient(card.pos, transpose),
            center,
            size,
        ));
    }
    Ok(positions)
}

// The draft supplies the final document slot but the new card still has its
// parent's position. Seed it before computing depth bands and testing clearance.
fn insert_card(
    cards: &mut [Card],
    focus: usize,
    anchor: usize,
    outline: bool,
    policy: &MindmapPolicy,
) -> Result<()> {
    let card = &cards[focus];
    let p = card.parent.ok_or(Failure::NotApplicable)?;
    let parent = &cards[p];
    let gap = policy.spacing.nodesep;
    let rank = policy.rank_gap_for_parent(p == 0);
    let x = if outline {
        parent.start.x + rank
    } else if card.reverse {
        parent.start.x - rank - card.size.x
    } else {
        parent.end().x + rank
    };
    let peer = |c: &Card| c.parent == Some(p) && c.reverse == card.reverse;
    if anchor != p && !peer(&cards[anchor]) {
        // Explicit cross-wing insertion needs a fresh wing layout.
        return Err(Failure::NotApplicable);
    }
    let y = if focus < anchor {
        cards[anchor].start.y - gap - card.size.y
    } else if outline {
        cards[focus - 1].end().y + gap
    } else if let Some(prev) = cards[..focus].iter().rfind(|c| peer(c)) {
        prev.end().y + gap
    } else if let Some(next) = cards[focus + 1..].iter().find(|c| peer(c)) {
        next.start.y - gap - card.size.y
    } else {
        parent.start.y + (parent.size.y - card.size.y) * 0.5
    };
    let pos = CanvasPoint::new(
        x + card.origin.x * card.size.x,
        y + card.origin.y * card.size.y,
    );
    cards[focus].set_pos(pos)?;
    if !outline {
        let (previous, rest) = cards.split_at_mut(focus);
        rest[0].clear_parent(&previous[p], false, rank)?;
    }
    Ok(())
}

// Split depth at actual rectangle edges. A band sees exactly the cards whose
// depth intervals intersect there. Outline rows share one band at every indent.
fn depth_bands(cards: &mut [Card], work: &mut WorkBudget) -> Result<()> {
    let capacity = cards.len().checked_mul(2).ok_or(Failure::BudgetExceeded)?;
    let mut edges = Vec::new();
    work.reserve(&mut edges, capacity)?;
    for card in cards.iter() {
        edges.extend([card.start.x, card.end().x]);
    }
    let logarithm = capacity.checked_ilog2().unwrap_or(0) as usize + 1;
    work.charge(
        capacity
            .checked_mul(logarithm)
            .ok_or(Failure::BudgetExceeded)?,
    )?;
    edges.sort_unstable_by(f32::total_cmp);
    edges.dedup();
    work.charge(
        cards
            .len()
            .checked_mul(logarithm)
            .ok_or(Failure::BudgetExceeded)?,
    )?;
    for card in cards {
        let start = edges.partition_point(|&x| x < card.start.x);
        let end = edges.partition_point(|&x| x < card.end().x);
        if start >= end || !card.end().x.is_finite() {
            return Err(Failure::InvalidGeometry);
        }
        card.bands = start..end;
    }
    Ok(())
}

// A uniform segment covers every band in its interval until a partial write
// splits it. Keep maxima for all cards and for changed cards separately:
// unchanged cards constrain clearance but never initiate a downstream push.
#[derive(Clone, Copy)]
struct Boundary {
    limit: f64,
    changed: f64,
    uniform: bool,
}

impl Boundary {
    const EMPTY: Self = Self {
        limit: f64::NEG_INFINITY,
        changed: f64::NEG_INFINITY,
        uniform: true,
    };

    fn combine(self, other: Self) -> Self {
        Self {
            limit: self.limit.max(other.limit),
            changed: self.changed.max(other.changed),
            uniform: false,
        }
    }
}

struct Contour {
    bands: usize,
    tree: Vec<Boundary>,
    #[cfg(test)]
    visits: std::cell::Cell<usize>,
}

impl Contour {
    fn new(bands: usize, work: &mut WorkBudget) -> Result<Self> {
        if bands == 0 {
            return Err(Failure::InvalidGeometry);
        }
        let capacity = bands.checked_mul(4).ok_or(Failure::BudgetExceeded)?;
        let mut tree = Vec::new();
        work.reserve(&mut tree, capacity)?;
        tree.resize(capacity, Boundary::EMPTY);
        Ok(Self {
            bands,
            tree,
            #[cfg(test)]
            visits: Default::default(),
        })
    }

    fn query(
        &self,
        index: usize,
        span: Range<usize>,
        range: &Range<usize>,
        work: &mut WorkBudget,
    ) -> Result<Boundary> {
        work.charge(1)?;
        #[cfg(test)]
        self.visits.set(self.visits.get() + 1);
        let value = self.tree[index];
        if value.uniform || (range.start <= span.start && span.end <= range.end) {
            return Ok(value);
        }
        let mid = span.start.midpoint(span.end);
        let mut result = Boundary::EMPTY;
        if range.start < mid {
            result = self.query(index * 2, span.start..mid, range, work)?;
        }
        if range.end > mid {
            result = result.combine(self.query(index * 2 + 1, mid..span.end, range, work)?);
        }
        Ok(result)
    }

    fn assign(
        &mut self,
        index: usize,
        span: Range<usize>,
        range: &Range<usize>,
        value: Boundary,
        work: &mut WorkBudget,
    ) -> Result<()> {
        work.charge(1)?;
        if range.start <= span.start && span.end <= range.end {
            self.tree[index] = value;
            return Ok(());
        }
        let left = index * 2;
        if self.tree[index].uniform {
            self.tree[left] = self.tree[index];
            self.tree[left + 1] = self.tree[index];
        }
        let mid = span.start.midpoint(span.end);
        if range.start < mid {
            self.assign(left, span.start..mid, range, value, work)?;
        }
        if range.end > mid {
            self.assign(left + 1, mid..span.end, range, value, work)?;
        }
        self.tree[index] = self.tree[left].combine(self.tree[left + 1]);
        Ok(())
    }

    fn push(&self, card: &Card, work: &mut WorkBudget) -> Result<f64> {
        Ok(
            (self.query(1, 0..self.bands, &card.bands, work)?.changed - f64::from(card.start.y))
                .max(0.),
        )
    }

    fn place(&mut self, card: &Card, gap: f32, changed: bool, work: &mut WorkBudget) -> Result<()> {
        let top = card.start.y;
        let bottom = card.end().y;
        if !bottom.is_finite() || bottom <= top {
            return Err(Failure::InvalidGeometry);
        }
        if f64::from(top) < self.query(1, 0..self.bands, &card.bands, work)?.limit {
            return Err(Failure::NotApplicable);
        }
        let limit = f64::from(bottom) + f64::from(gap);
        self.assign(
            1,
            0..self.bands,
            &card.bands,
            Boundary {
                limit,
                changed: if changed { limit } else { f64::NEG_INFINITY },
                uniform: true,
            },
            work,
        )?;
        Ok(())
    }
}

fn push_siblings(
    cards: &mut [Card],
    focus: usize,
    gap: f32,
    outline: bool,
    work: &mut WorkBudget,
) -> Result<()> {
    work.charge(cards.len())?;
    if !outline {
        depth_bands(cards, work)?;
    }
    let bands = cards
        .iter()
        .map(|card| card.bands.end)
        .max()
        .ok_or(Failure::InvalidGeometry)?;
    let mut contour = Contour::new(bands, work)?;
    let mut i = 0;
    while i < cards.len() {
        // After the focus, preorder visits its children, then successive
        // downstream sibling subtrees of each ancestor, nearest first.
        let end = if i <= focus {
            i + 1
        } else {
            cards[i].subtree_end
        };
        let subtree = &mut cards[i..end];
        let push = if i > focus {
            subtree
                .iter()
                .try_fold(0_f64, |push, card| Ok(push.max(contour.push(card, work)?)))?
        } else {
            0.
        };
        for card in subtree {
            let dest = f64::from(card.pos.y) + push;
            card.pos.y = dest as f32;
            if f64::from(card.pos.y) < dest {
                card.pos.y = card.pos.y.next_up();
            }
            card.set_pos(card.pos)?;
            let changed = i == focus || push > 0. || card.depth_shift != 0.;
            contour.place(card, gap, changed, work)?;
        }
        i = end;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contour_allocation_respects_budget_and_capacity_limits() {
        let mut bounded = WorkBudget::new(LayoutBudget::steps(3));
        assert!(matches!(
            Contour::new(1, &mut bounded),
            Err(Failure::BudgetExceeded)
        ));
        let mut unbounded = WorkBudget::new(LayoutBudget::default());
        for bands in [usize::MAX, usize::MAX / 4] {
            assert!(matches!(
                Contour::new(bands, &mut unbounded),
                Err(Failure::BudgetExceeded)
            ));
        }
    }

    #[test]
    fn wide_subtree_queries_do_not_rescan_interleaved_bands() {
        const N: usize = 1024;
        let mut work = WorkBudget::new(LayoutBudget::default());
        let mut contour = Contour::new(N, &mut work).unwrap();
        for i in 0..N {
            let limit = i as f64;
            let changed = if i % 2 == 0 { limit } else { f64::NEG_INFINITY };
            contour
                .assign(
                    1,
                    0..N,
                    &(i..i + 1),
                    Boundary {
                        limit,
                        changed,
                        uniform: true,
                    },
                    &mut work,
                )
                .unwrap();
        }
        for i in 0..N {
            let span = i % 16..N - 1;
            let bounds = contour.query(1, 0..N, &span, &mut work).unwrap();
            assert_eq!(bounds.changed, (N - 2) as f64);
        }
        assert!(contour.visits.get() <= N * 40);
    }
}
