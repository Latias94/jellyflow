use super::{Branch, Forest, NONE, Slot, forest::children};
use crate::projection::{Point64, PreparedInput};
use crate::work::WorkBudget;
use crate::{BilateralBalancePolicy, LayoutError, TreeMode, TreeOptions};
use jellyflow::BranchSide;

#[derive(Default)]
pub(super) struct LocalSolver {
    contours: Vec<Contour>,
    lows: Vec<(f64, usize)>,
    wings: Vec<u32>,
    bounds: Vec<(f64, f64)>,
    pub(super) left: Vec<bool>,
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

impl LocalSolver {
    #[cfg(test)]
    pub(super) fn is_leaf(&self, i: usize) -> bool {
        self.contours[i].first == NONE
    }

    pub(super) fn reset(&mut self, count: usize) {
        self.contours
            .resize_with(count, || Contour::new(0, 0.0, 0.0, Branch::LEAF));
        self.bounds.resize(count, (0.0, 0.0));
        self.left.resize(count, false);
    }

    pub(super) fn tidy(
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
        // A nested section starts at a mode boundary inside the same component.
        let root_gap = f64::from(options.rank_gap_for_parent(forest.parent(root).is_none()));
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
            let trailing_gap = if index == root { root_gap } else { rank_gap };
            let mut contour = Contour::new(index, breadth, depth + trailing_gap, branch);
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
        let depth_offset = (self.contours[root as usize].depth_size - root_gap) * 0.5;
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
