use super::{Bounds, FlexTreeScratch, Forest, Slot, effective_mode, placement::axis_shift};
use crate::projection::{Point64, PreparedInput};
use crate::work::WorkBudget;
use crate::{BilateralBalancePolicy, LayoutError, TreeMode, TreeOptions};
use jellyflow::{BranchSide, GraphSource, NodeId};
use rustc_hash::{FxHashMap, FxHashSet};
use std::collections::BTreeMap;

#[derive(Default)]
struct SummaryGroups {
    // Parity edges join target groups and force intervening siblings onto the opposite wing.
    links: FxHashMap<u32, Vec<(u32, bool)>>,
    forced: FxHashMap<u32, Vec<BranchSide>>,
    ranges: BTreeMap<u32, Vec<u32>>,
}

fn flip(side: BranchSide) -> BranchSide {
    match side {
        BranchSide::Left => BranchSide::Right,
        BranchSide::Right => BranchSide::Left,
        BranchSide::Auto => BranchSide::Auto,
    }
}

// The outline frontier is a piecewise constant right edge. Each new summary
// covers the old steps in its vertical interval, so each step is removed once.
#[derive(Clone, Copy)]
struct Height(f64);

impl PartialEq for Height {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}
impl Eq for Height {}
impl PartialOrd for Height {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Height {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.0.total_cmp(&other.0)
    }
}

impl SummaryGroups {
    fn link(&mut self, a: u32, b: u32, opposite: bool) {
        if a != b {
            self.links.entry(a).or_default().push((b, opposite));
            self.links.entry(b).or_default().push((a, opposite));
        }
    }

