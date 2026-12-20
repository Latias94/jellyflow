use super::*;
use jellyflow::{
    ChangeBatch, ConnectionEndpoint, EdgeEndpoint, EdgeId, GraphTransaction, StoreError,
};

type Document = GraphStore<StudyCard, String, ()>;

pub struct StudyStore(pub(super) Document);

struct EdgeNotes {
    edge: EdgeId,
    source: NodeId,
    notes: Vec<Attachment>,
}

impl EdgeNotes {
    fn capture(graph: &StudyGraph, edge: EdgeId) -> Option<Self> {
        let source = graph.edges.get(&edge)?.source;
        let notes: Vec<_> = graph.nodes[&source]
            .data
            .attachments
            .iter()
            .filter(|note| note.edge == edge)
            .cloned()
            .collect();
        (!notes.is_empty()).then_some(Self {
            edge,
            source,
            notes,
        })
    }

    fn relocate(
        self,
        tx: &mut GraphTransaction<'_, StudyCard, String, ()>,
    ) -> Result<(), StoreError> {
        let Some(edge) = tx.graph().edges.get(&self.edge) else {
            return Ok(());
        };
        let new = edge.source;
        if new == self.source {
            return Ok(());
        }
        // A batch may also remove the former source after reconnecting.
        if tx.graph().nodes.contains_key(&self.source) {
            tx.update_node_data(self.source, |card| {
                card.attachments.retain(|a| a.edge != self.edge)
            })?;
        }
        tx.update_node_data(new, |card| card.attachments.extend(self.notes))
    }
}

impl std::ops::Deref for StudyStore {
    type Target = Document;
    fn deref(&self) -> &Document {
        &self.0
    }
}

impl std::ops::DerefMut for StudyStore {
    fn deref_mut(&mut self) -> &mut Document {
        &mut self.0
    }
}

impl StudyStore {
    pub(crate) fn new(graph: StudyGraph) -> Self {
        Self(GraphStore::new(graph))
    }

    pub(crate) fn with_max_history(self, limit: usize) -> Self {
        Self(self.0.with_max_history(limit))
    }

    pub fn revisions(&self) -> GraphRevisions {
        self.0.revisions()
    }

    pub(super) fn notes(&self, edge: EdgeId, slot: usize) -> impl Iterator<Item = &Attachment> {
        let source = self.graph().edges[&edge].source;
        self.graph().nodes[&source]
            .data
            .attachments
            .iter()
            .filter(move |a| {
                // Wire notes share the primary label's display position.
                a.edge == edge && a.slot.unwrap_or(0) == slot
            })
    }

    pub fn reconnect(
        &mut self,
        edge: EdgeId,
        endpoint: EdgeEndpoint,
        target: ConnectionEndpoint,
    ) -> Result<Vec<EdgeId>, StoreError> {
        let notes = EdgeNotes::capture(self.graph(), edge);
        self.0.transaction(|tx| {
            let replaced = tx.reconnect(edge, endpoint, target)?;
            if let Some(notes) = notes {
                notes.relocate(tx)?;
            }
            Ok(replaced)
        })
    }

    pub fn apply_change_batch(&mut self, batch: &ChangeBatch) -> ApplyOutcome {
        // Resolve each relation once against the entry and final topology, even
        // when a batch reconnects the same endpoint more than once.
        let sources: std::collections::BTreeMap<_, _> = batch
            .changes
            .iter()
            .filter_map(|change| {
                let GraphChange::Reconnect {
                    edge,
                    endpoint: EdgeEndpoint::Source,
                    ..
                } = change
                else {
                    return None;
                };
                Some((*edge, EdgeNotes::capture(self.graph(), *edge)?))
            })
            .collect();
        if sources.is_empty() {
            return self.0.apply_change_batch(batch);
        }
        if let Err(error) = batch.validate(self) {
            return ApplyOutcome::Rejected(error);
        }
        self.0
            .try_transaction_receipt::<StoreError>(|tx| {
                tx.apply_changes(&batch.changes)?;
                for notes in sources.into_values() {
                    notes.relocate(tx)?;
                }
                Ok(())
            })
            .unwrap_or_else(|error| ApplyOutcome::Rejected(error.into()))
    }
}

jellyflow::delegate_graph_source!(impl for StudyStore => |this| &this.0;);
jellyflow::delegate_graph_command_target!(
    impl for StudyStore => |this| &mut this.0;
    overrides {
        fn apply_change_batch(&mut self, batch: &ChangeBatch) -> ApplyOutcome {
            StudyStore::apply_change_batch(self, batch)
        }
    }
);
