use std::borrow::Borrow;

use rustc_hash::FxHashSet;

use crate::{GraphChange, GraphSource, NodeId};

/// Raises the selected nodes above other document nodes, preserving their relative z-order.
#[must_use]
pub fn bring_nodes_to_front_changes<S: GraphSource + ?Sized>(
    source: &S,
    nodes: impl IntoIterator<Item = impl Borrow<NodeId>>,
) -> Vec<GraphChange> {
    move_z_order(source, nodes, true)
}

/// Lowers the selected nodes below other document nodes, preserving their relative z-order.
#[must_use]
pub fn send_nodes_to_back_changes<S: GraphSource + ?Sized>(
    source: &S,
    nodes: impl IntoIterator<Item = impl Borrow<NodeId>>,
) -> Vec<GraphChange> {
    move_z_order(source, nodes, false)
}

fn move_z_order<S: GraphSource + ?Sized>(
    source: &S,
    nodes: impl IntoIterator<Item = impl Borrow<NodeId>>,
    front: bool,
) -> Vec<GraphChange> {
    let ids: FxHashSet<_> = nodes.into_iter().map(|id| *id.borrow()).collect();
    if ids.is_empty() {
        return Vec::new();
    }
    let mut selected = Vec::new();
    let mut others = Vec::new();
    source.for_each_node(&mut |node| {
        let order = (node.z_index, node.id);
        if ids.contains(&node.id) {
            selected.push(order);
        } else {
            others.push(order);
        }
    });
    if selected.is_empty() || others.is_empty() {
        return Vec::new();
    }
    selected.sort_unstable();
    let (first, last) = if front {
        let highest = i64::from(others.iter().map(|(z, _)| *z).max().unwrap());
        if i64::from(selected[0].0) > highest {
            return Vec::new();
        }
        (highest + 1, highest + selected.len() as i64)
    } else {
        let lowest = i64::from(others.iter().map(|(z, _)| *z).min().unwrap());
        if i64::from(selected.last().unwrap().0) < lowest {
            return Vec::new();
        }
        (lowest - selected.len() as i64, lowest - 1)
    };
    let changes: Vec<_> = if i32::try_from(first).is_ok() && i32::try_from(last).is_ok() {
        z_index_changes(selected, first)
    } else {
        others.sort_unstable();
        let (mut order, tail) = if front {
            (others, selected)
        } else {
            (selected, others)
        };
        order.extend(tail);
        let first = -(order.len() as i64 / 2);
        z_index_changes(order, first)
    };
    vec![GraphChange::SetNodesZIndex(changes)]
}

fn z_index_changes(order: Vec<(i32, NodeId)>, first: i64) -> Vec<(NodeId, i32)> {
    order
        .into_iter()
        .zip(first..)
        .filter_map(|((old, node), z)| {
            let z = i32::try_from(z).ok()?;
            (z != old).then_some((node, z))
        })
        .collect()
}