    fn collect<S: GraphSource + ?Sized>(
        source: &S,
        forest: &Forest,
        input: &PreparedInput,
        work: &mut WorkBudget,
    ) -> Result<Self, LayoutError> {
        let mut groups = Self::default();
        let mut siblings = FxHashMap::<_, BTreeMap<_, _>>::default();
        for summary in input.summaries.values() {
            if forest.indices.contains_key(&summary.parent) {
                siblings.entry(summary.parent).or_default();
            }
        }
        // Document orders and concrete sides remain constraints even outside the projection.
        let indexed = source.index_capabilities().branch_children;
        let mut parents = Vec::new();
        if indexed {
            parents.extend(siblings.keys().copied());
            parents.sort_unstable();
        }
        let mut record = |node: jellyflow::NodeFacts<'_>| {
            if let Some(rows) = node.branch_parent.and_then(|id| siblings.get_mut(&id)) {
                rows.insert((node.sibling_order, node.id), node.branch_side);
            }
        };
        if indexed {
            for parent in parents {
                let mut result = Ok(());
                source.for_each_branch_child(Some(parent), &mut |id| {
                    if result.is_ok() {
                        result = work.charge(1);
                        if result.is_ok()
                            && let Some(node) = source.node(id)
                        {
                            record(node);
                        }
                    }
                });
                result?;
            }
        } else {
            let mut result = Ok(());
            source.for_each_node(&mut |node| {
                if result.is_ok() {
                    result = work.charge(1);
                    if result.is_ok() {
                        record(node);
                    }
                }
            });
            result?;
        }
        // One parity component per canonical target list, independent of owner order.
        let mut intervals = FxHashMap::default();
        // Link order determines the traversal (and accumulation order) of wing weights.
        let mut summaries: Vec<_> = input.summaries.iter().collect();
        summaries.sort_unstable_by_key(|&(&id, _)| id);
        for (&id, summary) in summaries {
            work.charge(1)?;
            let owner = forest.indices.get(&id).copied();
            let facts = source.node(id);
            if let Some(index) = owner
                && (facts.as_ref().is_none_or(|n| {
                    n.branch_parent.is_some() || n.hierarchy_parent() != Some(summary.parent)
                }) || forest.parent(index) != forest.indices.get(&summary.parent).copied())
            {
                return Err(LayoutError::InvalidOptions(
                    "summary owner must have only its summary parent",
                ));
            }
            let Some(rows) = siblings.get(&summary.parent) else {
                continue;
            };
            work.charge(summary.targets.len())?;
            let mut keys = Vec::with_capacity(summary.targets.len());
            for &target in &summary.targets {
                let Some(node) = source.node(target).filter(|node| {
                    node.branch_parent == Some(summary.parent) && node.branch_summary.is_none()
                }) else {
                    return Err(LayoutError::InvalidOptions(
                        "summary targets must be ordinary siblings",
                    ));
                };
                keys.push((node.sibling_order, target));
            }
            keys.sort_unstable();
            keys.dedup();
            let (Some(&min), Some(&max)) = (keys.first(), keys.last()) else {
                return Err(LayoutError::InvalidOptions("summary must have targets"));
            };
            let targets: Vec<_> = keys
                .iter()
                .filter_map(|(_, id)| forest.indices.get(id).copied())
                .collect();
            let entry = intervals.entry((summary.parent, keys));
            let representative = match entry {
                std::collections::hash_map::Entry::Occupied(entry) => *entry.get(),
                std::collections::hash_map::Entry::Vacant(entry) => {
                    let members: FxHashSet<_> = entry.key().1.iter().map(|&(_, id)| id).collect();
                    let mut representative = None;
                    let mut fixed = Vec::new();
                    for (&(_, child), &side) in rows.range(min..=max) {
                        work.charge(1)?;
                        let opposite = !members.contains(&child);
                        if let Some(&index) = forest.indices.get(&child) {
                            // Even if both ends are clipped, an intervening sibling can
                            // represent the interval with inverted parity.
                            let (first, inverted) =
                                *representative.get_or_insert((index, opposite));
                            groups.link(first, index, inverted ^ opposite);
                        } else if side != BranchSide::Auto {
                            fixed.push(if opposite { flip(side) } else { side });
                        }
                    }
                    if let Some((first, inverted)) = representative {
                        groups.forced.entry(first).or_default().extend(
                            fixed
                                .into_iter()
                                .map(|side| if inverted { flip(side) } else { side }),
                        );
                    }
                    *entry.insert(representative)
                }
            };
            let Some((first, inverted)) = representative else {
                continue;
            };
            if let Some(owner) = owner {
                groups.link(first, owner, inverted);
                if !targets.is_empty() {
                    groups.ranges.insert(owner, targets);
                }
            }
            if let Some(node) = facts
                && node.branch_side_locked
            {
                groups.forced.entry(first).or_default().push(if inverted {
                    flip(node.branch_side)
                } else {
                    node.branch_side
                });
            }
        }
        Ok(groups)
    }

    fn assign_wings(
        &self,
        children: &[u32],
        input: &PreparedInput,
        options: &TreeOptions,
        weights: &[f64],
        sides: &mut BTreeMap<NodeId, BranchSide>,
    ) -> Result<(), LayoutError> {
        let mut parity = FxHashMap::default();
        let mut load = [0.0; 2];
        let mut pending = Vec::new();
        for &first in children {
            if parity.contains_key(&first) {
                continue;
            }
            let mut stack = vec![(first, false)];
            let mut fixed = BranchSide::Auto;
            let mut weight = [0.0; 2];
            let mut members = Vec::new();
            while let Some((child, opposite)) = stack.pop() {
                if let Some(&previous) = parity.get(&child) {
                    if previous != opposite {
                        return Err(LayoutError::InvalidOptions("incompatible summary ranges"));
                    }
                    continue;
                }
                parity.insert(child, opposite);
                let node = input.nodes[child as usize];
                members.push((node.id, opposite));
                weight[usize::from(opposite)] += weights[child as usize];
                let keep = (node.branch_side_locked
                    && (self.links.contains_key(&child)
                        || options.balance_policy != BilateralBalancePolicy::RebalanceAll))
                    || (options.balance_policy == BilateralBalancePolicy::KeepExistingSide
                        && !input.summaries.contains_key(&node.id));
                for &side in self
                    .forced
                    .get(&child)
                    .into_iter()
                    .flatten()
                    .chain(keep.then_some(&node.branch_side))
                {
                    if side == BranchSide::Auto {
                        continue;
                    }
                    let side = if opposite { flip(side) } else { side };
                    if fixed != BranchSide::Auto && fixed != side {
                        return Err(LayoutError::InvalidOptions(
                            "conflicting fixed summary wings",
                        ));
                    }
                    fixed = side;
                }
                if let Some(links) = self.links.get(&child) {
                    stack.extend(links.iter().map(|&(id, invert)| (id, opposite ^ invert)));
                }
            }
            if fixed != BranchSide::Auto {
                let wing = usize::from(fixed == BranchSide::Right);
                load[wing] += weight[0];
                load[1 - wing] += weight[1];
            }
            pending.push((fixed, weight, members));
        }
        for (mut side, weight, members) in pending {
            if side == BranchSide::Auto {
                let left = (load[0] < load[1]) ^ (weight[0] < weight[1]);
                side = if left {
                    BranchSide::Left
                } else {
                    BranchSide::Right
                };
                load[usize::from(!left)] += weight[0];
                load[usize::from(left)] += weight[1];
            }
            for (id, opposite) in members {
                sides.insert(id, if opposite { flip(side) } else { side });
            }
        }
        Ok(())
    }

    // Merge overlapping intervals without extracting targets from document order.
    fn blocks(&self, children: &[u32]) -> Result<Vec<Vec<u32>>, LayoutError> {
        let rows: Vec<_> = children
            .iter()
            .copied()
            .filter(|id| !self.ranges.contains_key(id))
            .collect();
        let indices: FxHashMap<_, _> = rows.iter().enumerate().map(|(i, &id)| (id, i)).collect();
        let mut ends: Vec<_> = (0..rows.len()).collect();
        let mut owners = FxHashMap::<_, Vec<_>>::default();
        for &owner in children {
            if let Some(targets) = self.ranges.get(&owner) {
                let mut first = rows.len();
                let mut last = 0;
                for id in targets {
                    let &index = indices.get(id).ok_or(LayoutError::InvalidOptions(
                        "summary target outside sibling block",
                    ))?;
                    first = first.min(index);
                    last = last.max(index);
                }
                if first > last {
                    return Err(LayoutError::InvalidOptions("empty summary block"));
                }
                ends[first] = ends[first].max(last);
                owners.entry(first).or_default().push(owner);
            }
        }
        let mut blocks = Vec::new();
        let mut start = 0;
        while start < rows.len() {
            let mut end = start;
            let mut i = start;
            let mut summaries = Vec::new();
            while i <= end {
                end = end.max(ends[i]);
                if let Some(ids) = owners.remove(&i) {
                    summaries.extend(ids);
                }
                i += 1;
            }
            let mut block = rows[start..=end].to_vec();
            block.extend(summaries);
            blocks.push(block);
            start = end + 1;
        }
        Ok(blocks)
    }

    fn pack_outline(
        &self,
        parent: u32,
        children: &[u32],
        slots: &mut [Slot],
        options: &TreeOptions,
        work: &mut WorkBudget,
    ) -> Result<Bounds, LayoutError> {
        let mut bounds = slots[parent as usize].bounds;
        let left = bounds.min.x + f64::from(options.rank_gap);
        let gap = f64::from(options.node_gap);
        let blocks = self.blocks(children)?;
        let rows_max_x = children
            .iter()
            .filter(|id| !self.ranges.contains_key(id))
            .map(|&id| left + slots[id as usize].bounds.size().x)
            .fold(bounds.max.x, f64::max);
        for block in blocks {
            let mut cursor = bounds.max.y + gap;
            let mut top = cursor;
            let mut frontier = BTreeMap::new();
            for &child in &block {
                if let Some(targets) = self.ranges.get(&child) {
                    work.charge(targets.len() + 1)?;
                    let mut span = Bounds::EMPTY;
                    for &target in targets {
                        let slot = slots[target as usize];
                        span.include(slot.bounds, slot.position);
                    }
                    let slot = &mut slots[child as usize];
                    let y = span.min.y.midpoint(span.max.y);
                    let min = y + slot.bounds.min.y;
                    let max = y + slot.bounds.max.y;
                    top = top.min(min);
                    let start = Height(min);
                    let end = Height(max);
                    let boundary = |at| {
                        frontier
                            .range(..=at)
                            .next_back()
                            .map_or(rows_max_x, |(_, &x)| x)
                    };
                    let mut x = boundary(start);
                    let resume = boundary(end);
                    while let Some((&step, &right)) = frontier.range(start..end).next() {
                        work.charge(1)?;
                        x = x.max(right);
                        frontier.remove(&step);
                    }
                    slot.position =
                        Point64::new(x + f64::from(options.summary_gap) - slot.bounds.min.x, y);
                    frontier.insert(start, slot.position.x + slot.bounds.max.x);
                    frontier.insert(end, resume);
                } else {
                    let slot = &mut slots[child as usize];
                    slot.position =
                        Point64::new(left - slot.bounds.min.x, cursor - slot.bounds.min.y);
                    cursor += slot.bounds.size().y + gap;
                }
            }
            let shift = bounds.max.y + gap - top;
            for child in block {
                let slot = &mut slots[child as usize];
                slot.position.y += shift;
                bounds.include(slot.bounds, slot.position);
            }
        }
        Ok(bounds)
    }

    fn pack_wing(
        &mut self,
        children: &[u32],
        mode: TreeMode,
        slots: &mut [Slot],
        input: &PreparedInput,
        options: &TreeOptions,
        work: &mut WorkBudget,
    ) -> Result<(), LayoutError> {
        let vertical = matches!(mode, TreeMode::TopDown | TreeMode::BottomUp);
        let reverse = matches!(mode, TreeMode::Left | TreeMode::BottomUp);
        let gap = f64::from(options.node_gap);
        let across = |amount| axis_shift(vertical, amount);
        let beyond = |outer: Bounds, card: Bounds, distance: f32| {
            let (near, far) = outer.interval(!vertical);
            let (start, end) = card.interval(!vertical);
            axis_shift(
                !vertical,
                if reverse {
                    near - end - f64::from(distance)
                } else {
                    far - start + f64::from(distance)
                },
            )
        };
        let mut blocks = self.blocks(children)?;
        let mut cursor = 0.0;
        for block in &mut blocks {
            let mut bounds = Bounds::EMPTY;
            let mut next = 0.0;
            let split = block.partition_point(|child| !self.ranges.contains_key(child));
            for &child in &block[..split] {
                let slot = &mut slots[child as usize];
                let (start, end) = slot.bounds.interval(vertical);
                slot.position = beyond(
                    Bounds {
                        min: Point64::default(),
                        max: Point64::default(),
                    },
                    slot.bounds,
                    options.rank_gap,
                )
                .offset(across(next - start));
                bounds.include(slot.bounds, slot.position);
                next += end - start + gap;
            }
            let mut lanes = Vec::new();
            for &owner in &block[split..] {
                let targets = &self.ranges[&owner];
                work.charge(targets.len())?;
                let mut span = Bounds::EMPTY;
                let mut first = i64::MAX;
                let mut last = i64::MIN;
                for &target in targets {
                    let slot = slots[target as usize];
                    span.include(slot.bounds, slot.position);
                    let order = input.nodes[target as usize].sibling_order;
                    first = first.min(order);
                    last = last.max(order);
                }
                lanes.push(((first, last, input.nodes[owner as usize].id), owner, span));
            }
            work.charge(
                lanes
                    .len()
                    .saturating_mul(lanes.len().checked_ilog2().unwrap_or(0) as usize + 1),
            )?;
            lanes.sort_unstable_by_key(|lane| lane.0);
            for (_, owner, span) in lanes {
                let slot = &mut slots[owner as usize];
                let (start, end) = span.interval(vertical);
                slot.position = beyond(bounds, slot.bounds, options.summary_gap)
                    .offset(across((start + end) * 0.5));
                bounds.include(slot.bounds, slot.position);
            }
            let (start, end) = bounds.interval(vertical);
            for &child in block.iter() {
                let slot = &mut slots[child as usize];
                slot.position = slot.position.offset(across(cursor - start));
            }
            cursor += end - start + gap;
        }
        for &child in children {
            let slot = &mut slots[child as usize];
            slot.position = slot.position.offset(across((gap - cursor) * 0.5));
        }
        Ok(())
    }
}

