use std::collections::BTreeMap;

use dugong::graphlib::{Graph as DugongGraph, GraphOptions};
use dugong::{EdgeLabel, GraphLabel, NodeLabel, RankDir};
use jellyflow::{CanvasPoint, EdgeId, NodeId};

use crate::projection::{CoordinateFrame, Placements, PreparedInput, checked_f32};
use crate::{LayoutDirection, LayoutEdgeRoute, LayoutError};

pub(crate) fn run(input: &PreparedInput) -> Result<Placements, LayoutError> {
    let mut projected = DugongGraph::with_capacity(
        GraphOptions {
            multigraph: true,
            ..GraphOptions::default()
        },
        input.nodes.len(),
        input.edges.len(),
    );
    projected.set_graph(GraphLabel {
        rankdir: match input.direction {
            LayoutDirection::TopToBottom => RankDir::TB,
            LayoutDirection::BottomToTop => RankDir::BT,
            LayoutDirection::LeftToRight => RankDir::LR,
            LayoutDirection::RightToLeft => RankDir::RL,
        },
        nodesep: f64::from(input.spacing.nodesep),
        ranksep: f64::from(input.spacing.ranksep),
        edgesep: f64::from(input.spacing.edgesep),
        marginx: 0.0,
        marginy: 0.0,
        ..GraphLabel::default()
    });

    let mut node_keys: BTreeMap<NodeId, String> = BTreeMap::new();
    for node in &input.nodes {
        let key = node.id.0.to_string();
        projected.set_node(
            key.clone(),
            NodeLabel {
                width: f64::from(node.size.width),
                height: f64::from(node.size.height),
                ..NodeLabel::default()
            },
        );
        node_keys.insert(node.id, key);
    }

    let mut edge_keys: Vec<(EdgeId, String, String, String)> = Vec::new();
    for edge in &input.edges {
        let (Some(src), Some(dst)) = (node_keys.get(&edge.source), node_keys.get(&edge.target))
        else {
            continue;
        };
        let name = edge.id.0.to_string();
        projected.set_edge_named(
            src.clone(),
            dst.clone(),
            Some(name.clone()),
            Some(EdgeLabel::default()),
        );
        edge_keys.push((edge.id, src.clone(), dst.clone(), name));
    }

    dugong::layout(&mut projected).map_err(|err| LayoutError::AlgorithmFailed(err.to_string()))?;

    let mut nodes = BTreeMap::new();
    for (id, key) in &node_keys {
        let label = projected
            .node(key)
            .ok_or(LayoutError::MissingNodePosition(*id))?;
        let x = label.x.ok_or(LayoutError::MissingNodePosition(*id))?;
        let y = label.y.ok_or(LayoutError::MissingNodePosition(*id))?;
        let center = CanvasPoint::new(
            checked_f32(x).ok_or(LayoutError::InvalidNodeGeometry(*id))?,
            checked_f32(y).ok_or(LayoutError::InvalidNodeGeometry(*id))?,
        );
        nodes.insert(*id, center);
    }

    let mut edge_routes = Vec::new();
    for (id, src, dst, name) in edge_keys {
        let Some(label) = projected.edge(&src, &dst, Some(&name)) else {
            continue;
        };
        let points = label
            .points
            .iter()
            .filter_map(|p| Some(CanvasPoint::new(checked_f32(p.x)?, checked_f32(p.y)?)))
            .collect::<Vec<_>>();
        if points.len() >= 2 {
            edge_routes.push(LayoutEdgeRoute { edge: id, points });
        }
    }

    Ok(Placements {
        nodes,
        edge_routes,
        frame: CoordinateFrame::NormalizeToMargin,
    })
}
