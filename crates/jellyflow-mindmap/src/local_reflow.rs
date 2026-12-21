//! Single-card reflow on the authored tree. All speculative translations stay
//! here until the complete set of rounded canvas positions passes clearance checks.
use crate::{MindmapCommand, MindmapPolicy, ReflowPolicy};
use jellyflow::{
    BranchAxis, BranchLayoutMode as Mode, BranchSide, CanvasPoint, CanvasSize, GraphSource,
    NodeExtent, NodeId, model::normalized_origin, node_bounds_checked,
};
use jellyflow_layout::{LayoutGeometry, LayoutNodePosition};
use rustc_hash::FxHashSet;
use std::ops::Range;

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
    fn set_pos(&mut self, pos: CanvasPoint) -> Option<()> {
        let size = CanvasSize::new(self.size.x, self.size.y);
        self.start = node_bounds_checked(pos, size, (self.origin.x, self.origin.y))?.origin;
        self.pos = pos;
        Some(())
    }

    fn end(&self) -> CanvasPoint {
        self.start + self.size
    }

    fn clear_parent(&mut self, parent: &Self, edited: bool, gap: f32) -> Option<()> {
        let space = if self.reverse {
            parent.start.x - self.end().x
        } else {
            self.start.x - parent.end().x
        };
        // A child carries its whole subtree. Preserve the authored offsets
        // within it and never pull children inward on shrink.
        self.depth_shift = if edited {
            let push = (gap - space).max(0.);
            if self.reverse { -push } else { push }
        } else {
            parent.depth_shift
        };
        self.set_pos(CanvasPoint::new(self.pos.x + self.depth_shift, self.pos.y))?;
        let required = if edited { gap } else { 0. };
        let clear = if self.reverse {
            parent.start.x - self.end().x >= required
        } else {
            self.start.x - parent.end().x >= required
        };
        clear.then_some(())
    }
}

pub(crate) fn placements(
    source: &dyn GraphSource,
    policy: &MindmapPolicy,
    geometry: &LayoutGeometry,
    root: NodeId,
    anchor: NodeId,
    command: &MindmapCommand,
) -> Option<Vec<LayoutNodePosition>> {
    let target = match command {
        MindmapCommand::ReflowOnSizeChange { changed_nodes, .. } if changed_nodes == &[anchor] => {
            anchor
        }
        MindmapCommand::InsertChild { new_node, .. }
        | MindmapCommand::InsertSibling { new_node, .. } => new_node.id,
        _ => return None,
    };
    let inserting = target != anchor;
    let gap = policy.spacing.nodesep;
    let rank_gap = policy.spacing.ranksep;
    if policy.reflow != ReflowPolicy::LocalSlackFirst
        || policy.layout.is_radial()
        || policy.container_fit.is_some()
        || policy.compute_edge_routes
        || !policy.default_card_size.is_positive_finite()
        || ![gap, rank_gap]
            .into_iter()
            .all(|v| v.is_finite() && v >= 0.)
    {
        return None;
    }
    let mode = source
        .node(root)?
        .branch_layout
        .unwrap_or(policy.layout.branch_layout_mode());
    if mode.is_radial() {
        return None;
    }
    let transpose = mode.resolve_axes(None).sibling_axis == BranchAxis::Horizontal;
    let outline = mode == Mode::IndentOutline;
    let mut cards: Vec<Card> = Vec::new();
    let mut pending = vec![(root, None::<usize>)];
    let mut seen = FxHashSet::default();
    let mut focus = None;
    while let Some((id, parent)) = pending.pop() {
        let node = source.node(id)?;
        let mut has_summary = false;
        source.for_each_branch_summary_child(id, &mut |_| has_summary = true);
        if !seen.insert(id)
            || node.hidden
            || node.is_container
            || node.container.is_some()
            || node.extent != NodeExtent::Unbounded
            || has_summary
            || node.branch_summary.is_some()
            || (parent.is_some() && node.branch_layout.is_some())
        {
            return None;
        }
        let i = cards.len();
        if id == target {
            focus = Some(i);
        }
        let measured = geometry
            .node_sizes
            .get(&id)
            .copied()
            .filter(|s| s.is_positive_finite());
        let size = node.sizing.resolve(measured, policy.default_card_size);
        let (ox, oy) = normalized_origin(node.origin);
        let start = node_bounds_checked(node.pos, size, node.origin)?.origin;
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
        if let Some(p) = parent
            && !outline
        {
            let owner = &cards[p];
            if mode == Mode::Bilateral {
                card.reverse = if p == 0 {
                    match node.branch_side {
                        BranchSide::Left => true,
                        BranchSide::Right => false,
                        // The full solver owns the load calculation for undecided wings.
                        BranchSide::Auto if inserting => return None,
                        BranchSide::Auto => card.end().x <= owner.start.x,
                    }
                } else {
                    owner.reverse
                };
            }
            if !inserting || id != target {
                card.clear_parent(owner, owner.id == target, rank_gap)?;
            }
        }
        cards.push(card);
        let first = pending.len();
        source.for_each_branch_child(Some(id), &mut |child| pending.push((child, Some(i))));
        pending[first..].reverse();
    }
    for i in (1..cards.len()).rev() {
        let p = cards[i].parent?;
        cards[p].subtree_end = cards[p].subtree_end.max(cards[i].subtree_end);
    }
    let focus = focus?;
    let pinned = if inserting {
        let index = cards.iter().position(|c| c.id == anchor)?;
        insert_card(&mut cards, focus, index, outline, policy)?;
        Some((index, cards[index].pos))
    } else {
        None
    };
    push_siblings(&mut cards, focus, gap, outline)?;
    if pinned.is_some_and(|(index, pos)| cards[index].pos != pos) {
        return None;
    }
    cards
        .into_iter()
        .map(|c| {
            let size = orient(c.size, transpose);
            let size = CanvasSize::new(size.x, size.y);
            let center = jellyflow::CanvasRect::new(orient(c.start, transpose), size).center()?;
            Some(LayoutNodePosition::new(
                c.id,
                orient(c.pos, transpose),
                center,
                size,
            ))
        })
        .collect()
}

