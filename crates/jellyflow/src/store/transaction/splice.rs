use crate::geometry::CanvasPoint;
use crate::ids::{EdgeId, NodeId};
use crate::model::{Edge, EdgeAnchor, EdgeLabelPlacement, Node, Port, PortCapacity};
use crate::policy::{ConnectionEndpoint, ConnectionRejection};
use crate::store::{GraphSource, GraphStore, GraphTransaction, StoreError};

impl<N: Clone, E: Clone, P: Clone> GraphStore<N, E, P> {
    /// Atomically splices an existing node `node_id` onto `edge_id` (`A -> B` becomes
    /// `A -> node_id -> B`), preserving the original edge's `kind`, `route`, markers, and `data`
    /// in a single undoable transaction. Occupied ports cannot silently evict unrelated edges.
    pub fn splice_node_onto_edge(
        &mut self,
        edge_id: EdgeId,
        node_id: NodeId,
        in_anchor: EdgeAnchor,
        out_anchor: EdgeAnchor,
    ) -> Result<(EdgeId, EdgeId), StoreError> {
        self.transaction(|tx| tx.splice_node_onto_edge(edge_id, node_id, in_anchor, out_anchor))
    }

    /// Atomically adds `node` (with optional `ports`) and splices it onto `edge_id` in a single
    /// undoable transaction (ideal for inserting Reroute knots or Shader nodes directly onto a wire).
    pub fn insert_node_onto_edge(
        &mut self,
        edge_id: EdgeId,
        node: Node<N>,
        ports: impl IntoIterator<Item = Port<P>>,
        in_anchor: EdgeAnchor,
        out_anchor: EdgeAnchor,
    ) -> Result<(NodeId, EdgeId, EdgeId), StoreError> {
        self.transaction(|tx| tx.insert_node_onto_edge(edge_id, node, ports, in_anchor, out_anchor))
    }
}

