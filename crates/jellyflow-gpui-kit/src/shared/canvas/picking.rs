use jellyflow::{
    CanvasPart, DocumentKey, EdgeFacts, EdgeId, GraphCommandTarget, GraphId, GraphRevisions,
    GraphSource, HitDetail, NodeFacts, NodeId, PortFacts, PortId,
};
use rustc_hash::FxHashMap;

use super::FlowCanvas;
use crate::backend::{Pixels, Point};

impl<S: GraphCommandTarget + 'static> FlowCanvas<S> {
    /// The precise part currently hovered by the engine, including label slots and host IDs.
    #[must_use]
    pub fn hovered_part(&self) -> Option<CanvasPart> {
        self.engine.borrow().hovered_part()
    }

    /// Picks a window-local point in the latest published frame. Bounds are canvas-relative.
    #[must_use]
    pub fn pick_detail(&self, pos: Point<Pixels>) -> Option<HitDetail> {
        if !self.viewport_bounds.get().contains(&pos) {
            return None;
        }
        let engine = self.engine.borrow();
        let source = self.pick_source.borrow();
        let hit = engine
            .hit_plan()?
            .pick_detail(engine.view(), &*source, self.local_point(pos));
        (source.frame_rev == Some(hit.frame_rev)).then_some(hit)
    }
}

// An Entity needs an App borrow, which is unavailable to context-free queries. Completed
// hit plans already contain node and wire geometry. Only port lookup needs source facts.
pub(super) struct PickSource {
    document: DocumentKey,
    revisions: Option<GraphRevisions>,
    pub(super) frame_rev: Option<u64>,
    pub(super) mounted: Vec<NodeId>,
    pub(super) titles: FxHashMap<NodeId, super::CardTitle>,
    ports: FxHashMap<PortId, PortFacts<'static>>,
    by_node: FxHashMap<NodeId, Vec<PortId>>,
}

impl PickSource {
    pub(super) fn new(document: DocumentKey) -> Self {
        Self {
            document,
            revisions: None,
            frame_rev: None,
            mounted: Vec::new(),
            titles: FxHashMap::default(),
            ports: FxHashMap::default(),
            by_node: FxHashMap::default(),
        }
    }

    pub(super) fn refresh(
        &mut self,
        source: &impl GraphSource,
        nodes: impl Iterator<Item = NodeId> + Clone,
    ) {
        let revisions = source.revisions();
        let indexed = source.index_capabilities().node_ports;
        let changed = self.document != source.document_key()
            || !matches!((self.revisions, revisions), (Some(old), Some(new))
                if old.topology == new.topology && old.geometry == new.geometry);
        self.revisions = revisions;
        let remounted = !nodes.clone().eq(self.mounted.iter().copied());
        if remounted {
            self.mounted.clear();
            self.mounted.extend(nodes);
        }
        if !(changed || indexed && remounted) {
            return;
        }
        self.document = source.document_key();
        self.ports.clear();
        self.by_node.clear();
        let mut record = |port: PortFacts<'_>| {
            let mut facts = PortFacts::new(port.id, port.node, "", port.direction);
            facts.side = port.side;
            self.ports.insert(port.id, facts);
            self.by_node.entry(port.node).or_default().push(port.id);
        };
        if indexed {
            for &node in &self.mounted {
                source.for_each_node_port(node, &mut record);
            }
        } else {
            source.for_each_port(&mut record);
        }
    }
}

impl GraphSource for PickSource {
    fn index_capabilities(&self) -> jellyflow::GraphIndexCapabilities {
        let mut caps = jellyflow::GraphIndexCapabilities::NONE;
        caps.node_ports = true;
        caps
    }
    fn source_id(&self) -> GraphId {
        self.document.source_id()
    }
    fn instance_id(&self) -> Option<u64> {
        self.document.instance_id()
    }
    fn revisions(&self) -> Option<GraphRevisions> {
        self.revisions
    }
    fn node(&self, _: NodeId) -> Option<NodeFacts<'_>> {
        None
    }
    fn for_each_node(&self, _: &mut dyn FnMut(NodeFacts<'_>)) {}
    fn edge(&self, _: EdgeId) -> Option<EdgeFacts<'_>> {
        None
    }
    fn for_each_edge(&self, _: &mut dyn FnMut(EdgeFacts<'_>)) {}
    fn port(&self, id: PortId) -> Option<PortFacts<'_>> {
        self.ports.get(&id).cloned()
    }
    fn for_each_node_port(&self, node: NodeId, f: &mut dyn FnMut(PortFacts<'_>)) {
        if let Some(ports) = self.by_node.get(&node) {
            for id in ports {
                f(self.ports[id].clone());
            }
        }
    }
}
