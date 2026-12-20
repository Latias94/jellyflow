use super::{Draft, Editor, Result, descendants, facts, finite, solve, wrap_roots};
use crate::{MindmapPolicy, PendingNodeSpec};
use jellyflow::{
    BranchAxis, BranchLayoutMode as Mode, BranchSide as Side, CanvasPoint, CanvasRect, CanvasSize,
    GraphSource, HandlePosition, NodeFacts, NodeId, StoreError, model::normalized_origin,
};
use jellyflow_layout::{BilateralBalancePolicy, LayoutGeometry, LayoutResult, LayoutScratch};
use rustc_hash::{FxHashMap, FxHashSet};

fn rect(node: &NodeFacts<'_>, pos: CanvasPoint, size: CanvasSize) -> CanvasRect {
    let (x, y) = normalized_origin(node.origin);
    CanvasRect::new(
        pos - CanvasPoint::new(x * size.width, y * size.height),
        size,
    )
}

impl Editor<'_, '_> {
    pub(super) fn wrap(
        &mut self,
        targets: &[NodeId],
        parent: &PendingNodeSpec,
        side: Option<Side>,
    ) -> Result<()> {
        let mode = self.policy.default_layout;
        let roots = wrap_roots(&self.draft, targets.iter().copied(), parent, mode)?;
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
            let rect = rect(&n, n.pos, size);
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
        let gap = self.policy.spacing.ranksep;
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
        for (index, &id) in roots.iter().enumerate() {
            self.reparent(id, Some(parent.id), index as i64 * 10, wing, locked)?;
        }
        self.draft.set_children(Some(parent.id), roots);
        self.record_creation(parent.clone())
    }
}

// Independent roots are pinned by the solver. Find the nearest open sibling-axis
// interval for the new tree, using the *solved* positions of former siblings.
pub(super) fn solve_at_selection(
    source: &mut Draft<'_>,
    policy: &MindmapPolicy,
    sizes: LayoutGeometry,
    roots: &[NodeId],
    parent: NodeId,
    scratch: &mut LayoutScratch,
) -> Result<LayoutResult> {
    let mut place = |source: &Draft<'_>, sizes| {
        solve(
            source,
            policy,
            sizes,
            roots,
            Some(parent),
            BilateralBalancePolicy::KeepExistingSide,
            scratch,
        )
    };
    let result = place(source, sizes.clone())?;
    let tree = FxHashSet::from_iter(descendants(source, &[parent]));
    let mut bounds: Option<CanvasRect> = None;
    let mut old = FxHashMap::default();
    for p in &result.nodes {
        let r = rect(&facts(source, p.node)?, p.pos, p.size);
        if tree.contains(&p.node) {
            bounds = Some(match bounds {
                Some(b) => b.union(r).ok_or(StoreError::InvalidGeometry)?,
                None => r,
            });
        } else {
            old.insert(p.node, r);
        }
    }
    let bounds = bounds.ok_or(StoreError::InvalidGeometry)?;
    let horizontal =
        policy.default_layout.resolve_axes(None).sibling_axis == BranchAxis::Horizontal;
    let project = |r: CanvasRect| {
        if horizontal {
            (r.top(), r.bottom(), r.left(), r.right())
        } else {
            (r.left(), r.right(), r.top(), r.bottom())
        }
    };
    let (left, right, top, bottom) = project(bounds);
    let gap = policy.spacing.nodesep;
    let mut blocked = Vec::new();
    source.for_each_node(&mut |n| {
        if n.hidden || n.is_container || tree.contains(&n.id) {
            return;
        }
        let r = old.get(&n.id).copied().unwrap_or_else(|| {
            let size = n.sizing.resolve(
                sizes.node_sizes.get(&n.id).copied(),
                policy.default_card_size,
            );
            rect(&n, n.pos, size)
        });
        let (a, b, start, end) = project(r);
        if left < b && a < right {
            blocked.push((start - bottom - gap, end - top + gap));
        }
    });
    blocked.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    let mut up = 0.0_f32;
    let mut down = 0.0_f32;
    for &(start, end) in &blocked {
        if start < down {
            down = down.max(end);
        }
    }
    if down == 0. {
        return Ok(result);
    }
    for &(start, end) in blocked.iter().rev() {
        if end > up {
            up = up.min(start);
        }
    }
    let shift = if down <= -up { down } else { up };
    let delta = if horizontal {
        CanvasPoint::new(shift, 0.)
    } else {
        CanvasPoint::new(0., shift)
    };
    let node = source.edit(parent)?;
    node.pos = finite(node.pos + delta)?;
    place(source, sizes)
}
