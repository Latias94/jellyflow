use std::collections::{BTreeMap, HashMap, HashSet};

use jellyflow::{BranchLayoutMode, BranchSide, EdgeKind, GraphSource, NodeId};

use crate::projection::{
    Centers, CoordinateFrame, Placements, Point64, PreparedInput, PreparedNode,
};
use crate::work::WorkBudget;
use crate::{
    BilateralBalancePolicy, LayoutError, TreeForestPolicy, TreeMode, TreeOptions, TreeSource,
};

const NONE: u32 = u32::MAX;

/// Reusable storage for the ordered forest and non-layered contour passes.
#[derive(Default)]
pub(crate) struct FlexTreeScratch {
    pub(crate) forest: Forest,
    slots: Vec<Slot>,
    sections: Vec<Vec<u32>>,
    local: LocalSolver,
}

#[derive(Default)]
struct LocalSolver {
    contours: Vec<Contour>,
    lows: Vec<(f64, usize)>,
    wings: Vec<u32>,
    bounds: Vec<(f64, f64)>,
    left: Vec<bool>,
}

#[derive(Default)]
pub(crate) struct Forest {
    pub roots: Vec<u32>,
    pub links: Vec<Branch>,
    pub(crate) indices: HashMap<NodeId, u32>,
    parent: Vec<u32>,
    order: Vec<u32>,
    ordered: Vec<u32>,
    sort_buffer: Vec<u32>,
    stack: Vec<u32>,
    legacy_nodes: Vec<LegacyNode>,
    legacy_edges: Vec<LegacyEdge>,
}

#[derive(Clone, Copy)]
pub(crate) struct Branch {
    pub first: u32,
    last: u32,
    pub next: u32,
}

impl Branch {
    const LEAF: Self = Self {
        first: NONE,
        last: NONE,
        next: NONE,
    };
}

#[derive(Clone, Copy)]
struct LegacyNode {
    outgoing: u32,
    incoming: u32,
    visited: bool,
}

#[derive(Clone, Copy)]
struct LegacyEdge {
    source: u32,
    target: u32,
    next_outgoing: u32,
    next_incoming: u32,
}

