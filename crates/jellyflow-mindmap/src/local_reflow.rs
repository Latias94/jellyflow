//! Single-card reflow on the authored tree. All speculative translations stay
//! here until the complete set of rounded canvas positions passes clearance checks.
use crate::{MindmapCommand, MindmapLayoutStrategy, MindmapPolicy};
use jellyflow::{
    BranchAxis, BranchLayoutMode as Mode, BranchSide, CanvasPoint, CanvasRect, GraphSource,
    NodeExtent, NodeId, model::normalized_origin,
};
use jellyflow_layout::LayoutGeometry;
use rustc_hash::FxHashSet;
use std::{collections::BTreeMap, ops::Range};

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
    inset: CanvasPoint,
    size: CanvasPoint,
    reverse: bool,
    depth_shift: f32,
    parent: Option<usize>,
    subtree_end: usize,
    bands: Range<usize>,
}

impl Card {
    fn start(&self) -> CanvasPoint {
        self.pos - self.inset
    }

    fn end(&self) -> CanvasPoint {
        self.start() + self.size
    }

    fn clear_parent(&mut self, parent: &Self, edited: bool, gap: f32) -> Option<()> {
        let space = if self.reverse {
            parent.start().x - self.end().x
        } else {
            self.start().x - parent.end().x
        };
        // A child carries its whole subtree. Preserve the authored offsets
        // within it and never pull children inward on shrink.
        self.depth_shift = if edited {
            let push = (gap - space).max(0.);
            if self.reverse { -push } else { push }
        } else {
            parent.depth_shift
        };
        self.pos.x += self.depth_shift;
        let required = if edited { gap } else { 0. };
        let clear = if self.reverse {
            parent.start().x - self.end().x >= required
        } else {
            self.start().x - parent.end().x >= required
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
) -> Option<Vec<(NodeId, CanvasPoint)>> {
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
    if policy.layout_strategy != MindmapLayoutStrategy::Tree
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
        .unwrap_or(policy.default_layout);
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
        let inset = CanvasPoint::new(ox * size.width, oy * size.height);
        if !CanvasRect::new(node.pos - inset, size).is_positive_finite() {
            return None;
        }
        let mut card = Card {
            id,
            pos: orient(node.pos, transpose),
            inset: orient(inset, transpose),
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
                        BranchSide::Auto => card.end().x <= owner.start().x,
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
    Some(
        cards
            .into_iter()
            .map(|c| (c.id, orient(c.pos, transpose)))
            .collect(),
    )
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
        parent.start().x + rank
    } else if card.reverse {
        parent.start().x - rank - card.size.x
    } else {
        parent.end().x + rank
    };
    let peer = |c: &Card| c.parent == Some(p) && c.reverse == card.reverse;
    if anchor != p && !peer(&cards[anchor]) {
        // Explicit cross-wing insertion needs a fresh wing layout.
        return None;
    }
    let y = if focus < anchor {
        cards[anchor].start().y - gap - card.size.y
    } else if outline {
        cards[focus - 1].end().y + gap
    } else if let Some(prev) = cards[..focus].iter().rfind(|c| peer(c)) {
        prev.end().y + gap
    } else if let Some(next) = cards[focus + 1..].iter().find(|c| peer(c)) {
        next.start().y - gap - card.size.y
    } else {
        parent.start().y + (parent.size.y - card.size.y) * 0.5
    };
    cards[focus].pos = CanvasPoint::new(x, y) + card.inset;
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
        edges.extend([card.start().x, card.end().x]);
    }
    edges.sort_unstable_by(f32::total_cmp);
    edges.dedup();
    for card in cards {
        let start = edges.partition_point(|&x| x < card.start().x);
        let end = edges.partition_point(|&x| x < card.end().x);
        if start >= end || !card.end().x.is_finite() {
            return None;
        }
        card.bands = start..end;
    }
    Some(())
}

#[derive(Clone, Copy)]
struct Boundary {
    limit: f64,
    changed: bool,
}

// Store one entry per run of bands covered by the same card. In particular,
// a wide sibling replaces the whole run even if thousands of narrower cards
// introduce distinct depth coordinates inside it.
struct Contour(BTreeMap<usize, Boundary>);

impl Contour {
    fn new() -> Self {
        Self(BTreeMap::from([(
            0,
            Boundary {
                limit: f64::NEG_INFINITY,
                changed: false,
            },
        )]))
    }

    fn covering(&self, band: usize) -> (usize, Boundary) {
        // The run starting at zero always exists.
        let (&first, &boundary) = self.0.range(..=band).next_back().unwrap();
        (first, boundary)
    }

    fn push(&self, card: &Card) -> f64 {
        let (first, _) = self.covering(card.bands.start);
        let top = f64::from(card.start().y);
        self.0
            .range(first..card.bands.end)
            .filter(|(_, edge)| edge.changed)
            .map(|(_, edge)| edge.limit - top)
            .fold(0., f64::max)
    }

    fn place(&mut self, card: &Card, gap: f32, changed: bool) -> Option<()> {
        let top = card.start().y;
        let bottom = card.end().y;
        if !bottom.is_finite() || bottom <= top {
            return None;
        }
        let Range { start, end } = card.bands;
        let (first, _) = self.covering(start);
        // Every earlier card in each band ends before the last one. Checking
        // the rounded placement proves pairwise clearance, including upstream
        // cards and pairs within the same translated subtree.
        if self
            .0
            .range(first..end)
            .any(|(_, edge)| f64::from(top) < edge.limit)
        {
            return None;
        }
        let (_, next) = self.covering(end);
        while let Some((&key, _)) = self.0.range(start + 1..end).next() {
            self.0.remove(&key);
        }
        self.0.insert(
            start,
            Boundary {
                limit: f64::from(bottom) + f64::from(gap),
                changed,
            },
        );
        self.0.insert(end, next);
        Some(())
    }
}

fn push_siblings(cards: &mut [Card], focus: usize, gap: f32, outline: bool) -> Option<()> {
    if !outline {
        depth_bands(cards)?;
    }
    let mut contour = Contour::new();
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
            let changed = i == focus || push > 0. || card.depth_shift != 0.;
            contour.place(card, gap, changed)?;
        }
        i = end;
    }
    Some(())
}
