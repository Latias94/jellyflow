use std::collections::{HashMap, HashSet};

use jellyflow::{BranchSide, EdgeKind, GraphSource, NodeId};

use crate::projection::{
    Centers, CoordinateFrame, Placements, Point64, PreparedInput, PreparedNode,
    placements_from_centers,
};
use crate::work::WorkBudget;
use crate::{LayoutError, TreeMode, TreeOptions, TreeSource};

const NONE: u32 = u32::MAX;

/// Reusable storage for the ordered forest and non-layered contour passes.
#[derive(Default)]
pub(crate) struct FlexTreeScratch {
    pub(crate) forest: Forest,
    contours: Vec<Contour>,
    lows: Vec<(f64, usize)>,
    wings: Vec<u32>,
    bounds: Vec<(f64, f64)>,
    indents: Vec<f64>,
    left: Vec<bool>,
}

#[derive(Default)]
pub(crate) struct Forest {
    pub roots: Vec<u32>,
    pub links: Vec<Branch>,
    indices: HashMap<NodeId, u32>,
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
        self.links.resize(
            count,
            Branch {
                first: NONE,
                last: NONE,
                next: NONE,
            },
        );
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
        if input.scoped {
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

impl FlexTreeScratch {
    pub(crate) fn solve<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        input: &PreparedInput,
        options: &TreeOptions,
        work: &mut WorkBudget,
    ) -> Result<Placements, LayoutError> {
        self.forest.prepare(source, input, options.source, work)?;
        let centers = if options.mode == TreeMode::IndentOutline {
            self.outline(input, work)?
        } else {
            self.tidy(source, input, options.mode, work)?
        };
        let edges = input
            .edges
            .iter()
            .filter(|edge| edge.kind != EdgeKind::Reference);
        placements_from_centers(centers, edges, CoordinateFrame::NormalizeToMargin)
    }

    fn outline(
        &mut self,
        input: &PreparedInput,
        work: &mut WorkBudget,
    ) -> Result<Centers, LayoutError> {
        let mut centers = HashMap::with_capacity(input.nodes.len());
        self.indents.clear();
        self.indents.resize(input.nodes.len(), 0.0);
        let gap = f64::from(input.spacing.nodesep);
        let indent = f64::from(input.spacing.ranksep);
        let mut top = 0.0;
        for &index in &self.forest.order {
            work.charge(1)?;
            let node = input.nodes[index as usize];
            let parent = self.forest.parent[index as usize];
            let left = if parent == NONE {
                0.0
            } else {
                self.indents[parent as usize] + indent
            };
            self.indents[index as usize] = left;
            let center = Point64::new(
                left + f64::from(node.size.width) * 0.5,
                top + f64::from(node.size.height) * 0.5,
            );
            centers.insert(node.id, center);
            top += f64::from(node.size.height) + gap;
        }
        Ok(centers)
    }

    fn tidy<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        input: &PreparedInput,
        mode: TreeMode,
        work: &mut WorkBudget,
    ) -> Result<Centers, LayoutError> {
        let vertical = matches!(mode, TreeMode::TopDown | TreeMode::BottomUp);
        let rank_gap = f64::from(input.spacing.ranksep);
        let gap = f64::from(input.spacing.nodesep);
        self.contours.clear();
        for (index, node) in input.nodes.iter().enumerate() {
            let width = f64::from(node.size.width);
            let height = f64::from(node.size.height);
            let (breadth, depth) = if vertical {
                (width, height)
            } else {
                (height, width)
            };
            self.contours.push(Contour::new(
                index as u32,
                breadth,
                depth + rank_gap,
                self.forest.links[index],
            ));
        }
        let bilateral = mode == TreeMode::Bilateral;
        if bilateral {
            self.bounds.resize(input.nodes.len(), (0.0, 0.0));
        }
        for &index in &self.forest.order {
            work.charge(1)?;
            let parent = self.forest.parent[index as usize];
            if parent != NONE {
                self.contours[index as usize].top = self.contours[parent as usize].bottom();
            }
        }
        for &index in self.forest.order.iter().rev() {
            work.charge(1)?;
            if self.forest.parent[index as usize] == NONE {
                continue;
            }
            self.wings.clear();
            self.wings.extend(self.forest.children(index));
            solve_children(
                &mut self.contours,
                index,
                &self.wings,
                &mut self.lows,
                gap,
                work,
            )?;
            if bilateral {
                let node = self.contours[index as usize];
                let mut low = node.prelim - node.breadth * 0.5;
                let mut high = node.prelim + node.breadth * 0.5;
                for &child in &self.wings {
                    let (start, end) = self.bounds[child as usize];
                    let offset = self.contours[child as usize].modifier;
                    low = low.min(start + offset);
                    high = high.max(end + offset);
                }
                self.bounds[index as usize] = (low, high);
            }
        }
        if bilateral {
            self.balance(source, input, gap, work)?;
        }

        let mut centers = HashMap::with_capacity(input.nodes.len());
        let mut cursor = 0.0;
        for component in self.forest.components() {
            let root = component[0];
            let split_wings = bilateral && input.nodes[root as usize].branch_parent.is_none();
            let mut wing_offsets = [0.0; 2];
            self.wings.clear();
            if split_wings {
                for wing in [false, true] {
                    self.wings.clear();
                    self.wings.extend(
                        self.forest
                            .children(root)
                            .filter(|&child| self.left[child as usize] == wing),
                    );
                    solve_children(
                        &mut self.contours,
                        root,
                        &self.wings,
                        &mut self.lows,
                        gap,
                        work,
                    )?;
                    if !self.wings.is_empty() {
                        wing_offsets[usize::from(wing)] = self.contours[root as usize].prelim;
                    }
                }
                self.contours[root as usize].prelim = 0.0;
            } else {
                self.wings.extend(self.forest.children(root));
                solve_children(
                    &mut self.contours,
                    root,
                    &self.wings,
                    &mut self.lows,
                    gap,
                    work,
                )?;
            }

            let mut component_min = f64::INFINITY;
            let mut component_max = f64::NEG_INFINITY;
            let root_prelim = self.contours[root as usize].prelim;
            for &index in component {
                work.charge(1)?;
                let parent = self.forest.parent[index as usize];
                let base = if parent == NONE {
                    -root_prelim
                } else if split_wings && parent == root {
                    -wing_offsets[usize::from(self.left[index as usize])]
                } else {
                    self.contours[parent as usize].modifier
                };
                let contour = &mut self.contours[index as usize];
                contour.modifier += base;
                let center = contour.modifier + contour.prelim;
                component_min = component_min.min(center - contour.breadth * 0.5);
                component_max = component_max.max(center + contour.breadth * 0.5);
            }
            let depth_offset = (self.contours[root as usize].depth_size - rank_gap) * 0.5;
            for &index in component {
                let node = input.nodes[index as usize];
                let contour = self.contours[index as usize];
                let across = cursor - component_min + contour.modifier + contour.prelim;
                let depth = (contour.depth_size - rank_gap) * 0.5 + contour.top - depth_offset;
                let point = match mode {
                    TreeMode::Left => Point64::new(-depth, across),
                    TreeMode::TopDown => Point64::new(across, depth),
                    TreeMode::BottomUp => Point64::new(across, -depth),
                    TreeMode::Bilateral if self.left[index as usize] => {
                        Point64::new(-depth, across)
                    }
                    _ => Point64::new(depth, across),
                };
                centers.insert(node.id, point);
            }
            cursor += component_max - component_min + gap.max(f64::from(input.spacing.edgesep));
        }
        Ok(centers)
    }

