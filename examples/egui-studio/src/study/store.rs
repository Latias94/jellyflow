use super::*;
use jellyflow::EdgeId;

type Document = GraphStore<StudyCard, StudyEdge, ()>;

pub struct StudyStore(pub(super) Document);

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
        self.graph()
            .edges
            .get(&edge)
            .into_iter()
            .flat_map(|edge| &edge.data.attachments)
            .filter(move |a| {
                // Wire notes share the primary label's display position.
                a.slot.unwrap_or(0) == slot
            })
    }
}

jellyflow::delegate_graph_source!(impl for StudyStore => |this| &this.0;);
jellyflow::delegate_graph_command_target!(impl for StudyStore => |this| &mut this.0;);