// The draft supplies the final document slot but the new card still has its
// parent's position. Seed it before computing depth bands and testing clearance.
fn insert_card(
    cards: &mut [Card],
    focus: usize,
    anchor: usize,
    outline: bool,
    policy: &MindmapPolicy,
) -> Option<()> {
    let card = &cards[focus];
    let p = card.parent?;
    let parent = &cards[p];
    let gap = policy.spacing.nodesep;
    let rank = policy.spacing.ranksep;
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
        return None;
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
    Some(())
}

// Split depth at actual rectangle edges. A band sees exactly the cards whose
// depth intervals intersect there. Outline rows share one band at every indent.
fn depth_bands(cards: &mut [Card]) -> Option<()> {
    let mut edges = Vec::with_capacity(cards.len() * 2);
    for card in cards.iter() {
        edges.extend([card.start.x, card.end().x]);
    }
    edges.sort_unstable_by(f32::total_cmp);
    edges.dedup();
    for card in cards {
        let start = edges.partition_point(|&x| x < card.start.x);
        let end = edges.partition_point(|&x| x < card.end().x);
        if start >= end || !card.end().x.is_finite() {
            return None;
        }
        card.bands = start..end;
    }
    Some(())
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
    fn new(bands: usize) -> Self {
        Self {
            bands,
            tree: vec![Boundary::EMPTY; 4 * bands],
            #[cfg(test)]
            visits: Default::default(),
        }
    }

    fn query(&self, index: usize, span: Range<usize>, range: &Range<usize>) -> Boundary {
        #[cfg(test)]
        self.visits.set(self.visits.get() + 1);
        let value = self.tree[index];
        if value.uniform || (range.start <= span.start && span.end <= range.end) {
            return value;
        }
        let mid = span.start.midpoint(span.end);
        let mut result = Boundary::EMPTY;
        if range.start < mid {
            result = self.query(index * 2, span.start..mid, range);
        }
        if range.end > mid {
            result = result.combine(self.query(index * 2 + 1, mid..span.end, range));
        }
        result
    }

    fn assign(&mut self, index: usize, span: Range<usize>, range: &Range<usize>, value: Boundary) {
        if range.start <= span.start && span.end <= range.end {
            self.tree[index] = value;
            return;
        }
        let left = index * 2;
        if self.tree[index].uniform {
            self.tree[left] = self.tree[index];
            self.tree[left + 1] = self.tree[index];
        }
        let mid = span.start.midpoint(span.end);
        if range.start < mid {
            self.assign(left, span.start..mid, range, value);
        }
        if range.end > mid {
            self.assign(left + 1, mid..span.end, range, value);
        }
        self.tree[index] = self.tree[left].combine(self.tree[left + 1]);
    }

    fn push(&self, card: &Card) -> f64 {
        (self.query(1, 0..self.bands, &card.bands).changed - f64::from(card.start.y)).max(0.)
    }

    fn place(&mut self, card: &Card, gap: f32, changed: bool) -> Option<()> {
        let top = card.start.y;
        let bottom = card.end().y;
        if !bottom.is_finite()
            || bottom <= top
            || f64::from(top) < self.query(1, 0..self.bands, &card.bands).limit
        {
            return None;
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
        );
        Some(())
    }
}

fn push_siblings(cards: &mut [Card], focus: usize, gap: f32, outline: bool) -> Option<()> {
    if !outline {
        depth_bands(cards)?;
    }
    let mut contour = Contour::new(cards.iter().map(|c| c.bands.end).max()?);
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
                .map(|card| contour.push(card))
                .fold(0., f64::max)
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
            contour.place(card, gap, changed)?;
        }
        i = end;
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_subtree_queries_do_not_rescan_interleaved_bands() {
        const N: usize = 1024;
        let mut contour = Contour::new(N);
        for i in 0..N {
            let limit = i as f64;
            let changed = if i % 2 == 0 { limit } else { f64::NEG_INFINITY };
            contour.assign(
                1,
                0..N,
                &(i..i + 1),
                Boundary {
                    limit,
                    changed,
                    uniform: true,
                },
            );
        }
        for i in 0..N {
            let span = i % 16..N - 1;
            let bounds = contour.query(1, 0..N, &span);
            assert_eq!(bounds.changed, (N - 2) as f64);
        }
        assert!(contour.visits.get() <= N * 40);
    }
}
