use crate::{
    MindmapLayoutStrategy, MindmapPolicy,
    ordering::{BranchIndex, Measurements},
};
use jellyflow::{
    BranchLayoutMode as Mode, BranchSide, CanvasView, GraphSource, HandlePosition, NodeId,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ArrowDirection {
    Left,
    Right,
    Up,
    Down,
}

/// Follow the effective growth axis and skip folded, hidden and out-of-focus nodes.
pub fn navigate_branch(
    source: &dyn GraphSource,
    view: &CanvasView,
    policy: &MindmapPolicy,
    current: NodeId,
    dir: ArrowDirection,
) -> Option<NodeId> {
    use ArrowDirection::*;
    if !view.is_node_effectively_visible(current) {
        return None;
    }
    let parent = source.node(current)?.hierarchy_parent();
    if matches!(policy.layout_strategy, MindmapLayoutStrategy::Radial(_)) {
        let center = view.node_rect(source, current)?.center()?;
        let siblings = parent.map(|p| view.outline_children(p)).unwrap_or_default();
        return parent
            .into_iter()
            .chain(view.outline_children(current))
            .chain(siblings)
            .filter(|&id| id != current && view.is_node_effectively_visible(id))
            .filter_map(|id| {
                let candidate = view.node_rect(source, id)?.center()?;
                let x = f64::from(candidate.x) - f64::from(center.x);
                let y = f64::from(candidate.y) - f64::from(center.y);
                let (forward, cross) = match dir {
                    Left => (-x, y),
                    Right => (x, y),
                    Up => (-y, x),
                    Down => (y, x),
                };
                (forward > 0. && cross.abs() <= forward).then_some((id, x * x + y * y))
            })
            .min_by(|(a, da), (b, db)| da.total_cmp(db).then_with(|| a.cmp(b)))
            .map(|(id, _)| id);
    }
    let mut index = BranchIndex::new(source, policy, Measurements::View(view));
    let outgoing = index.get(current).ok()?;
    let zone = match parent {
        Some(p) => index.get(p).ok()?,
        None => outgoing,
    };
    let split = parent.is_some() && zone.splits();
    let wing = if split {
        index.side_of(current)
    } else {
        zone.wing
    };
    let incoming = zone.mode.resolve_axes(wing);
    let growth = outgoing.mode.resolve_axes(outgoing.wing).growth_handle;
    let handle = match dir {
        Up => HandlePosition::Top,
        Down => HandlePosition::Bottom,
        Left => HandlePosition::Left,
        Right => HandlePosition::Right,
    };
    let adjacent = |ids: Vec<NodeId>, prev: bool| {
        let index = ids.iter().position(|&id| id == current)?;
        ids.get(if prev {
            index.checked_sub(1)?
        } else {
            index + 1
        })
        .copied()
    };
    if zone.mode == Mode::IndentOutline
        && outgoing.mode == Mode::IndentOutline
        && matches!(dir, Up | Down)
    {
        return adjacent(
            view.build_outline_projection()
                .into_iter()
                .map(|r| r.node)
                .collect(),
            dir == Up,
        );
    }
    let mut children = view
        .outline_children(current)
        .into_iter()
        .filter(|&id| view.is_node_effectively_visible(id));
    // A new zone may grow along the incoming or sibling axis. Prefer an
    // actual child on that axis, then fall back to the parent zone.
    if outgoing.splits() && matches!(dir, Left | Right) {
        let side = if dir == Left {
            BranchSide::Left
        } else {
            BranchSide::Right
        };
        if let Some(child) = children.find(|&id| index.side_of(id) == Some(side)) {
            return Some(child);
        }
    } else if handle == growth
        && let Some(child) = children.next()
    {
        return Some(child);
    }
    if handle == incoming.incoming_handle {
        return parent.filter(|&id| view.is_node_effectively_visible(id));
    }
    if handle == incoming.growth_handle {
        return None;
    }
    let siblings = parent.map_or_else(
        || view.branch_children(None).to_vec(),
        |id| view.outline_children(id),
    );
    adjacent(
        siblings
            .into_iter()
            .filter(|&id| {
                view.is_node_effectively_visible(id) && (!split || index.side_of(id) == wing)
            })
            .collect(),
        matches!(dir, Up | Left),
    )
}
