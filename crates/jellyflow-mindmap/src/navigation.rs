use crate::{
    MindmapPolicy,
    ordering::{orientation, side_of, splits},
};
use jellyflow::{BranchLayoutMode as Mode, BranchSide, CanvasView, GraphSource, NodeId};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
    let parent = source.node(current)?.branch_parent;
    let (mode, wing) = orientation(source, policy, current).ok()?;
    let adjacent = |ids: Vec<NodeId>, prev: bool| {
        let index = ids.iter().position(|&id| id == current)?;
        ids.get(if prev {
            index.checked_sub(1)?
        } else {
            index + 1
        })
        .copied()
    };
    if mode == Mode::IndentOutline && matches!(dir, Up | Down) {
        return adjacent(
            view.build_outline_projection()
                .into_iter()
                .map(|r| r.node)
                .collect(),
            dir == Up,
        );
    }
    let mut children = view
        .branch_children(Some(current))
        .iter()
        .copied()
        .filter(|&id| view.is_node_effectively_visible(id));
    if mode == Mode::Bilateral && wing.is_none() && matches!(dir, Left | Right) {
        let side = if dir == Left {
            BranchSide::Left
        } else {
            BranchSide::Right
        };
        return children.find(|&id| side_of(source, id) == Some(side));
    }
    let (inward, outward, prev) = match mode {
        Mode::TopDown => (Up, Down, Left),
        Mode::BottomUp => (Down, Up, Left),
        Mode::Left => (Right, Left, Up),
        Mode::Bilateral if wing == Some(BranchSide::Left) => (Right, Left, Up),
        _ => (Left, Right, Up),
    };
    if dir == inward {
        return parent.filter(|&id| view.is_node_effectively_visible(id));
    }
    if dir == outward {
        return children.next();
    }
    let split = splits(source, policy, parent);
    adjacent(
        view.branch_children(parent)
            .iter()
            .copied()
            .filter(|&id| {
                view.is_node_effectively_visible(id)
                    && (!split || side_of(source, id) == side_of(source, current))
            })
            .collect(),
        dir == prev,
    )
}
