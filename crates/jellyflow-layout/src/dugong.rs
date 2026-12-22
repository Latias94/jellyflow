use std::collections::BTreeMap;

use dugong::graphlib::{Graph as DugongGraph, GraphOptions};
use dugong::{EdgeLabel, GraphLabel, NodeLabel, RankDir};
use jellyflow::{EdgeId, NodeId};

use crate::projection::{Centers, CoordinateFrame, Placements, Point64, PreparedInput, Route64};
use crate::work::WorkBudget;
use crate::{LayoutDirection, LayoutError};

pub(crate) fn run(input: &PreparedInput, work: &mut WorkBudget) -> Result<Placements, LayoutError> {
    work.charge(input.nodes.len())?;
    work.charge(input.edges.len())?;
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
        if input.compute_edge_routes {
            edge_keys.push((edge.id, src.clone(), dst.clone(), name));
        }
    }

    dugong::layout_controlled(&mut projected, work).map_err(|error| match error {
        dugong::LayoutError::Work(dugong::WorkError::Interrupted) => {
            LayoutError::WorkBudgetExceeded
        }
        _ => LayoutError::AlgorithmFailed(error.to_string()),
    })?;

    let mut nodes = Centers::with_capacity_and_hasher(input.nodes.len(), Default::default());
    for (id, key) in &node_keys {
        let label = projected
            .node(key)
            .ok_or(LayoutError::MissingNodePosition(*id))?;
        let x = label.x.ok_or(LayoutError::MissingNodePosition(*id))?;
        let y = label.y.ok_or(LayoutError::MissingNodePosition(*id))?;
        nodes.insert(*id, Point64::new(x, y));
    }

    let mut placements = Placements::new(nodes, CoordinateFrame::NormalizeToMargin);
    for (id, src, dst, name) in edge_keys {
        let Some(label) = projected.edge(&src, &dst, Some(&name)) else {
            continue;
        };
        if label.points.len() >= 2 {
            let points = label
                .points
                .iter()
                .map(|point| Point64::new(point.x, point.y))
                .collect();
            placements.edge_routes.push(Route64 {
                edge: id,
                points,
                label_center: None,
            });
        }
    }

    Ok(placements)
}
