use jellyflow::{
    CanvasPoint, EdgeId, GraphChange, GraphPolicy, GraphSource, GraphStore, NodeId, PortId,
};

/// Minimal, strongly typed data-source trait implemented by [`GraphStore`] (uncontrolled
/// mode) OR directly by any external application domain model (controlled mode).
pub trait CanvasDataSource: GraphSource {
    fn policy(&self) -> GraphPolicy;

    /// Optional custom domain connection validator (evaluated AFTER structural policy and cycle
    /// checks). Return `Ok(())` to allow or `Err(reason)` to reject.
    fn validate_custom_connection(&self, _from: PortId, _to: PortId) -> Result<(), String> {
        Ok(())
    }

    fn apply_changes(&mut self, changes: &[GraphChange]);

    fn undo(&mut self) -> bool {
        false
    }

    fn redo(&mut self) -> bool {
        false
    }

    /// Optional hook for `Cmd/Ctrl+C` subgraph copy.
    fn copy_selection(&mut self, _nodes: &[NodeId]) -> bool {
        false
    }

    /// Optional hook for `Cmd/Ctrl+V` subgraph paste, returning `(new_nodes, new_edges)`.
    fn paste_clipboard(&mut self, _offset: CanvasPoint) -> Option<(Vec<NodeId>, Vec<EdgeId>)> {
        None
    }

    /// Optional hook for `Cmd/Ctrl+D` subgraph duplication, returning `(new_nodes, new_edges)`.
    fn duplicate_selection(
        &mut self,
        _nodes: &[NodeId],
        _offset: CanvasPoint,
    ) -> Option<(Vec<NodeId>, Vec<EdgeId>)> {
        None
    }
}

impl<N: Clone, E: Clone + Default, P: Clone> CanvasDataSource for GraphStore<N, E, P> {
    fn policy(&self) -> GraphPolicy {
        GraphStore::policy(self)
    }

    fn validate_custom_connection(&self, from: PortId, to: PortId) -> Result<(), String> {
        GraphStore::validate_custom_connection(self, from, to)
    }

    fn apply_changes(&mut self, changes: &[GraphChange]) {
        let _ = GraphStore::apply_changes(self, changes);
    }

    fn undo(&mut self) -> bool {
        GraphStore::undo(self)
    }

    fn redo(&mut self) -> bool {
        GraphStore::redo(self)
    }

    fn copy_selection(&mut self, nodes: &[NodeId]) -> bool {
        GraphStore::copy_to_clipboard(self, nodes.iter().copied())
    }

    fn paste_clipboard(&mut self, offset: CanvasPoint) -> Option<(Vec<NodeId>, Vec<EdgeId>)> {
        GraphStore::paste_from_clipboard(self, offset).ok()
    }

    fn duplicate_selection(
        &mut self,
        nodes: &[NodeId],
        offset: CanvasPoint,
    ) -> Option<(Vec<NodeId>, Vec<EdgeId>)> {
        GraphStore::duplicate_nodes(self, nodes.iter().copied(), offset).ok()
    }
}