    fn balance<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        input: &PreparedInput,
        gap: f64,
        work: &mut WorkBudget,
    ) -> Result<(), LayoutError> {
        self.left.clear();
        self.left.resize(input.nodes.len(), false);
        let wing_load = |child: u32| {
            let (low, high) = self.bounds[child as usize];
            high - low + gap
        };
        let mut inherited = HashMap::new();
        let mut visited = HashSet::new();
        for &root in &self.forest.roots {
            let root_node = input.nodes[root as usize];
            if root_node.branch_parent.is_some() {
                let left = inherited_wing(source, root_node, &mut inherited, &mut visited, work)?;
                self.left[root as usize] = left;
                for child in self.forest.children(root) {
                    self.left[child as usize] = left;
                }
                continue;
            }
            let mut load = [0.0, 0.0];
            for child in self.forest.children(root) {
                match input.nodes[child as usize].branch_side {
                    BranchSide::Left => load[0] += wing_load(child),
                    BranchSide::Right => load[1] += wing_load(child),
                    BranchSide::Auto => {}
                }
            }
            for child in self.forest.children(root) {
                self.left[child as usize] = match input.nodes[child as usize].branch_side {
                    BranchSide::Left => true,
                    BranchSide::Right => false,
                    BranchSide::Auto => {
                        let left = load[0] < load[1];
                        load[usize::from(!left)] += wing_load(child);
                        left
                    }
                };
            }
        }
        for &index in &self.forest.order {
            work.charge(1)?;
            let parent = self.forest.parent[index as usize];
            if parent != NONE && self.forest.parent[parent as usize] != NONE {
                self.left[index as usize] = self.left[parent as usize];
            }
        }
        Ok(())
    }
}

fn inherited_wing<S: GraphSource + ?Sized>(
    source: &S,
    root: PreparedNode,
    cache: &mut HashMap<NodeId, bool>,
    visited: &mut HashSet<NodeId>,
    work: &mut WorkBudget,
) -> Result<bool, LayoutError> {
    visited.clear();
    let (mut id, mut parent, mut side, mut x) =
        (root.id, root.branch_parent, root.branch_side, root.pos.x);
    let left = loop {
        if let Some(&left) = cache.get(&id) {
            break left;
        }
        work.charge(1)?;
        if !visited.insert(id) {
            return Err(LayoutError::AlgorithmFailed(
                "branch_parent contains a cycle".into(),
            ));
        }
        let Some(next) = parent.and_then(|parent| source.node(parent)) else {
            break side == BranchSide::Left;
        };
        if next.branch_parent.is_none() {
            // An Auto branch that has already been laid out records its wing in its position.
            break match side {
                BranchSide::Left => true,
                BranchSide::Right => false,
                BranchSide::Auto => x < next.pos.x,
            };
        }
        (id, parent, side, x) = (next.id, next.branch_parent, next.branch_side, next.pos.x);
    };
    cache.extend(visited.iter().map(|&id| (id, left)));
    Ok(left)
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
