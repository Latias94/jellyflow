use crate::ids::{EdgeId, NodeId};
use crate::model::EdgeKind;
use crate::policy::ConnectionEndpoint;
use crate::store::{GraphSource, GraphStore, GraphTransaction, StoreError};

impl<N: Clone, E: Clone, P: Clone> GraphStore<N, E, P> {
    /// Atomically removes `node_id` and bridges its compatible incoming and outgoing
    /// [`EdgeKind::Flow`] / [`EdgeKind::Structural`] edges of matching kind in a single undoable
    /// transaction (the inverse of [`Self::splice_node_onto_edge`] for flow and structural wires,
    /// matching Blender/Houdini `Ctrl+X` Dissolve).
    ///
    /// [`EdgeKind::Reference`] cross-links and self-loops are intentionally removed with `node_id`
    /// rather than bridged across unrelated concepts. Any branch children and container members
    /// owned by `node_id` are promoted cleanly to `node_id`'s parent/container before deletion.
    /// Returns the newly created bridge edge IDs.
    pub fn dissolve_node(&mut self, node_id: NodeId) -> Result<Vec<EdgeId>, StoreError> {
        self.transaction(|tx| tx.dissolve_node(node_id))
    }
}

impl<N: Clone, E: Clone, P: Clone> GraphTransaction<'_, N, E, P> {
    /// Atomically removes `node_id`, promotes any branch children and container members to its
    /// parent/container, and bridges compatible incoming [`EdgeKind::Flow`]/[`EdgeKind::Structural`]
    /// edges directly to outgoing edges of matching kind.
    ///
    /// [`EdgeKind::Reference`] cross-links and self-loops are intentionally skipped rather than
    /// bridged. Rolls back cleanly to its checkpoint on any unexpected error.
    pub fn dissolve_node(&mut self, node_id: NodeId) -> Result<Vec<EdgeId>, StoreError> {
        if !self.remote && self.store.policy.is_read_only() {
            return Err(StoreError::ReadOnly);
        }
        let node = self
            .store
            .node(node_id)
            .ok_or(StoreError::MissingNode(node_id))?;
        if !self.remote && !self.store.policy.node_deletable(&node) {
            return Err(StoreError::NotDeletable(node_id));
        }

        let mut incoming = Vec::new();
        let mut outgoing = Vec::new();
        self.store.for_each_node_edge(node_id, &mut |edge_id| {
            let Some(edge) = self.store.graph.edges.get(&edge_id) else {
                return;
            };
            if edge.kind == EdgeKind::Reference || edge.source == edge.target {
                return;
            }
            if edge.target == node_id {
                incoming.push(edge.clone());
            } else {
                outgoing.push(edge.clone());
            }
        });

        let checkpoint = self.ops.len();
        let attempt = (|| -> Result<Vec<EdgeId>, StoreError> {
            // Delete promotes both branch children and container members to surviving ancestors.
            let deleted = self.delete([node_id], std::iter::empty());
            if deleted.removed_nodes.is_empty() {
                return Err(StoreError::NotDeletable(node_id));
            }

            let mut bridged = Vec::new();
            for e_out in &outgoing {
                for e_in in &incoming {
                    if e_in.kind != e_out.kind || e_in.source == e_out.target {
                        continue;
                    }
                    let src_ep = ConnectionEndpoint::new(e_in.source, e_in.source_anchor);
                    let dst_ep = ConnectionEndpoint::new(e_out.target, e_out.target_anchor);
                    let (src, dst) = match self.store.resolve_connection_mode(
                        src_ep,
                        dst_ep,
                        e_in.kind,
                        None,
                        self.remote,
                    ) {
                        Ok((src, dst, replaced)) if replaced.is_empty() => (src, dst),
                        Ok(_) | Err(StoreError::ConnectionRejected(_)) => continue,
                        Err(other) => return Err(other),
                    };
                    let single_pair = incoming.iter().filter(|e| e.kind == e_in.kind).count() == 1
                        && outgoing.iter().filter(|e| e.kind == e_in.kind).count() == 1;
                    let edge = if single_pair {
                        // Keep all incoming style and payload fields, replacing the terminal end.
                        let mut edge = e_in.clone();
                        edge.id = EdgeId::new();
                        edge.source = src.node;
                        edge.source_anchor = src.anchor;
                        edge.target = dst.node;
                        edge.target_anchor = dst.anchor;
                        edge.target_marker = e_out.target_marker;
                        edge.waypoints.extend_from_slice(&e_out.waypoints);
                        edge.extra_labels.extend_from_slice(&e_out.extra_labels);
                        if edge.label.is_none() {
                            edge.label.clone_from(&e_out.label);
                            edge.label_placement = e_out.label_placement;
                        } else if let Some(label) = &e_out.label {
                            edge.extra_labels.push(
                                crate::EdgeLabel::new(label).with_placement(e_out.label_placement),
                            );
                        }
                        edge
                    } else {
                        let mut edge =
                            self.store
                                .new_connection_edge(src, dst, e_in.kind, e_in.data.clone());
                        edge.route = e_in.route;
                        edge
                    };
                    let id = edge.id;
                    self.ops.push(self.store.exec_insert_connection(edge, &[])?);
                    bridged.push(id);
                    break;
                }
            }
            Ok(bridged)
        })();
        if attempt.is_err() {
            self.rollback_to(checkpoint);
        }
        attempt
    }
}
