use super::{Bounds, FlexTreeScratch, Forest, Slot, effective_mode};
use crate::projection::{Centers, Point64, PreparedInput, PreparedNode};
use crate::work::WorkBudget;
use crate::{LayoutError, TreeForestPolicy, TreeMode, TreeOptions};
use jellyflow::{BranchLayoutMode, BranchSide, GraphSource, NodeId};
use rustc_hash::{FxHashMap, FxHashSet};

impl FlexTreeScratch {
    pub(super) fn partition<S: GraphSource + ?Sized>(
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
        let mut inherited = FxHashMap::default();
        let mut ancestors = FxHashMap::default();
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
            } else if let Some(parent) = node.branch_parent {
                validate_ancestors(source, parent, &mut ancestors, work)?;
                if super::explicit_mode(node.branch_layout).is_none() {
                    mode = inherited_mode(
                        &ancestors,
                        node,
                        options.mode,
                        geometry,
                        &mut inherited,
                        work,
                    )?;
                }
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

    pub(super) fn place(
        &mut self,
        input: &PreparedInput,
        options: &TreeOptions,
        work: &mut WorkBudget,
    ) -> Result<Centers, LayoutError> {
        work.charge(input.nodes.len())?;
        let pack_x = matches!(options.mode, TreeMode::TopDown | TreeMode::BottomUp);
        let mut centers = Centers::with_capacity_and_hasher(input.nodes.len(), Default::default());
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

pub(super) fn axis_shift(pack_x: bool, distance: f64) -> Point64 {
    if pack_x {
        Point64::new(distance, 0.0)
    } else {
        Point64::new(0.0, distance)
    }
}

pub(super) fn outline(forest: &Forest, order: &[u32], slots: &mut [Slot], options: &TreeOptions) {
    let root = order[0] as usize;
    let mut top = slots[root].bounds.min.y;
    for &index in order {
        let i = index as usize;
        let size = slots[i].bounds.size();
        let left = if i == root {
            slots[i].bounds.min.x
        } else {
            let p = forest.parent[i];
            let parent = slots[p as usize];
            let indent = options.rank_gap_for_parent(forest.parent(p).is_none());
            parent.position.x + parent.bounds.min.x + f64::from(indent)
        };
        slots[i].position = Point64::new(left + size.x * 0.5, top + size.y * 0.5);
        top += size.y + f64::from(options.node_gap);
    }
}

// An explicit direction ends inheritance, but cannot certify the rest of the chain.
// Keep facts from validated suffixes so clipped siblings share one document walk.
fn validate_ancestors<'a, S: GraphSource + ?Sized>(
    source: &'a S,
    mut id: NodeId,
    ancestors: &mut FxHashMap<NodeId, jellyflow::NodeFacts<'a>>,
    work: &mut WorkBudget,
) -> Result<(), LayoutError> {
    let mut path = FxHashSet::default();
    loop {
        if path.contains(&id) {
            return Err(LayoutError::AlgorithmFailed(
                "branch_parent contains a cycle".into(),
            ));
        }
        if ancestors.contains_key(&id) {
            break;
        }
        work.charge(1)?;
        let Some(node) = source.node(id) else { break };
        let parent = node.hierarchy_parent();
        path.insert(id);
        ancestors.insert(id, node);
        let Some(parent) = parent else { break };
        id = parent;
    }
    Ok(())
}

/// Resolve the direction of a clipped section. Only cache the path below the
/// boundary, since other children of a bilateral root can inherit the opposite wing.
fn inherited_mode(
    ancestors: &FxHashMap<NodeId, jellyflow::NodeFacts<'_>>,
    root: &PreparedNode,
    default_mode: TreeMode,
    geometry: &crate::LayoutGeometry,
    cache: &mut FxHashMap<NodeId, TreeMode>,
    work: &mut WorkBudget,
) -> Result<TreeMode, LayoutError> {
    let mut path = Vec::new();
    let (mut id, mut parent, mut side, mut x) = (
        root.id,
        root.branch_parent,
        root.branch_side,
        root.current_center.x,
    );
    let center_x = |node: &jellyflow::NodeFacts<'_>| {
        let rect = crate::projection::resolve_node_rect(
            node,
            geometry.node_sizes.get(&node.id).copied(),
            geometry,
        )?
        .rect;
        Ok::<_, LayoutError>(f64::from(rect.left()) + f64::from(rect.size.width) * 0.5)
    };
    let mode = loop {
        if let Some(&mode) = cache.get(&id) {
            break mode;
        }
        work.charge(1)?;
        path.push(id);
        let next = parent.and_then(|id| ancestors.get(&id));
        if let Some(ancestor) = next
            && super::explicit_mode(ancestor.branch_layout).is_none()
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
        let mode = effective_mode(next.and_then(|node| node.branch_layout), default_mode);
        if mode != TreeMode::Bilateral {
            break mode;
        }
        // For Auto, the last authored placement records the wing at this boundary.
        break match side {
            BranchSide::Left => TreeMode::Left,
            BranchSide::Auto
                if next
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