impl<N: Clone, E: Clone, P: Clone> GraphTransaction<'_, N, E, P> {
    /// Atomically splices existing `node_id` onto `edge_id` inside this transaction.
    ///
    /// On any validation or connection error, all intermediate mutations performed by this call
    /// are rolled back cleanly without disturbing earlier operations in an outer transaction.
    pub fn splice_node_onto_edge(
        &mut self,
        edge_id: EdgeId,
        node_id: NodeId,
        in_anchor: EdgeAnchor,
        out_anchor: EdgeAnchor,
    ) -> Result<(EdgeId, EdgeId), StoreError> {
        self.splice_node_onto_edge_with_replacement(edge_id, node_id, in_anchor, out_anchor, false)
    }

    pub(super) fn splice_node_onto_edge_with_replacement(
        &mut self,
        edge_id: EdgeId,
        node_id: NodeId,
        in_anchor: EdgeAnchor,
        out_anchor: EdgeAnchor,
        allow_replace_existing: bool,
    ) -> Result<(EdgeId, EdgeId), StoreError> {
        if !self.remote && self.store.policy.is_read_only() {
            return Err(StoreError::ReadOnly);
        }
        if !self.remote
            && let Some(facts) = self.store.edge(edge_id)
            && !self.store.policy.edge_deletable(&facts)
        {
            return Err(StoreError::EdgeNotDeletable(edge_id));
        }
        let original = self
            .store
            .graph
            .edges
            .get(&edge_id)
            .cloned()
            .ok_or(StoreError::MissingEdge(edge_id))?;
        let mid_pos = self
            .store
            .graph
            .nodes
            .get(&node_id)
            .ok_or(StoreError::MissingNode(node_id))?
            .pos;
        if original.source == node_id || original.target == node_id {
            return Err(StoreError::ConnectionRejected(
                ConnectionRejection::SelfLoop(node_id),
            ));
        }
        // Both halves must survive the splice, even when replacement of other edges is permitted.
        let first_ports = [original.source_anchor.port_id(), in_anchor.port_id()];
        for port in [out_anchor.port_id(), original.target_anchor.port_id()]
            .into_iter()
            .flatten()
        {
            if first_ports.contains(&Some(port))
                && self
                    .store
                    .graph
                    .ports
                    .get(&port)
                    .is_some_and(|p| p.capacity == PortCapacity::Single)
            {
                return Err(ConnectionRejection::CapacityExceeded(port).into());
            }
        }

        let src_pos = self
            .store
            .graph
            .nodes
            .get(&original.source)
            .map_or(mid_pos, |n| n.pos);
        let dst_pos = self
            .store
            .graph
            .nodes
            .get(&original.target)
            .map_or(mid_pos, |n| n.pos);
        let (wp_first, wp_second) =
            split_waypoints_for_splice(&original.waypoints, src_pos, dst_pos, mid_pos);
        let mut first = original.clone();
        first.id = EdgeId::new();
        first.target = node_id;
        first.target_anchor = in_anchor;
        first.route = first.route.with_center(None);
        first.waypoints = wp_first;

        let mut second = original;
        second.id = EdgeId::new();
        second.source = node_id;
        second.source_anchor = out_anchor;
        second.route = second.route.with_center(None);
        second.waypoints = wp_second;
        second.label = None;
        second.label_placement = EdgeLabelPlacement::Auto;
        second.extra_labels.clear();

        // Validate against the prospective topology. The second half sees the first as well as
        // any permitted replacements, so cycle checks and domain validators see the combined edit.
        let checkpoint = self.ops.len();
        let attempt = (|| -> Result<(EdgeId, EdgeId), StoreError> {
            self.disconnect(edge_id)?;
            let first_id = self.stage_splice_half(first, allow_replace_existing)?;
            let second_id = self.stage_splice_half(second, allow_replace_existing)?;
            Ok((first_id, second_id))
        })();

        if attempt.is_err() {
            self.rollback_to(checkpoint);
        }
        attempt
    }

    fn stage_splice_half(
        &mut self,
        edge: Edge<E>,
        allow_replace_existing: bool,
    ) -> Result<EdgeId, StoreError> {
        let from = ConnectionEndpoint::new(edge.source, edge.source_anchor);
        let to = ConnectionEndpoint::new(edge.target, edge.target_anchor);
        let (actual_from, actual_to, replaced) =
            self.store
                .resolve_connection_mode(from, to, edge.kind, None, self.remote)?;
        if from != actual_from || to != actual_to {
            return Err(ConnectionRejection::IncompatibleDirection.into());
        }
        if !allow_replace_existing && let Some(&existing_edge) = replaced.first() {
            return Err(StoreError::SpliceWouldReplaceEdge { existing_edge });
        }
        let id = edge.id;
        let op = self.store.exec_insert_connection(edge, &replaced)?;
        self.ops.push(op);
        Ok(id)
    }

    /// Atomically inserts `node` with `ports` onto `edge_id` inside this transaction.
    ///
    /// Rolls back both the newly added node/ports and any partial splice on error.
    pub fn insert_node_onto_edge(
        &mut self,
        edge_id: EdgeId,
        node: Node<N>,
        ports: impl IntoIterator<Item = Port<P>>,
        in_anchor: EdgeAnchor,
        out_anchor: EdgeAnchor,
    ) -> Result<(NodeId, EdgeId, EdgeId), StoreError> {
        let checkpoint = self.ops.len();
        let attempt = (|| -> Result<(NodeId, EdgeId, EdgeId), StoreError> {
            let node_id = self.add_node_with_ports(node, ports)?;
            let (e1, e2) = self.splice_node_onto_edge(edge_id, node_id, in_anchor, out_anchor)?;
            Ok((node_id, e1, e2))
        })();
        if attempt.is_err() {
            self.rollback_to(checkpoint);
        }
        attempt
    }
}

fn split_waypoints_for_splice(
    waypoints: &[CanvasPoint],
    src: CanvasPoint,
    dst: CanvasPoint,
    mid: CanvasPoint,
) -> (Vec<CanvasPoint>, Vec<CanvasPoint>) {
    if waypoints.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let mut best_seg = 0_usize;
    let mut best_dist_sq = f64::INFINITY;
    let seg_count = waypoints.len() + 1;
    for seg in 0..seg_count {
        let a = if seg == 0 { src } else { waypoints[seg - 1] };
        let b = if seg == waypoints.len() {
            dst
        } else {
            waypoints[seg]
        };
        let d2 = point_to_segment_dist_sq(mid, a, b);
        if d2 < best_dist_sq {
            best_dist_sq = d2;
            best_seg = seg;
        }
    }
    (
        waypoints[..best_seg].to_vec(),
        waypoints[best_seg..].to_vec(),
    )
}

fn point_to_segment_dist_sq(p: CanvasPoint, a: CanvasPoint, b: CanvasPoint) -> f64 {
    let ax = f64::from(a.x);
    let ay = f64::from(a.y);
    let bx = f64::from(b.x);
    let by = f64::from(b.y);
    let px = f64::from(p.x);
    let py = f64::from(p.y);
    let abx = bx - ax;
    let aby = by - ay;
    let len_sq = abx * abx + aby * aby;
    let t = if len_sq <= f64::EPSILON {
        0.0
    } else {
        (((px - ax) * abx + (py - ay) * aby) / len_sq).clamp(0.0, 1.0)
    };
    let dx = px - (ax + abx * t);
    let dy = py - (ay + aby * t);
    dx * dx + dy * dy
}