impl Forest {
    pub fn prepare<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        input: &PreparedInput,
        tree_source: TreeSource,
        work: &mut WorkBudget,
    ) -> Result<(), LayoutError> {
        let count = input.nodes.len();
        work.charge(count)?;
        self.indices.clear();
        self.parent.clear();
        self.parent.resize(count, NONE);
        self.links.clear();
        self.links.resize(count, Branch::LEAF);
        self.roots.clear();
        self.order.clear();
        self.ordered.clear();
        self.stack.clear();
        if count == 0 {
            return Ok(());
        }
        let limit = dense_len(count)?;
        for (index, node) in (0..limit).zip(&input.nodes) {
            self.indices.insert(node.id, index);
        }

        self.ordered.extend(0..limit);
        sort_indices(
            &mut self.ordered,
            &mut self.sort_buffer,
            |index| input.nodes[index as usize].id.as_u128(),
            work,
        )?;
        for (index, node) in input.nodes.iter().enumerate() {
            if let Some(parent) = node
                .branch_parent
                .and_then(|parent| self.indices.get(&parent))
            {
                self.parent[index] = *parent;
            }
        }
        if tree_source == TreeSource::BranchWithFlowFallback && !input.edges.is_empty() {
            self.infer_flow_parents(source, input, work)?;
        }
        sort_indices(
            &mut self.ordered,
            &mut self.sort_buffer,
            |index| u128::from((input.nodes[index as usize].sibling_order as u64) ^ (1 << 63)),
            work,
        )?;
        for &child in &self.ordered {
            let parent = self.parent[child as usize];
            if parent == NONE {
                self.roots.push(child);
                continue;
            }
            let siblings = &mut self.links[parent as usize];
            let last = siblings.last;
            siblings.last = child;
            if last == NONE {
                siblings.first = child;
            } else {
                self.links[last as usize].next = child;
            }
        }
        self.build_preorder(work)
    }

    fn infer_flow_parents<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        input: &PreparedInput,
        work: &mut WorkBudget,
    ) -> Result<(), LayoutError> {
        self.legacy_nodes.clear();
        self.legacy_nodes.resize(
            input.nodes.len(),
            LegacyNode {
                outgoing: NONE,
                incoming: NONE,
                visited: false,
            },
        );
        for (index, node) in input.nodes.iter().enumerate() {
            if node.branch_parent.is_some() {
                self.legacy_nodes[index].visited = true;
                let parent = self.parent[index];
                if parent != NONE {
                    self.legacy_nodes[parent as usize].visited = true;
                }
            }
        }
        if self.legacy_nodes.iter().all(|node| node.visited) {
            return Ok(());
        }
        self.legacy_edges.clear();
        work.charge(input.edges.len())?;
        self.stack
            .extend((0..dense_len(input.edges.len())?).filter(|&index| {
                let edge = input.edges[index as usize];
                edge.kind == EdgeKind::Flow && edge.source != edge.target
            }));
        // Prepending in reverse target order gives deterministic outgoing neighbor order.
        sort_indices(
            &mut self.stack,
            &mut self.sort_buffer,
            |index| input.edges[index as usize].target.as_u128(),
            work,
        )?;
        for index in self.stack.drain(..).rev() {
            let edge = input.edges[index as usize];
            let source = self.indices[&edge.source];
            let target = self.indices[&edge.target];
            let next = dense_len(self.legacy_edges.len())?;
            if next == NONE {
                return Err(LayoutError::AlgorithmFailed(
                    "layout index limit exceeded".into(),
                ));
            }
            self.legacy_edges.push(LegacyEdge {
                source,
                target,
                next_outgoing: self.legacy_nodes[source as usize].outgoing,
                next_incoming: self.legacy_nodes[target as usize].incoming,
            });
            self.legacy_nodes[source as usize].outgoing = next;
            self.legacy_nodes[target as usize].incoming = next;
        }
        if self.legacy_edges.is_empty() {
            return Ok(());
        }
        if input.scoped && source.index_capabilities().branch_children {
            for (index, legacy) in self.legacy_nodes.iter_mut().enumerate() {
                if legacy.visited || (legacy.incoming == NONE && legacy.outgoing == NONE) {
                    continue;
                }
                let mut result = Ok(());
                source.for_each_branch_child(Some(input.nodes[index].id), &mut |child| {
                    if result.is_ok() && !legacy.visited {
                        result = work.charge(1);
                        legacy.visited = !self.indices.contains_key(&child);
                    }
                });
                result?;
            }
        } else {
            // Authored branches still govern a component when folding hides all of a root's children.
            let mut result = Ok(());
            source.for_each_node(&mut |node| {
                if result.is_ok() {
                    result = work.charge(1);
                    if let Some(&parent) = node.branch_parent.and_then(|id| self.indices.get(&id)) {
                        self.legacy_nodes[parent as usize].visited = true;
                    }
                }
            });
            result?;
        }
        self.stack.extend(
            self.ordered
                .iter()
                .copied()
                .filter(|&index| self.legacy_nodes[index as usize].visited),
        );
        while let Some(index) = self.stack.pop() {
            let node = self.legacy_nodes[index as usize];
            for incoming in [false, true] {
                let mut edge = if incoming {
                    node.incoming
                } else {
                    node.outgoing
                };
                while edge != NONE {
                    work.charge(1)?;
                    let link = self.legacy_edges[edge as usize];
                    let neighbor = if incoming { link.source } else { link.target };
                    if !self.legacy_nodes[neighbor as usize].visited {
                        self.legacy_nodes[neighbor as usize].visited = true;
                        self.stack.push(neighbor);
                    }
                    edge = if incoming {
                        link.next_incoming
                    } else {
                        link.next_outgoing
                    };
                }
            }
        }
        self.fallback_parents(work)
    }

    fn fallback_parents(&mut self, work: &mut WorkBudget) -> Result<(), LayoutError> {
        for roots_only in [true, false] {
            for &start in &self.ordered {
                let node = &mut self.legacy_nodes[start as usize];
                if node.visited || (roots_only && node.incoming != NONE) {
                    continue;
                }
                node.visited = true;
                self.stack.push(start);
                let mut cursor = 0;
                while let Some(&parent) = self.stack.get(cursor) {
                    cursor += 1;
                    work.charge(1)?;
                    let mut edge = self.legacy_nodes[parent as usize].outgoing;
                    while edge != NONE {
                        work.charge(1)?;
                        let link = self.legacy_edges[edge as usize];
                        let child = link.target;
                        if !self.legacy_nodes[child as usize].visited {
                            self.legacy_nodes[child as usize].visited = true;
                            self.parent[child as usize] = parent;
                            self.stack.push(child);
                        }
                        edge = link.next_outgoing;
                    }
                }
                self.stack.clear();
            }
        }
        Ok(())
    }

    fn build_preorder(&mut self, work: &mut WorkBudget) -> Result<(), LayoutError> {
        for &root in &self.roots {
            self.stack.push(root);
            while let Some(index) = self.stack.pop() {
                work.charge(1)?;
                self.order.push(index);
                let start = self.stack.len();
                self.stack
                    .extend(children(&self.links, self.links[index as usize].first));
                self.stack[start..].reverse();
            }
        }
        if self.order.len() != self.links.len() {
            return Err(LayoutError::AlgorithmFailed(
                "branch_parent contains a cycle".into(),
            ));
        }
        Ok(())
    }

    pub fn children(&self, parent: u32) -> impl Iterator<Item = u32> + '_ {
        children(&self.links, self.links[parent as usize].first)
    }

    pub fn parent(&self, node: u32) -> Option<u32> {
        let parent = self.parent[node as usize];
        (parent != NONE).then_some(parent)
    }

    pub fn components(&self) -> impl Iterator<Item = &[u32]> {
        (1..self.order.len())
            .filter(|&index| self.parent(self.order[index]).is_none())
            .chain(std::iter::once(self.order.len()))
            .scan(0, |start, end| {
                let component = &self.order[*start..end];
                *start = end;
                (!component.is_empty()).then_some(component)
            })
    }
}

/// Stable radix passes keep sorting linear even for very wide trees.
fn sort_indices(
    order: &mut Vec<u32>,
    buffer: &mut Vec<u32>,
    key: impl Fn(u32) -> u128,
    work: &mut WorkBudget,
) -> Result<(), LayoutError> {
    let Some(&first) = order.first() else {
        return Ok(());
    };
    let first = key(first);
    let differing = order
        .iter()
        .fold(0, |bits, &index| bits | (key(index) ^ first));
    for shift in (0..128).step_by(8) {
        if (differing >> shift) & 255 == 0 {
            continue;
        }
        work.charge(order.len())?;
        buffer.resize(order.len(), 0);
        let digit = |index| ((key(index) >> shift) & 255) as usize;
        let mut offsets = [0_usize; 256];
        for &index in &*order {
            offsets[digit(index)] += 1;
        }
        let mut cursor = 0;
        for offset in &mut offsets {
            let count = *offset;
            *offset = cursor;
            cursor += count;
        }
        for &index in &*order {
            let offset = &mut offsets[digit(index)];
            buffer[*offset] = index;
            *offset += 1;
        }
        std::mem::swap(order, buffer);
    }
    Ok(())
}

