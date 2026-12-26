use super::{Draft, Editor, Error, Result, finite, placement::document_sizes};
use crate::{MindmapPolicy, PendingNodeSpec};
use crate::{
    ordering::{BranchIndex, Measurements, descendants, facts, wrap_roots},
    queries::{obstacle_bounds, solve},
};
use jellyflow::{
    BranchAxis, BranchLayoutMode as Mode, BranchSide as Side, CanvasPoint, CanvasRect, CanvasSize,
    GraphSource, HandlePosition, HierarchicalSpatialIndex, NodeId, StoreError, node_bounds_checked,
};
use jellyflow_layout::{
    BilateralBalancePolicy, LayoutGeometry, LayoutNodePosition, LayoutResult, LayoutScratch,
};
use rustc_hash::{FxHashMap, FxHashSet};

impl<S: GraphSource + ?Sized> Editor<'_, '_, S> {
    pub(super) fn wrap(
        &mut self,
        targets: &[NodeId],
        parent: &PendingNodeSpec,
        side: Option<Side>,
    ) -> Result<()> {
        let mode = self.policy.layout.branch_layout_mode();
        let roots = wrap_roots(
            &self.draft,
            targets.iter().copied(),
            parent,
            self.policy,
            Some(self.geometry),
        )?;
        let explicit = side.filter(|s| *s != Side::Auto);
        let axes = mode.resolve_axes(explicit);
        // Keep the entire selection on one wing, including the first bilateral solve.
        let wing = explicit.unwrap_or(match axes.growth_handle {
            HandlePosition::Left => Side::Left,
            HandlePosition::Right => Side::Right,
            _ => Side::Auto,
        });
        let mut bounds: Option<CanvasRect> = None;
        for &id in &roots {
            let n = facts(&self.draft, id)?;
            let size = n.sizing.resolve(
                self.geometry.node_sizes.get(&id).copied(),
                self.policy.default_card_size,
            );
            let rect =
                node_bounds_checked(n.pos, size, n.origin).ok_or(StoreError::InvalidGeometry)?;
            bounds = Some(match bounds {
                Some(b) => b.union(rect).ok_or(StoreError::InvalidGeometry)?,
                None => rect,
            });
            if let Some(old) = n.branch_parent {
                self.touch(old)?;
            }
        }
        let bounds = bounds.ok_or(StoreError::InvalidGeometry)?;
        let center = bounds.center().ok_or(StoreError::InvalidGeometry)?;
        let size = parent
            .sizing
            .resolve(Some(parent.size_hint), self.policy.default_card_size);
        let (w, h) = (size.width, size.height);
        let gap = self.policy.rank_gap_for_parent(true);
        let origin = match axes.growth_handle {
            _ if mode == Mode::IndentOutline => CanvasPoint::new(
                bounds.left() - gap,
                bounds.top() - self.policy.spacing.nodesep - h,
            ),
            HandlePosition::Left => CanvasPoint::new(bounds.right() + gap, center.y - h * 0.5),
            HandlePosition::Top => CanvasPoint::new(center.x - w * 0.5, bounds.bottom() + gap),
            HandlePosition::Bottom => CanvasPoint::new(center.x - w * 0.5, bounds.top() - gap - h),
            HandlePosition::Right => CanvasPoint::new(bounds.left() - gap - w, center.y - h * 0.5),
        };
        let pos = origin + CanvasPoint::new(parent.origin.0 * w, parent.origin.1 * h);
        self.draft.add(parent, pos)?;
        self.plan.anchor_node = Some(parent.id);
        self.plan.affected_roots.push(parent.id);
        let locked = mode == Mode::Bilateral && explicit.is_some();
        self.draft.prune_detached(&roots, Some(parent.id));
        for (index, &id) in roots.iter().enumerate() {
            self.reparent(id, Some(parent.id), index as i64 * 10, wing, locked)?;
        }
        self.draft.set_children(Some(parent.id), roots);
        self.record_creation(parent.clone())
    }
}