impl FlexTreeScratch {
    pub(super) fn solve_summary_components<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        input: &PreparedInput,
        options: &TreeOptions,
        work: &mut WorkBudget,
        sides: &mut BTreeMap<NodeId, BranchSide>,
    ) -> Result<(), LayoutError> {
        let mut groups = SummaryGroups::collect(source, &self.forest, input, work)?;
        let mut weights = vec![0.0_f64; self.slots.len()];
        let mut handled = FxHashSet::default();
        work.charge(self.slots.len())?;
        for component in self.forest.components() {
            if !component.iter().any(|&index| {
                groups.ranges.contains_key(&index)
                    || groups.links.contains_key(&index)
                    || groups.forced.contains_key(&index)
            }) {
                continue;
            }
            work.charge(component.len().saturating_mul(4))?;
            for &index in component.iter().rev() {
                let child = index as usize;
                handled.insert(self.slots[child].section);
                weights[child] = weights[child]
                    .max(f64::from(input.nodes[child].size.height) + f64::from(options.node_gap));
                if let Some(parent) = self.forest.parent(index) {
                    weights[parent as usize] += weights[child];
                }
            }
            for &index in component {
                let mode = self.slots[index as usize].mode;
                let children: Vec<_> = self.forest.children(index).collect();
                if mode == TreeMode::Bilateral {
                    groups.assign_wings(&children, input, options, &weights, sides)?;
                }
                for child in children {
                    let node = &input.nodes[child as usize];
                    let inherited = if mode != TreeMode::Bilateral {
                        mode
                    } else if sides[&node.id] == BranchSide::Left {
                        TreeMode::Left
                    } else {
                        TreeMode::Right
                    };
                    self.slots[child as usize].mode = effective_mode(node.branch_layout, inherited);
                }
            }
            for &index in component.iter().rev() {
                let root = self.slots[index as usize];
                // Both packers place ordinary children first, then measure summary_gap
                // outward from the packed target envelopes at this level.
                let packing = TreeOptions {
                    rank_gap: options.rank_gap_for_parent(index == component[0]),
                    ..*options
                };
                let mut bounds = root.bounds;
                for left in [false, true] {
                    if left && root.mode != TreeMode::Bilateral {
                        break;
                    }
                    let mode = match root.mode {
                        TreeMode::Bilateral if left => TreeMode::Left,
                        TreeMode::Bilateral => TreeMode::Right,
                        mode => mode,
                    };
                    let children: Vec<_> = self
                        .forest
                        .children(index)
                        .filter(|&child| {
                            root.mode != TreeMode::Bilateral
                                || (sides[&input.nodes[child as usize].id] == BranchSide::Left)
                                    == left
                        })
                        .collect();
                    if children.is_empty() {
                        continue;
                    }
                    if mode == TreeMode::IndentOutline {
                        bounds = groups.pack_outline(
                            index,
                            &children,
                            &mut self.slots,
                            &packing,
                            work,
                        )?;
                        break;
                    }
                    groups.pack_wing(&children, mode, &mut self.slots, input, &packing, work)?;
                    let vertical = matches!(mode, TreeMode::TopDown | TreeMode::BottomUp);
                    let (start, end) = root.bounds.interval(!vertical);
                    let offset = axis_shift(
                        !vertical,
                        if matches!(mode, TreeMode::Left | TreeMode::BottomUp) {
                            start
                        } else {
                            end
                        },
                    );
                    for child in children {
                        let slot = &mut self.slots[child as usize];
                        slot.position = slot.position.offset(offset);
                        bounds.include(slot.bounds, slot.position);
                    }
                }
                self.slots[index as usize].bounds = bounds;
            }
        }
        self.sections
            .retain(|section| !handled.contains(&self.slots[section[0] as usize].section));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LayoutRequest, TreeSource, projection::PreparedRun};
    use jellyflow::{BranchSummary, CanvasPoint, Graph, Node};

    #[test]
    fn repeated_ranges_link_each_gap_and_owner_once() {
        const N: usize = 256;
        let mut graph: Graph = Graph::new();
        let card = || Node::new("card", CanvasPoint::default(), ());
        let p = graph.add_node(card());
        let a = graph.add_node(
            card()
                .with_branch_parent(p, 0)
                .with_branch_side(BranchSide::Right),
        );
        let b = graph.add_node(
            card()
                .with_branch_parent(p, N as i64 + 1)
                .with_branch_side(BranchSide::Right),
        );
        for i in 1..=N {
            graph.add_node(
                card()
                    .with_branch_parent(p, i as i64)
                    .with_branch_side(BranchSide::Left),
            );
            graph.add_node(card().with_branch_summary(BranchSummary::new(p, [a, b])));
        }
        let mut work = WorkBudget::new(None);
        let run =
            PreparedRun::prepare(&graph, &LayoutRequest::tree(TreeMode::Bilateral), &mut work)
                .unwrap();
        let mut forest = Forest::default();
        forest
            .prepare(&graph, &run.input, TreeSource::BranchHierarchy, &mut work)
            .unwrap();
        let groups = SummaryGroups::collect(&graph, &forest, &run.input, &mut work).unwrap();
        // Two adjacency entries for each gap, owner, and the link between A and B.
        assert_eq!(
            groups.links.values().map(Vec::len).sum::<usize>(),
            2 * (N + N + 1)
        );
        let owner = *groups.ranges.keys().next().unwrap();
        assert!(matches!(
            groups.blocks(&[owner]),
            Err(LayoutError::InvalidOptions(_))
        ));
    }
}