fn children(links: &[Branch], first: u32) -> impl Iterator<Item = u32> + '_ {
    std::iter::successors((first != NONE).then_some(first), move |&index| {
        let next = links[index as usize].next;
        (next != NONE).then_some(next)
    })
}

pub(crate) fn dense_len(count: usize) -> Result<u32, LayoutError> {
    u32::try_from(count)
        .map_err(|_| LayoutError::AlgorithmFailed("layout index limit exceeded".into()))
}

#[derive(Clone, Copy)]
struct Tip {
    node: u32,
    offset: f64,
}

#[derive(Clone, Copy)]
struct Contour {
    top: f64,
    depth_size: f64,
    breadth: f64,
    prelim: f64,
    modifier: f64,
    shift: f64,
    change: f64,
    first: u32,
    last: u32,
    left_thread: u32,
    right_thread: u32,
    left: Tip,
    right: Tip,
}

impl Contour {
    fn new(node: u32, breadth: f64, depth_size: f64, branch: Branch) -> Self {
        let tip = Tip { node, offset: 0.0 };
        Self {
            top: 0.0,
            depth_size,
            breadth,
            prelim: 0.0,
            modifier: 0.0,
            shift: 0.0,
            change: 0.0,
            first: branch.first,
            last: branch.last,
            left_thread: NONE,
            right_thread: NONE,
            left: tip,
            right: tip,
        }
    }

    fn bottom(self) -> f64 {
        self.top + self.depth_size
    }

    fn next(self, left: bool) -> u32 {
        match (left, self.first != NONE) {
            (true, true) => self.first,
            (false, true) => self.last,
            (true, false) => self.left_thread,
            (false, false) => self.right_thread,
        }
    }
}

#[derive(Clone, Copy)]
struct Bounds {
    min: Point64,
    max: Point64,
}

impl Bounds {
    const EMPTY: Self = Self {
        min: Point64::new(f64::INFINITY, f64::INFINITY),
        max: Point64::new(f64::NEG_INFINITY, f64::NEG_INFINITY),
    };

    fn card(node: &PreparedNode) -> Self {
        let half = Point64::new(
            f64::from(node.size.width) * 0.5,
            f64::from(node.size.height) * 0.5,
        );
        Self {
            min: Point64::new(-half.x, -half.y),
            max: half,
        }
    }

    fn interval(self, pack_x: bool) -> (f64, f64) {
        if pack_x {
            (self.min.x, self.max.x)
        } else {
            (self.min.y, self.max.y)
        }
    }

    fn size(self) -> Point64 {
        self.max.difference(self.min)
    }

    fn center(self) -> Point64 {
        Point64::new(
            (self.min.x + self.max.x) * 0.5,
            (self.min.y + self.max.y) * 0.5,
        )
    }

    fn include(&mut self, other: Self, at: Point64) {
        self.min.x = self.min.x.min(at.x + other.min.x);
        self.min.y = self.min.y.min(at.y + other.min.y);
        self.max.x = self.max.x.max(at.x + other.max.x);
        self.max.y = self.max.y.max(at.y + other.max.y);
    }
}

#[derive(Clone, Copy)]
struct Slot {
    mode: TreeMode,
    section: usize,
    // Relative to the real card center, even for an asymmetric composite leaf.
    bounds: Bounds,
    position: Point64,
}

fn effective_mode(layout: Option<BranchLayoutMode>, inherited: TreeMode) -> TreeMode {
    match layout {
        Some(BranchLayoutMode::Right) => TreeMode::Right,
        Some(BranchLayoutMode::Left) => TreeMode::Left,
        Some(BranchLayoutMode::Bilateral) => TreeMode::Bilateral,
        Some(BranchLayoutMode::TopDown) => TreeMode::TopDown,
        Some(BranchLayoutMode::BottomUp) => TreeMode::BottomUp,
        Some(BranchLayoutMode::IndentOutline) => TreeMode::IndentOutline,
        _ => inherited,
    }
}

#[derive(Default)]
struct SummaryGroups {
    // Parity edges join target groups and force intervening siblings onto the opposite wing.
    links: HashMap<u32, Vec<(u32, bool)>>,
    forced: HashMap<u32, Vec<BranchSide>>,
    ranges: BTreeMap<u32, Vec<u32>>,
}

