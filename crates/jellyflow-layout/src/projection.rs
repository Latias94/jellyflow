use std::collections::{BTreeMap, BTreeSet, VecDeque};

use jellyflow::{
    CanvasPoint, CanvasRect, CanvasSize, EdgeId, GraphSource, NodeId, model::normalized_origin,
};

use crate::{
    LayoutDirection, LayoutEdgeRoute, LayoutError, LayoutNodePosition, LayoutOptions, LayoutResult,
    LayoutSpacing,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CoordinateFrame {
    NormalizeToMargin,
    PreserveCanvasCoordinates,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct PreparedNode {
    pub id: NodeId,
    pub size: CanvasSize,
    pub origin: (f32, f32),
    pub current_center: CanvasPoint,
    pub pinned: bool,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct PreparedEdge {
    pub id: EdgeId,
    pub source: NodeId,
    pub target: NodeId,
}

pub(crate) struct PreparedInput {
    pub direction: LayoutDirection,
    pub spacing: LayoutSpacing,
    pub margin: CanvasSize,
    pub nodes: Vec<PreparedNode>,
    pub edges: Vec<PreparedEdge>,
    pub outgoing: BTreeMap<NodeId, Vec<NodeId>>,
}

impl PreparedInput {
    pub fn has_pinned_nodes(&self) -> bool {
        self.nodes.iter().any(|n| n.pinned)
    }
}

pub(crate) struct Placements {
    pub nodes: BTreeMap<NodeId, CanvasPoint>,
    pub edge_routes: Vec<LayoutEdgeRoute>,
    pub frame: CoordinateFrame,
}

pub(crate) struct PreparedRun {
    pub input: PreparedInput,
}

impl PreparedRun {
    pub fn prepare<S: GraphSource + ?Sized>(
        source: &S,
        options: &LayoutOptions,
    ) -> Result<Self, LayoutError> {
        if !options.default_node_size.is_positive_finite() {
            return Err(LayoutError::InvalidOptions(
                "default_node_size must be positive finite",
            ));
        }
        if !options.margin.is_finite() || options.margin.width < 0.0 || options.margin.height < 0.0
        {
            return Err(LayoutError::InvalidOptions(
                "margin must be non-negative finite",
            ));
        }
        if !options.spacing.nodesep.is_finite()
            || !options.spacing.ranksep.is_finite()
            || !options.spacing.edgesep.is_finite()
            || options.spacing.nodesep < 0.0
            || options.spacing.ranksep < 0.0
            || options.spacing.edgesep < 0.0
        {
            return Err(LayoutError::InvalidOptions(
                "spacing must be non-negative finite",
            ));
        }

        let mut nodes = Vec::new();
        let mut visible = BTreeSet::new();
        let mut error = None;

        source.for_each_node(&mut |node| {
            if error.is_some() || node.hidden {
                return;
            }
            if let Some(scope) = &options.scope {
                if !scope.contains(&node.id) {
                    return;
                }
            } else if node.group {
                // Skip decorative/backdrop group frames during whole-graph auto-layout unless
                // explicitly requested via `options.scope`.
                return;
            }
            // Match CanvasView precedence: explicit authored node.size wins, else measured size,
            // else default_node_size.
            let size = node
                .size
                .filter(|s| s.is_positive_finite())
                .or_else(|| {
                    options
                        .node_sizes
                        .get(&node.id)
                        .copied()
                        .filter(|s| s.is_positive_finite())
                })
                .unwrap_or(options.default_node_size);
            let origin = normalized_origin(node.origin);
            let Some(current_center) = checked_point(
                f64::from(node.pos.x) + f64::from(size.width) * (0.5 - f64::from(origin.0)),
                f64::from(node.pos.y) + f64::from(size.height) * (0.5 - f64::from(origin.1)),
            ) else {
                error = Some(LayoutError::InvalidNodeGeometry(node.id));
                return;
            };
            visible.insert(node.id);
            nodes.push(PreparedNode {
                id: node.id,
                size,
                origin,
                current_center,
                pinned: options.pinned_nodes.contains(&node.id),
            });
        });
        if let Some(err) = error {
            return Err(err);
        }

        let mut outgoing: BTreeMap<NodeId, Vec<NodeId>> = BTreeMap::new();
        let mut edges = Vec::new();
        source.for_each_edge(&mut |edge| {
            if edge.hidden {
                return;
            }
            let (Some(src), Some(dst)) = (source.port(edge.from), source.port(edge.to)) else {
                return;
            };
            if !visible.contains(&src.node) || !visible.contains(&dst.node) {
                return;
            }
            outgoing.entry(src.node).or_default().push(dst.node);
            edges.push(PreparedEdge {
                id: edge.id,
                source: src.node,
                target: dst.node,
            });
        });
        for children in outgoing.values_mut() {
            children.sort();
            children.dedup();
        }

        Ok(Self {
            input: PreparedInput {
                direction: options.direction,
                spacing: options.spacing,
                margin: options.margin,
                nodes,
                edges,
                outgoing,
            },
        })
    }

    pub fn finish(self, placements: Placements) -> Result<LayoutResult, LayoutError> {
        let mut nodes_out = Vec::with_capacity(self.input.nodes.len());
        let mut bounds: Option<CanvasRect> = None;

        for node in &self.input.nodes {
            let center = placements
                .nodes
                .get(&node.id)
                .copied()
                .ok_or(LayoutError::MissingNodePosition(node.id))?;
            if !center.is_finite() {
                return Err(LayoutError::InvalidNodeGeometry(node.id));
            }
            let pos = checked_point(
                f64::from(center.x) - f64::from(node.size.width) * (0.5 - f64::from(node.origin.0)),
                f64::from(center.y)
                    - f64::from(node.size.height) * (0.5 - f64::from(node.origin.1)),
            )
            .ok_or(LayoutError::InvalidNodeGeometry(node.id))?;
            let rect = CanvasRect::new(
                checked_point(
                    f64::from(center.x) - f64::from(node.size.width) * 0.5,
                    f64::from(center.y) - f64::from(node.size.height) * 0.5,
                )
                .ok_or(LayoutError::InvalidNodeGeometry(node.id))?,
                node.size,
            );
            bounds = Some(match bounds {
                Some(acc) => acc.union(rect).ok_or(LayoutError::InvalidBounds)?,
                None => rect,
            });
            nodes_out.push(LayoutNodePosition {
                node: node.id,
                pos,
                center,
                size: node.size,
            });
        }

        let shift = match (placements.frame, bounds) {
            (CoordinateFrame::NormalizeToMargin, Some(b)) => checked_point(
                f64::from(self.input.margin.width) - f64::from(b.origin.x),
                f64::from(self.input.margin.height) - f64::from(b.origin.y),
            )
            .ok_or(LayoutError::InvalidBounds)?,
            _ => CanvasPoint::default(),
        };

        let mut edge_routes = placements.edge_routes;
        if shift.x != 0.0 || shift.y != 0.0 {
            for item in &mut nodes_out {
                item.pos = checked_point(
                    f64::from(item.pos.x) + f64::from(shift.x),
                    f64::from(item.pos.y) + f64::from(shift.y),
                )
                .ok_or(LayoutError::InvalidBounds)?;
                item.center = checked_point(
                    f64::from(item.center.x) + f64::from(shift.x),
                    f64::from(item.center.y) + f64::from(shift.y),
                )
                .ok_or(LayoutError::InvalidBounds)?;
            }
            for route in &mut edge_routes {
                for p in &mut route.points {
                    *p = checked_point(
                        f64::from(p.x) + f64::from(shift.x),
                        f64::from(p.y) + f64::from(shift.y),
                    )
                    .ok_or(LayoutError::InvalidBounds)?;
                }
            }
            if let Some(b) = bounds.as_mut() {
                b.origin = checked_point(
                    f64::from(b.origin.x) + f64::from(shift.x),
                    f64::from(b.origin.y) + f64::from(shift.y),
                )
                .ok_or(LayoutError::InvalidBounds)?;
                if !b.is_positive_finite() {
                    return Err(LayoutError::InvalidBounds);
                }
            }
        }

        Ok(LayoutResult {
            nodes: nodes_out,
            edge_routes,
            bounds,
        })
    }
}

#[derive(Debug, Clone)]
pub(crate) struct SpanningForestComponent {
    pub root: NodeId,
    pub children: BTreeMap<NodeId, Vec<NodeId>>,
    pub depth: BTreeMap<NodeId, usize>,
}

pub(crate) fn build_spanning_forest(input: &PreparedInput) -> Vec<SpanningForestComponent> {
    let visible_nodes: BTreeSet<NodeId> = input.nodes.iter().map(|n| n.id).collect();
    let mut incoming: BTreeMap<NodeId, usize> = visible_nodes.iter().map(|&n| (n, 0)).collect();
    for (src, children) in &input.outgoing {
        if !visible_nodes.contains(src) {
            continue;
        }
        for child in children {
            if child == src {
                continue;
            }
            if let Some(count) = incoming.get_mut(child) {
                *count = count.saturating_add(1);
            }
        }
    }

    let mut roots: Vec<NodeId> = visible_nodes
        .iter()
        .copied()
        .filter(|n| incoming.get(n).copied() == Some(0))
        .collect();
    let root_set: BTreeSet<NodeId> = roots.iter().copied().collect();
    roots.extend(
        visible_nodes
            .iter()
            .copied()
            .filter(|n| !root_set.contains(n)),
    );

    let mut visited = BTreeSet::new();
    let mut components = Vec::new();
    for root in roots {
        if !visited.insert(root) {
            continue;
        }
        let mut children: BTreeMap<NodeId, Vec<NodeId>> = BTreeMap::new();
        let mut depth: BTreeMap<NodeId, usize> = BTreeMap::from([(root, 0)]);
        let mut queue = VecDeque::from([root]);
        while let Some(node) = queue.pop_front() {
            let next_depth = depth.get(&node).copied().unwrap_or(0) + 1;
            if let Some(neighbors) = input.outgoing.get(&node) {
                for &child in neighbors {
                    if visible_nodes.contains(&child) && visited.insert(child) {
                        children.entry(node).or_default().push(child);
                        depth.insert(child, next_depth);
                        queue.push_back(child);
                    }
                }
            }
        }
        components.push(SpanningForestComponent {
            root,
            children,
            depth,
        });
    }
    components
}

pub(crate) fn placements_from_centers(
    centers: BTreeMap<NodeId, CanvasPoint>,
    edges: &[PreparedEdge],
    frame: CoordinateFrame,
) -> Result<Placements, LayoutError> {
    let edge_routes = edges
        .iter()
        .map(|edge| {
            let source = centers
                .get(&edge.source)
                .copied()
                .ok_or(LayoutError::MissingNodePosition(edge.source))?;
            let target = centers
                .get(&edge.target)
                .copied()
                .ok_or(LayoutError::MissingNodePosition(edge.target))?;
            Ok(LayoutEdgeRoute {
                edge: edge.id,
                points: vec![source, target],
            })
        })
        .collect::<Result<Vec<_>, LayoutError>>()?;
    Ok(Placements {
        nodes: centers,
        edge_routes,
        frame,
    })
}

pub(crate) fn checked_f32(v: f64) -> Option<f32> {
    (v.is_finite() && v >= f64::from(f32::MIN) && v <= f64::from(f32::MAX)).then_some(v as f32)
}

pub(crate) fn checked_point(x: f64, y: f64) -> Option<CanvasPoint> {
    Some(CanvasPoint::new(checked_f32(x)?, checked_f32(y)?))
}
