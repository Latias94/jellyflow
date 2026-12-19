//! Sparse node overlay for speculative edits. No payload or edge copies.
use crate::{MindmapError, PendingNodeSpec};
use jellyflow::{
    CanvasPoint, EdgeFacts, EdgeId, GraphId, GraphIndexCapabilities, GraphRevisions, GraphSource,
    NodeFacts, NodeId, StoreError,
};
use rustc_hash::{FxHashMap, FxHashSet};
use std::collections::BTreeSet;

pub(crate) struct Draft<'a> {
    base: &'a dyn GraphSource,
    edits: FxHashMap<NodeId, NodeFacts<'a>>,
    deleted: FxHashSet<NodeId>,
    // Only parents whose membership or ordering changed need new child indexes.
    lists: FxHashMap<Option<NodeId>, BTreeSet<(i64, NodeId)>>,
    added: Vec<NodeId>,
}
impl<'a> Draft<'a> {
    pub fn new(base: &'a dyn GraphSource) -> Self {
        Self {
            base,
            edits: Default::default(),
            deleted: Default::default(),
            lists: Default::default(),
            added: vec![],
        }
    }
    fn list(&mut self, parent: Option<NodeId>) -> &mut BTreeSet<(i64, NodeId)> {
        self.lists.entry(parent).or_insert_with(|| {
            let mut list = BTreeSet::new();
            self.base.for_each_branch_child(parent, &mut |id| {
                if let Some(n) = self.base.node(id) {
                    list.insert((n.sibling_order, id));
                }
            });
            list
        })
    }
    pub fn edit(&mut self, id: NodeId) -> Result<&mut NodeFacts<'a>, MindmapError> {
        if self.deleted.contains(&id) {
            return Err(StoreError::MissingNode(id).into());
        }
        Ok(match self.edits.entry(id) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(e) => {
                e.insert(self.base.node(id).ok_or(StoreError::MissingNode(id))?)
            }
        })
    }
    pub fn place(
        &mut self,
        id: NodeId,
        parent: Option<NodeId>,
        order: i64,
    ) -> Result<(), MindmapError> {
        let n = self.edit(id)?;
        let old = (n.branch_parent, n.sibling_order);
        n.branch_parent = parent;
        n.sibling_order = order;
        // New cards have no old membership. Avoid enumerating unrelated document roots.
        if !self.added.contains(&id) || old.0.is_some() {
            self.list(old.0).remove(&(old.1, id));
        }
        self.list(parent).insert((order, id));
        Ok(())
    }
    pub fn add(&mut self, spec: PendingNodeSpec, pos: CanvasPoint) -> Result<(), MindmapError> {
        let id = spec.id;
        if self.node(id).is_some() {
            return Err(StoreError::DuplicateNode(id).into());
        }
        if !spec.sizing.is_valid()
            || !spec.size_hint.is_positive_finite()
            || !pos.is_finite()
            || ![spec.origin.0, spec.origin.1]
                .into_iter()
                .all(|v| (0.0..=1.0).contains(&v))
        {
            return Err(StoreError::InvalidGeometry.into());
        }
        if let Some(c) = spec.container
            && self.node(c).is_none()
        {
            return Err(StoreError::MissingNode(c).into());
        }
        let mut n = NodeFacts::new(id, "", pos);
        n.sizing = spec.sizing;
        n.origin = spec.origin;
        n.container = spec.container;
        self.added.push(id);
        self.edits.insert(id, n);
        Ok(())
    }
    pub fn remove(&mut self, id: NodeId) -> Result<(), MindmapError> {
        let n = self.edit(id)?;
        let (parent, order) = (n.branch_parent, n.sibling_order);
        self.list(parent).remove(&(order, id));
        self.deleted.insert(id);
        Ok(())
    }
}
impl GraphSource for Draft<'_> {
    fn source_id(&self) -> GraphId {
        self.base.source_id()
    }
    fn revisions(&self) -> Option<GraphRevisions> {
        None
    }
    fn index_capabilities(&self) -> GraphIndexCapabilities {
        let mut indexes = self.base.index_capabilities();
        indexes.container_children = false;
        indexes
    }
    fn node(&self, id: NodeId) -> Option<NodeFacts<'_>> {
        if self.deleted.contains(&id) {
            return None;
        }
        self.edits.get(&id).cloned().or_else(|| self.base.node(id))
    }
    fn for_each_node(&self, f: &mut dyn FnMut(NodeFacts<'_>)) {
        self.base.for_each_node(&mut |n| {
            if !self.deleted.contains(&n.id) {
                f(self.edits.get(&n.id).cloned().unwrap_or(n));
            }
        });
        for &id in &self.added {
            if let Some(n) = self.node(id) {
                f(n);
            }
        }
    }
    fn for_each_branch_child(&self, p: Option<NodeId>, f: &mut dyn FnMut(NodeId)) {
        if let Some(list) = self.lists.get(&p) {
            for &(_, id) in list {
                f(id);
            }
        } else {
            self.base.for_each_branch_child(p, f);
        }
    }
    fn edge(&self, id: EdgeId) -> Option<EdgeFacts<'_>> {
        self.base
            .edge(id)
            .filter(|e| !self.deleted.contains(&e.source) && !self.deleted.contains(&e.target))
    }
    fn for_each_edge(&self, f: &mut dyn FnMut(EdgeFacts<'_>)) {
        self.base.for_each_edge(&mut |e| {
            if !self.deleted.contains(&e.source) && !self.deleted.contains(&e.target) {
                f(e);
            }
        });
    }
    fn for_each_node_edge(&self, id: NodeId, f: &mut dyn FnMut(EdgeId)) {
        self.base.for_each_node_edge(id, f);
    }
}