fn flip(side: BranchSide) -> BranchSide {
    match side {
        BranchSide::Left => BranchSide::Right,
        BranchSide::Right => BranchSide::Left,
        BranchSide::Auto => BranchSide::Auto,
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
        let mut siblings = HashMap::<_, BTreeMap<_, _>>::new();
        for summary in input.summaries.values() {
            if forest.indices.contains_key(&summary.parent) {
                siblings.entry(summary.parent).or_default();
            }
        }
        // Document orders and concrete sides remain constraints even outside the projection.
        let mut record = |node: jellyflow::NodeFacts<'_>| {
            if let Some(rows) = node.branch_parent.and_then(|id| siblings.get_mut(&id)) {
                rows.insert((node.sibling_order, node.id), node.branch_side);
            }
        };
        if source.index_capabilities().branch_children {
            let parents: HashSet<_> = input.summaries.values().map(|s| s.parent).collect();
            for parent in parents {
                if !forest.indices.contains_key(&parent) {
                    continue;
                }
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
        for (&id, summary) in &input.summaries {
            let Some(&parent) = forest.indices.get(&summary.parent) else {
                continue;
            };
            work.charge(summary.targets.len() + 1)?;
            let owner = forest.indices.get(&id).copied();
            let targets: Vec<_> = summary
                .targets
                .iter()
                .filter_map(|id| forest.indices.get(id).copied())
                .collect();
            let Some(&first) = targets.first() else {
                continue;
            };
            for &child in &targets {
                if forest.parent(child) != Some(parent)
                    || input
                        .summaries
                        .contains_key(&input.nodes[child as usize].id)
                {
                    return Err(LayoutError::InvalidOptions(
                        "summary targets must be ordinary siblings",
                    ));
                }
                groups.link(first, child, false);
            }
            if let Some(owner) = owner {
                groups.link(first, owner, false);
                groups.ranges.insert(owner, targets);
            }
            if let Some(node) = source.node(id)
                && node.branch_side_locked
            {
                groups
                    .forced
                    .entry(first)
                    .or_default()
                    .push(node.branch_side);
            }
            let members: HashSet<_> = summary.targets.iter().copied().collect();
            let mut keys = Vec::new();
            for &target in &summary.targets {
                work.charge(1)?;
                if let Some(node) = source.node(target) {
                    keys.push((node.sibling_order, target));
                }
            }
            let (Some(min), Some(max)) = (keys.iter().min(), keys.iter().max()) else {
                continue;
            };
            for (&(_, child), &side) in siblings[&summary.parent].range(*min..=*max) {
                work.charge(1)?;
                let opposite = !members.contains(&child);
                if let Some(&index) = forest.indices.get(&child) {
                    if opposite {
                        groups.link(first, index, true);
                    }
                } else {
                    groups.forced.entry(first).or_default().push(if opposite {
                        flip(side)
                    } else {
                        side
                    });
                }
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
        let mut parity = HashMap::new();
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
                        && !self.ranges.contains_key(&child));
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
    fn blocks(&self, children: &[u32]) -> Vec<Vec<u32>> {
        let rows: Vec<_> = children
            .iter()
            .copied()
            .filter(|id| !self.ranges.contains_key(id))
            .collect();
        let indices: HashMap<_, _> = rows.iter().enumerate().map(|(i, &id)| (id, i)).collect();
        let mut ends: Vec<_> = (0..rows.len()).collect();
        let mut owners = HashMap::<_, Vec<_>>::new();
        for &owner in children {
            if let Some(targets) = self.ranges.get(&owner) {
                let first = targets.iter().map(|id| indices[id]).min().unwrap();
                let last = targets.iter().map(|id| indices[id]).max().unwrap();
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
        blocks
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
        let blocks = self.blocks(children);
        let rows_max_x = children
            .iter()
            .filter(|id| !self.ranges.contains_key(id))
            .map(|&id| left + slots[id as usize].bounds.size().x)
            .fold(bounds.max.x, f64::max);
        for block in blocks {
            let mut cursor = bounds.max.y + gap;
            let mut top = cursor;
            let mut placed = Vec::new();
            for &child in &block {
                if let Some(targets) = self.ranges.get(&child) {
                    work.charge(targets.len() + placed.len())?;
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
                    let mut x = rows_max_x;
                    for &(start, end, right) in &placed {
                        if start < max && min < end {
                            x = x.max(right);
                        }
                    }
                    slot.position =
                        Point64::new(x + f64::from(options.summary_gap) - slot.bounds.min.x, y);
                    placed.push((min, max, slot.position.x + slot.bounds.max.x));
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
        let mut blocks = self.blocks(children);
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
    pub(crate) fn solve<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        input: &PreparedInput,
        options: &TreeOptions,
        geometry: &crate::LayoutGeometry,
        work: &mut WorkBudget,
    ) -> Result<Placements, LayoutError> {
        self.forest.prepare(source, input, options.source, work)?;
        let mut sides = BTreeMap::new();
        self.partition(source, input, options, geometry, work)?;
        if !input.summaries.is_empty() {
            self.solve_summary_components(source, input, options, work, &mut sides)?;
        }
        self.local.reset(input.nodes.len());
        // Reverse section order is a postorder. Each real card occurs once, and each
        // mode boundary contributes one extra leaf, regardless of nesting depth.
        for order in self.sections.iter().rev() {
            let root = order[0] as usize;
            work.charge(order.len())?;
            if self.slots[root].mode == TreeMode::IndentOutline {
                outline(&self.forest, order, &mut self.slots, options);
            } else {
                self.local
                    .tidy(&self.forest, order, &mut self.slots, input, options, work)?;
                if self.slots[root].mode == TreeMode::Bilateral {
                    for child in self.forest.children(order[0]) {
                        let side = if self.local.left[child as usize] {
                            BranchSide::Left
                        } else {
                            BranchSide::Right
                        };
                        sides.insert(input.nodes[child as usize].id, side);
                    }
                }
            }
            // The solver places envelope centers. Recover card centers before exposing
            // this section as a single leaf to the next solver.
            let mut bounds = self.slots[root].bounds;
            // Descendants consume their parent's local center before it becomes a delta.
            for &index in order[1..].iter().rev() {
                let parent = self.forest.parent[index as usize] as usize;
                let parent_center = self.slots[parent].position;
                let slot = &mut self.slots[index as usize];
                let center = slot.position.difference(slot.bounds.center());
                bounds.include(slot.bounds, center);
                slot.position = center.difference(parent_center);
            }
            self.slots[root].bounds = bounds;
        }
        let centers = self.place(input, options, work)?;
        let mut placements = Placements::new(centers, CoordinateFrame::PreserveCanvasCoordinates);
        placements.resolved_sides = sides;
        Ok(placements)
    }

    fn solve_summary_components<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        input: &PreparedInput,
        options: &TreeOptions,
        work: &mut WorkBudget,
        sides: &mut BTreeMap<NodeId, BranchSide>,
    ) -> Result<(), LayoutError> {
        let mut groups = SummaryGroups::collect(source, &self.forest, input, work)?;
        let mut weights = vec![0.0_f64; self.slots.len()];
        let mut handled = HashSet::new();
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
                            options,
                            work,
                        )?;
                        break;
                    }
                    groups.pack_wing(&children, mode, &mut self.slots, input, options, work)?;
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

    fn partition<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        input: &PreparedInput,
        options: &TreeOptions,
        geometry: &crate::LayoutGeometry,
        work: &mut WorkBudget,
    ) -> Result<(), LayoutError> {
        work.charge(input.nodes.len())?;
        self.slots.clear();
        self.slots.extend(input.nodes.iter().map(|node| Slot {
            mode: options.mode,
            section: 0,
            bounds: Bounds::card(node),
            position: Point64::default(),
        }));
        let mut inherited = HashMap::new();
        let mut count = 0;
        for &index in &self.forest.order {
            let node = &input.nodes[index as usize];
            let parent = self.forest.parent(index).map(|p| self.slots[p as usize]);
            let mut mode =
                effective_mode(node.branch_layout, parent.map_or(options.mode, |p| p.mode));
            if let Some(parent) = parent {
                if node.pinned {
                    return Err(LayoutError::UnsupportedPin(node.id));
                }
                self.sections[parent.section].push(index);
                // Each explicit bilateral root owns a separate pair of wings.
                if mode == parent.mode && node.branch_layout != Some(BranchLayoutMode::Bilateral) {
                    self.slots[index as usize].mode = mode;
                    self.slots[index as usize].section = parent.section;
                    continue;
                }
            } else if node.branch_parent.is_some() && node.branch_layout.is_none() {
                mode = inherited_mode(source, node, options.mode, geometry, &mut inherited, work)?;
            }
            self.slots[index as usize].mode = mode;
            self.slots[index as usize].section = count;
            if self.sections.len() == count {
                self.sections.push(Vec::new());
            }
            self.sections[count].clear();
            self.sections[count].push(index);
            count += 1;
        }
        self.sections.truncate(count);
        Ok(())
    }

    fn place(
        &mut self,
        input: &PreparedInput,
        options: &TreeOptions,
        work: &mut WorkBudget,
    ) -> Result<Centers, LayoutError> {
        work.charge(input.nodes.len())?;
        let pack_x = matches!(options.mode, TreeMode::TopDown | TreeMode::BottomUp);
        let mut centers = Centers::with_capacity(input.nodes.len());
        let mut occupied = Vec::new();
        let mut free = Vec::new();
        let mut old_bounds = Bounds::EMPTY;
        let mut packed_bounds = Bounds::EMPTY;
        let mut cursor = 0.0;
        let gap = f64::from(options.component_gap);
        let spacing = gap.max(f64::from(options.node_gap));
        for component in self.forest.components() {
            let root = component[0] as usize;
            let fixed =
                resolve_component(&self.forest, &mut self.slots, component, input, options)?;
            if let Some(index) = fixed {
                let origin = self.slots[index].position;
                let target = input.nodes[index].current_center;
                let mut bounds = Bounds::EMPTY;
                for &id in component {
                    let i = id as usize;
                    let center = self.slots[i].position.difference(origin).offset(target);
                    let node = &input.nodes[i];
                    bounds.include(Bounds::card(node), center);
                    centers.insert(node.id, center);
                }
                let (start, end) = bounds.interval(pack_x);
                occupied.push((start - gap, end + gap));
                continue;
            }

            let mut actual = Bounds::EMPTY;
            for &id in component {
                let i = id as usize;
                let node = &input.nodes[i];
                let card = Bounds::card(node);
                actual.include(card, self.slots[i].position);
                if input.scoped {
                    old_bounds.include(card, node.current_center);
                }
            }
            // A scoped reflow matches two offset-inclusive origins. Whole-canvas
            // placement still applies authored offsets relative to the tidy margin.
            let bounds = if input.scoped {
                actual
            } else {
                self.slots[root].bounds
            };
            let (start, end) = bounds.interval(pack_x);
            let mut shift = axis_shift(pack_x, cursor - start);
            if options.mode == TreeMode::IndentOutline {
                shift.x = -bounds.min.x;
            }
            cursor += end - start + spacing;
            packed_bounds.include(bounds, shift);
            free.push(FreeTree {
                indices: component,
                shift,
                actual,
            });
        }
        if free.is_empty() {
            return Ok(centers);
        }
        let normalize = if input.scoped {
            work.charge(free.iter().map(|tree| tree.indices.len()).sum())?;
            scoped_translation(&free, &self.slots, input, old_bounds.min)
        } else {
            Point64::new(
                f64::from(options.margin.width),
                f64::from(options.margin.height),
            )
            .difference(packed_bounds.min)
        };
        work.charge(occupied.len())?;
        occupied.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        let mut occupied = occupied.into_iter().peekable();
        let mut next_free = f64::NEG_INFINITY;
        for tree in free {
            let shift = tree.shift.offset(normalize);
            let (lo, hi) = tree.actual.interval(pack_x);
            let start = lo + if pack_x { shift.x } else { shift.y };
            let width = hi - lo;
            let mut slot = start.max(next_free);
            // Retain the next fixed interval if this component fits before it.
            while let Some((_, end)) = occupied.next_if(|&(begin, _)| slot + width > begin) {
                slot = slot.max(end);
            }
            next_free = slot + width + spacing;
            let shift = shift.offset(axis_shift(pack_x, slot - start));
            for &id in tree.indices {
                let i = id as usize;
                centers.insert(input.nodes[i].id, self.slots[i].position.offset(shift));
            }
        }
        Ok(centers)
    }
}

struct FreeTree<'a> {
    indices: &'a [u32],
    shift: Point64,
    actual: Bounds,
}

/// Accumulate parent-relative deltas and return the card fixing this tree to the canvas.
fn resolve_component(
    forest: &Forest,
    slots: &mut [Slot],
    component: &[u32],
    input: &PreparedInput,
    options: &TreeOptions,
) -> Result<Option<usize>, LayoutError> {
    let root = component[0] as usize;
    let mut anchor = None;
    for &index in component {
        let node = &input.nodes[index as usize];
        let mut pos = slots[index as usize].position;
        if let Some(parent) = forest.parent(index) {
            pos = pos.offset(slots[parent as usize].position);
        }
        if options.apply_branch_offsets && node.branch_offset.is_finite() {
            pos = pos.offset(node.branch_offset.into());
        }
        slots[index as usize].position = pos;
        if input.anchor == Some(node.id) {
            anchor = Some(index as usize);
        }
    }
    let pinned = input.nodes[root].pinned;
    if pinned && anchor.is_some_and(|index| index != root) {
        return Err(LayoutError::InvalidOptions(
            "cannot pin a tree root and anchor a distinct descendant in the same component",
        ));
    }
    let preserve = pinned || options.forest_policy == TreeForestPolicy::PreserveRootPositions;
    Ok(anchor.or(preserve.then_some(root)))
}

fn scoped_translation(
    free: &[FreeTree<'_>],
    slots: &[Slot],
    input: &PreparedInput,
    target: Point64,
) -> Point64 {
    // Use a translation that survives writing node positions back to f32.
    // The limiting card on each axis can change during reflow.
    let mut delta = Point64::new(f64::NEG_INFINITY, f64::NEG_INFINITY);
    for tree in free {
        for &index in tree.indices {
            let i = index as usize;
            let node = &input.nodes[i];
            let center = slots[i].position.offset(tree.shift);
            let min = center.offset(Bounds::card(node).min);
            delta.x = delta.x.max(scoped_shift(
                target.x,
                min.x,
                node.size.width,
                node.origin.0,
            ));
            delta.y = delta.y.max(scoped_shift(
                target.y,
                min.y,
                node.size.height,
                node.origin.1,
            ));
        }
    }
    delta
}

// Round the minimum allowed authored position up to the next representable
// coordinate. Taking the largest required shift keeps every card inside the old
// origin. At least one card attains that limit, so the next solve is identical.
fn scoped_shift(target: f64, min: f64, size: f32, origin: f32) -> f64 {
    let inset = f64::from(size) * f64::from(origin);
    let limit = target + inset;
    let mut position = limit as f32;
    if f64::from(position) < limit {
        position = position.next_up();
    }
    f64::from(position) - inset - min
}

fn axis_shift(pack_x: bool, distance: f64) -> Point64 {
    if pack_x {
        Point64::new(distance, 0.0)
    } else {
        Point64::new(0.0, distance)
    }
}

fn outline(forest: &Forest, order: &[u32], slots: &mut [Slot], options: &TreeOptions) {
    let root = order[0] as usize;
    let mut top = slots[root].bounds.min.y;
    for &index in order {
        let i = index as usize;
        let size = slots[i].bounds.size();
        let left = if i == root {
            slots[i].bounds.min.x
        } else {
            let parent = slots[forest.parent[i] as usize];
            parent.position.x + parent.bounds.min.x + f64::from(options.rank_gap)
        };
        slots[i].position = Point64::new(left + size.x * 0.5, top + size.y * 0.5);
        top += size.y + f64::from(options.node_gap);
    }
}

impl LocalSolver {
    fn reset(&mut self, count: usize) {
        self.contours
            .resize_with(count, || Contour::new(0, 0.0, 0.0, Branch::LEAF));
        self.bounds.resize(count, (0.0, 0.0));
        self.left.resize(count, false);
    }

    fn tidy(
        &mut self,
        forest: &Forest,
        order: &[u32],
        slots: &mut [Slot],
        input: &PreparedInput,
        options: &TreeOptions,
        work: &mut WorkBudget,
    ) -> Result<(), LayoutError> {
        let root = order[0];
        let mode = slots[root as usize].mode;
        let vertical = matches!(mode, TreeMode::TopDown | TreeMode::BottomUp);
        let bilateral = mode == TreeMode::Bilateral;
        let rank_gap = f64::from(options.rank_gap);
        let gap = f64::from(options.node_gap);
        for &index in order {
            let i = index as usize;
            let size = slots[i].bounds.size();
            let (breadth, depth) = if vertical {
                (size.x, size.y)
            } else {
                (size.y, size.x)
            };
            let branch = if slots[i].section == slots[root as usize].section {
                forest.links[i]
            } else {
                Branch::LEAF
            };
            let mut contour = Contour::new(index, breadth, depth + rank_gap, branch);
            if index != root {
                contour.top = self.contours[forest.parent[i] as usize].bottom();
            }
            self.contours[i] = contour;
        }
        for &index in order[1..].iter().rev() {
            let i = index as usize;
            self.wings.clear();
            self.wings
                .extend(children(&forest.links, self.contours[i].first));
            solve_children(
                &mut self.contours,
                index,
                &self.wings,
                &mut self.lows,
                gap,
                work,
            )?;
            if bilateral {
                let node = self.contours[i];
                let mut low = node.prelim - node.breadth * 0.5;
                let mut high = node.prelim + node.breadth * 0.5;
                for &child in &self.wings {
                    let (start, end) = self.bounds[child as usize];
                    let offset = self.contours[child as usize].modifier;
                    low = low.min(start + offset);
                    high = high.max(end + offset);
                }
                self.bounds[i] = (low, high);
            }
        }
        if bilateral {
            self.balance(forest, root, input, options);
        }
        let mut wing_offsets = [0.0; 2];
        for wing in [false, true] {
            if wing && !bilateral {
                break;
            }
            self.wings.clear();
            self.wings.extend(
                forest
                    .children(root)
                    .filter(|&child| !bilateral || self.left[child as usize] == wing),
            );
            solve_children(
                &mut self.contours,
                root,
                &self.wings,
                &mut self.lows,
                gap,
                work,
            )?;
            wing_offsets[usize::from(wing)] = self.contours[root as usize].prelim;
        }
        let depth_offset = (self.contours[root as usize].depth_size - rank_gap) * 0.5;
        for &index in &order[1..] {
            let i = index as usize;
            let parent = forest.parent[i];
            if bilateral && parent != root {
                self.left[i] = self.left[parent as usize];
            }
            let left = bilateral && self.left[i];
            let base = if parent == root {
                -wing_offsets[usize::from(left)]
            } else {
                self.contours[parent as usize].modifier
            };
            let contour = &mut self.contours[i];
            contour.modifier += base;
            let across = contour.modifier + contour.prelim;
            let depth = (contour.depth_size - rank_gap) * 0.5 + contour.top - depth_offset;
            slots[i].position = match mode {
                TreeMode::Left => Point64::new(-depth, across),
                TreeMode::TopDown => Point64::new(across, depth),
                TreeMode::BottomUp => Point64::new(across, -depth),
                TreeMode::Bilateral if left => Point64::new(-depth, across),
                _ => Point64::new(depth, across),
            };
        }
        Ok(())
    }

    fn balance(
        &mut self,
        forest: &Forest,
        root: u32,
        input: &PreparedInput,
        options: &TreeOptions,
    ) {
        let weight = |child: u32| {
            let (low, high) = self.bounds[child as usize];
            high - low + f64::from(options.node_gap)
        };
        let fixed = |child: u32| {
            let node = input.nodes[child as usize];
            match options.balance_policy {
                BilateralBalancePolicy::KeepExistingSide => node.branch_side,
                BilateralBalancePolicy::RebalanceUnlocked if node.branch_side_locked => {
                    node.branch_side
                }
                _ => BranchSide::Auto,
            }
        };
        let mut load = [0.0, 0.0];
        for child in forest.children(root) {
            match fixed(child) {
                BranchSide::Left => load[0] += weight(child),
                BranchSide::Right => load[1] += weight(child),
                BranchSide::Auto => {}
            }
        }
        for child in forest.children(root) {
            self.left[child as usize] = match fixed(child) {
                BranchSide::Left => true,
                BranchSide::Right => false,
                BranchSide::Auto => {
                    let left = load[0] < load[1];
                    load[usize::from(!left)] += weight(child);
                    left
                }
            };
        }
    }
}

/// Resolve the direction of a clipped section. Only cache the path below the
/// boundary, since other children of a bilateral root can inherit the opposite wing.
fn inherited_mode<S: GraphSource + ?Sized>(
    source: &S,
    root: &PreparedNode,
    default_mode: TreeMode,
    geometry: &crate::LayoutGeometry,
    cache: &mut HashMap<NodeId, TreeMode>,
    work: &mut WorkBudget,
) -> Result<TreeMode, LayoutError> {
    let mut path = HashSet::new();
    let (mut id, mut parent, mut side, mut x) = (
        root.id,
        root.branch_parent,
        root.branch_side,
        root.current_center.x,
    );
    let center_x = |node: &jellyflow::NodeFacts<'_>| {
        let (rect, _) = crate::projection::resolved_rect(
            node,
            &geometry.node_sizes,
            geometry.default_node_size,
        )?;
        Ok::<_, LayoutError>(f64::from(rect.left()) + f64::from(rect.size.width) * 0.5)
    };
    let mode = loop {
        if let Some(&mode) = cache.get(&id) {
            break mode;
        }
        work.charge(1)?;
        if !path.insert(id) {
            return Err(LayoutError::AlgorithmFailed(
                "branch_parent contains a cycle".into(),
            ));
        }
        let next = parent.and_then(|id| source.node(id));
        if let Some(ancestor) = &next
            && ancestor.branch_layout.is_none()
            && ancestor.hierarchy_parent().is_some()
        {
            (id, parent, side, x) = (
                ancestor.id,
                ancestor.hierarchy_parent(),
                ancestor.branch_side,
                center_x(ancestor)?,
            );
            continue;
        }
        let mode = effective_mode(
            next.as_ref().and_then(|node| node.branch_layout),
            default_mode,
        );
        if mode != TreeMode::Bilateral {
            break mode;
        }
        // For Auto, the last authored placement records the wing at this boundary.
        break match side {
            BranchSide::Left => TreeMode::Left,
            BranchSide::Auto
                if next
                    .as_ref()
                    .map(center_x)
                    .transpose()?
                    .is_some_and(|parent| x < parent) =>
            {
                TreeMode::Left
            }
            _ => TreeMode::Right,
        };
    };
    cache.extend(path.into_iter().map(|id| (id, mode)));
    Ok(mode)
}

/// Threads cross the end of a shorter contour. The lows stack tracks which sibling
/// owns each part of the merged contour, for constant-time deferred shift distribution.
fn solve_children(
    contours: &mut [Contour],
    parent: u32,
    siblings: &[u32],
    lows: &mut Vec<(f64, usize)>,
    gap: f64,
    work: &mut WorkBudget,
) -> Result<(), LayoutError> {
    let Some((&first, rest)) = siblings.split_first() else {
        return Ok(());
    };
    let last = rest.last().copied().unwrap_or(first);
    lows.clear();
    lows.push((
        contours[contours[first as usize].left.node as usize].bottom(),
        0,
    ));
    for (offset, &child) in rest.iter().enumerate() {
        let index = offset + 1;
        let low = contours[contours[child as usize].right.node as usize].bottom();
        separate(contours, siblings, index, lows, gap, work)?;
        while lows.last().is_some_and(|&(previous, _)| low >= previous) {
            lows.pop();
        }
        lows.push((low, index));
    }

    let (mut shift, mut change) = (0.0, 0.0);
    for &child in siblings {
        let contour = &mut contours[child as usize];
        shift += contour.shift;
        change += shift + contour.change;
        contour.modifier += change;
        contour.left.offset += change;
        contour.right.offset += change;
    }
    let first = contours[first as usize];
    let last = contours[last as usize];
    let parent = &mut contours[parent as usize];
    parent.prelim = (first.prelim + first.modifier - first.breadth * 0.5
        + last.prelim
        + last.modifier
        + last.breadth * 0.5)
        * 0.5;
    parent.left = first.left;
    parent.right = last.right;
    Ok(())
}

fn separate(
    contours: &mut [Contour],
    siblings: &[u32],
    index: usize,
    lows: &[(f64, usize)],
    gap: f64,
    work: &mut WorkBudget,
) -> Result<(), LayoutError> {
    let child = siblings[index];
    let previous = siblings[index - 1];
    let first_sibling = siblings[0];
    let (mut right, mut left) = (previous, child);
    let mut right_offset = contours[right as usize].modifier;
    let mut left_offset = contours[left as usize].modifier;
    let mut low_index = lows.len() - 1;
    let mut first_pair = true;
    while right != NONE && left != NONE {
        work.charge(1)?;
        let earlier = contours[right as usize];
        let later = contours[left as usize];
        while low_index > 0 && earlier.bottom() > lows[low_index].0 {
            low_index -= 1;
        }
        let distance = (right_offset + earlier.prelim + earlier.breadth * 0.5)
            - (left_offset + later.prelim - later.breadth * 0.5)
            + gap;
        if first_pair || distance > 0.0 {
            left_offset += distance;
            let current = &mut contours[child as usize];
            current.modifier += distance;
            current.left.offset += distance;
            current.right.offset += distance;
            let owner = lows[low_index].1;
            if index > owner + 1 {
                let increment = distance / (index - owner) as f64;
                current.shift -= increment;
                current.change -= distance - increment;
                contours[siblings[owner + 1] as usize].shift += increment;
            }
        }
        first_pair = false;
        if earlier.bottom() <= later.bottom() {
            right = earlier.next(false);
            if right != NONE {
                right_offset += contours[right as usize].modifier;
            }
        }
        if earlier.bottom() >= later.bottom() {
            left = later.next(true);
            if left != NONE {
                left_offset += contours[left as usize].modifier;
            }
        }
    }

    if right == NONE && left != NONE {
        let tip = contours[first_sibling as usize].left;
        let correction = left_offset - contours[left as usize].modifier - tip.offset;
        let thread = &mut contours[tip.node as usize];
        thread.left_thread = left;
        thread.modifier += correction;
        thread.prelim -= correction;
        contours[first_sibling as usize].left = contours[child as usize].left;
    } else if left == NONE && right != NONE {
        let tip = contours[child as usize].right;
        let correction = right_offset - contours[right as usize].modifier - tip.offset;
        let thread = &mut contours[tip.node as usize];
        thread.right_thread = right;
        thread.modifier += correction;
        thread.prelim -= correction;
        contours[child as usize].right = contours[previous as usize].right;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LayoutRequest, projection::PreparedRun};
    use jellyflow::{CanvasPoint, Graph, Node};

    #[test]
    fn sections_visit_each_card_once_and_only_duplicate_mode_boundaries_as_leaves() {
        use BranchLayoutMode::{Bilateral, BottomUp, Right, TopDown};
        let mut graph: Graph = Graph::new();
        let mut parent = None;
        for (i, mode) in [
            Some(Right),
            None,
            Some(TopDown),
            Some(TopDown),
            Some(BottomUp),
            Some(Bilateral),
            None,
        ]
        .into_iter()
        .enumerate()
        {
            let mut node = Node::new("node", CanvasPoint::default(), ())
                .with_id(NodeId::from_u64(i as u64 + 1))
                .with_branch_layout(mode);
            node.branch_parent = parent;
            parent = Some(graph.add_node(node));
        }
        let mut scratch = FlexTreeScratch::default();
        let mut work = WorkBudget::new(None);
        let run = PreparedRun::prepare(&graph, &LayoutRequest::default(), &mut work).unwrap();
        scratch
            .solve(
                &graph,
                &run.input,
                &TreeOptions::default(),
                &Default::default(),
                &mut work,
            )
            .unwrap();
        let mut real = [0; 7];
        let mut proxies = [0; 7];
        for (section, order) in scratch.sections.iter().enumerate() {
            for &index in order {
                let i = index as usize;
                let id = run.input.nodes[i].id.as_u128() as usize - 1;
                if section == scratch.slots[i].section {
                    real[id] += 1;
                } else {
                    proxies[id] += 1;
                    assert_eq!(scratch.local.contours[i].first, NONE);
                }
            }
        }
        assert_eq!(real, [1; 7]);
        assert_eq!(proxies, [0, 0, 1, 0, 1, 1, 0]);
    }
}