// Never move an independent card to make room. If recentering an old tree
// would hit one, keep the entire old tree at its authored positions and solve
// only the wrapper. This also keeps its existing routes and offsets intact.
pub(super) fn solve_at_selection<S: GraphSource + ?Sized>(
    source: &mut Draft<'_, S>,
    policy: &MindmapPolicy,
    geometry: &LayoutGeometry,
    roots: &[NodeId],
    parent: &PendingNodeSpec,
    scratch: &mut LayoutScratch,
) -> Result<LayoutResult> {
    let tree = FxHashSet::from_iter(descendants(source, &[parent.id]));
    let mut authored = FxHashMap::default();
    let mut valid = true;
    source.for_each_node(&mut |n| {
        if tree.contains(&n.id) {
            return;
        }
        match obstacle_bounds(&n, geometry, policy.default_card_size, None) {
            Ok(Some(rect)) => {
                authored.insert(n.id, rect);
            }
            Ok(None) => {}
            Err(_) => valid = false,
        }
    });
    if !valid {
        return Err(StoreError::InvalidGeometry.into());
    }
    let mut sizes = document_sizes(geometry);
    sizes.node_sizes.insert(parent.id, parent.size_hint);
    let mut place = |source: &Draft<'_, S>, roots: &[NodeId]| {
        solve(
            source,
            policy,
            &mut sizes,
            roots,
            Some(parent.id),
            BilateralBalancePolicy::KeepExistingSide,
            scratch,
        )
    };
    let mut result = place(source, roots)?;
    let mut old = FxHashMap::default();
    for p in &result.nodes {
        if authored.contains_key(&p.node) {
            old.insert(
                p.node,
                placed_rect(source, p, &result, geometry, policy.default_card_size)?,
            );
        }
    }
    let mut obstacles = HierarchicalSpatialIndex::default();
    let mut old_roots = FxHashMap::default();
    if !old.is_empty() {
        let mut branches = BranchIndex::new(source, policy, Measurements::Layout(geometry));
        for (&id, &r) in &authored {
            let rect = if let Some(&candidate) = old.get(&id) {
                old_roots.insert(id, branches.get(id)?.root);
                candidate
            } else {
                r
            };
            obstacles.upsert(id, rect);
            if !obstacles.contains(id) {
                return Err(StoreError::InvalidGeometry.into());
            }
        }
    }
    let keep_old = old.iter().any(|(id, &r)| {
        authored[id] != r
            && obstacles.any_in_rect(r, |other| {
                let Some(&candidate) = old.get(&other) else {
                    return overlaps(r, authored[&other]);
                };
                old_roots[id] != old_roots[&other]
                    && overlaps(r, candidate)
                    && !overlaps(authored[id], authored[&other])
            })
    });
    let only_parent = [parent.id];
    let roots = if keep_old {
        result = place(source, &only_parent)?;
        &only_parent[..]
    } else {
        authored.extend(old);
        roots
    };
    let bounds = tree_bounds(source, &tree, &result, geometry, policy.default_card_size)?;
    let horizontal = policy
        .layout
        .branch_layout_mode()
        .resolve_axes(None)
        .sibling_axis
        == BranchAxis::Horizontal;
    let shift = open_slot(
        bounds,
        authored.values().copied(),
        horizontal,
        policy.spacing.nodesep,
    );
    if shift != 0. {
        let delta = if horizontal {
            CanvasPoint::new(shift, 0.)
        } else {
            CanvasPoint::new(0., shift)
        };
        let node = source.edit(parent.id)?;
        node.pos = finite(node.pos + delta)?;
        result = place(source, roots)?;
    }
    // Verify rounded coordinates, including the second solve and any radial layout.
    let bounds = tree_bounds(source, &tree, &result, geometry, policy.default_card_size)?;
    if authored.values().any(|&r| overlaps(bounds, r)) {
        return Err(Error::Invalid("wrapped tree overlaps an existing card"));
    }
    Ok(result)
}

pub(super) fn overlaps(a: CanvasRect, b: CanvasRect) -> bool {
    a.left() < b.right() && b.left() < a.right() && a.top() < b.bottom() && b.top() < a.bottom()
}

fn tree_bounds<S: GraphSource + ?Sized>(
    source: &Draft<'_, S>,
    tree: &FxHashSet<NodeId>,
    result: &LayoutResult,
    geometry: &LayoutGeometry,
    fallback: CanvasSize,
) -> Result<CanvasRect> {
    let mut bounds: Option<CanvasRect> = None;
    for p in result.nodes.iter().filter(|p| tree.contains(&p.node)) {
        let r = placed_rect(source, p, result, geometry, fallback)?;
        bounds = Some(match bounds {
            Some(b) => b.union(r).ok_or(StoreError::InvalidGeometry)?,
            None => r,
        });
    }
    bounds.ok_or(StoreError::InvalidGeometry.into())
}

fn placed_rect<S: GraphSource + ?Sized>(
    source: &Draft<'_, S>,
    placement: &LayoutNodePosition,
    result: &LayoutResult,
    geometry: &LayoutGeometry,
    fallback: CanvasSize,
) -> Result<CanvasRect> {
    let node = facts(source, placement.node)?;
    let anchor_size = if result.collapsed_containers.contains_key(&node.id) {
        let measured = geometry
            .node_sizes
            .get(&node.id)
            .copied()
            .filter(|size| size.is_positive_finite());
        node.sizing.resolve(measured, fallback)
    } else {
        placement.size
    };
    node_bounds_checked(placement.pos, anchor_size, node.origin)
        .map(|rect| CanvasRect::new(rect.origin, placement.size))
        .filter(|rect| rect.is_positive_finite())
        .ok_or(StoreError::InvalidGeometry.into())
}

fn open_slot(
    bounds: CanvasRect,
    obstacles: impl Iterator<Item = CanvasRect>,
    horizontal: bool,
    gap: f32,
) -> f32 {
    let project = |r: CanvasRect| {
        if horizontal {
            (r.top(), r.bottom(), r.left(), r.right())
        } else {
            (r.left(), r.right(), r.top(), r.bottom())
        }
    };
    let (left, right, top, bottom) = project(bounds);
    let mut blocked = Vec::new();
    for r in obstacles {
        let (a, b, start, end) = project(r);
        if left < b && a < right {
            blocked.push((start - bottom - gap, end - top + gap));
        }
    }
    blocked.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    let mut down = 0.0_f32;
    for &(start, end) in &blocked {
        if start < down {
            down = down.max(end);
        }
    }
    let mut up = 0.0_f32;
    for &(start, end) in blocked.iter().rev() {
        if end > up {
            up = up.min(start);
        }
    }
    if down <= -up { down } else { up }
}
