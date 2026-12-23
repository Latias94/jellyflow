use jellyflow::{
    ApplyOutcome, CanvasEffects, CanvasEngine, CanvasInput, CanvasPoint, CanvasSize, ChangeBatch,
    ChangeReceipt, EdgeFacts, EdgeId, FramePlan, GraphCommandTarget, GraphId, GraphPolicy,
    GraphRevisions, GraphSource, GraphStore, HitTarget, InputContext, KeySample, LogicalKey,
    ModifiersState, Node, NodeFacts, NodeId, PointerButton, PointerCaptureEffect, PointerSample,
    ResizeHandle, Selection, ViewPoint, ViewSize,
};
use serde::{Serialize, de::DeserializeOwned};
use std::cell::Cell;

pub(super) const VIEWPORT: ViewSize = ViewSize::new(1000.0, 800.0);

pub(super) fn card(id: u64, x: f32, y: f32) -> Node {
    Node::new("card", CanvasPoint::new(x, y), ())
        .with_id(NodeId::from_u64(id))
        .with_fixed_size(CanvasSize::new(80.0, 40.0))
}

pub(super) fn input_context() -> InputContext {
    let mut context = InputContext::default();
    context.has_keyboard_focus = true;
    context
}

pub(super) fn pointer_at(pos: ViewPoint, viewport: ViewSize) -> PointerSample {
    PointerSample::new(
        pos,
        PointerButton::Left,
        ModifiersState::default(),
        viewport,
        0.0,
        1,
    )
}

pub(super) fn pointer(pos: ViewPoint) -> PointerSample {
    pointer_at(pos, VIEWPORT)
}

pub(super) fn press(
    engine: &mut CanvasEngine,
    target: &mut impl GraphCommandTarget,
    pos: ViewPoint,
) -> CanvasEffects {
    engine.dispatch(
        target,
        CanvasInput::PointerDown(pointer(pos)),
        input_context(),
    )
}

pub(super) fn start_drag(
    engine: &mut CanvasEngine,
    target: &mut impl GraphCommandTarget,
    pos: ViewPoint,
) {
    assert_eq!(
        press(engine, target, pos).capture,
        PointerCaptureEffect::Capture(PointerButton::Left)
    );
}

pub(super) fn drag_move(
    engine: &mut CanvasEngine,
    target: &mut impl GraphCommandTarget,
    pos: ViewPoint,
) {
    assert!(
        engine
            .dispatch(
                target,
                CanvasInput::PointerMove(pointer(pos)),
                input_context()
            )
            .redraw
    );
}

pub(super) fn release(
    engine: &mut CanvasEngine,
    target: &mut impl GraphCommandTarget,
    pos: ViewPoint,
) -> CanvasEffects {
    engine.dispatch(
        target,
        CanvasInput::PointerUp(pointer(pos)),
        input_context(),
    )
}

pub(super) fn key(
    engine: &mut CanvasEngine,
    target: &mut impl GraphCommandTarget,
    logical: LogicalKey,
    modifiers: ModifiersState,
) -> CanvasEffects {
    engine.dispatch(
        target,
        CanvasInput::Key(KeySample::new(logical, modifiers)),
        input_context(),
    )
}

pub(super) fn tick(
    engine: &mut CanvasEngine,
    target: &mut impl GraphCommandTarget,
    dt_secs: f32,
) -> CanvasEffects {
    engine.dispatch(target, CanvasInput::Tick { dt_secs }, input_context())
}

pub(super) fn frame(
    engine: &mut CanvasEngine,
    source: &impl GraphSource,
    viewport_size: ViewSize,
) -> FramePlan {
    let mount = engine.begin_frame(source, viewport_size);
    engine.finish_frame(source, mount, [])
}

pub(super) fn resize_handle_pos(
    engine: &mut CanvasEngine,
    source: &impl GraphSource,
    node: NodeId,
    handle: ResizeHandle,
) -> ViewPoint {
    let mut scene = engine.profile().scene;
    scene.resize_handle_style = jellyflow::ResizeHandleStyle::EightHandles;
    engine.set_scene_settings(scene);
    let plan = frame(engine, source, VIEWPORT);
    let item = plan
        .resize_handles()
        .iter()
        .find(|item| item.node == node && item.handle == handle)
        .expect("selected node has a resize handle");
    assert_eq!(
        plan.hit_plan.pick(engine.view(), source, item.screen_pos),
        HitTarget::Resize(node, handle)
    );
    item.screen_pos
}

pub(super) fn select_nodes(
    engine: &mut CanvasEngine,
    source: &impl GraphSource,
    nodes: impl IntoIterator<Item = NodeId>,
) {
    let mut selection = Selection::default();
    selection.nodes.extend(nodes);
    engine.set_selection(source, selection);
}

pub(super) fn applied(outcome: ApplyOutcome) -> ChangeReceipt {
    let ApplyOutcome::Applied(receipt) = outcome else {
        panic!("expected an applied command, got {outcome:?}");
    };
    receipt
}

pub(super) struct ObservedSource<'a, S> {
    source: &'a S,
    pub(super) topology_reads: Cell<usize>,
    pub(super) edge_scans: Cell<usize>,
    pub(super) edge_reads: Cell<usize>,
}

impl<'a, S> ObservedSource<'a, S> {
    pub(super) fn new(source: &'a S) -> Self {
        Self {
            source,
            topology_reads: Cell::new(0),
            edge_scans: Cell::new(0),
            edge_reads: Cell::new(0),
        }
    }

    fn count_read(&self) {
        self.topology_reads.set(self.topology_reads.get() + 1);
    }
}

impl<S: GraphSource> GraphSource for ObservedSource<'_, S> {
    fn instance_id(&self) -> Option<u64> {
        self.source.instance_id()
    }

    fn source_id(&self) -> GraphId {
        self.source.source_id()
    }

    fn revisions(&self) -> Option<GraphRevisions> {
        self.source.revisions()
    }

    fn node(&self, id: NodeId) -> Option<NodeFacts<'_>> {
        self.count_read();
        self.source.node(id)
    }

    fn for_each_node(&self, f: &mut dyn FnMut(NodeFacts<'_>)) {
        self.count_read();
        self.source.for_each_node(f);
    }

    fn edge(&self, id: EdgeId) -> Option<EdgeFacts<'_>> {
        self.count_read();
        self.edge_reads.set(self.edge_reads.get() + 1);
        self.source.edge(id)
    }

    fn for_each_edge(&self, f: &mut dyn FnMut(EdgeFacts<'_>)) {
        self.count_read();
        self.edge_scans.set(self.edge_scans.get() + 1);
        self.source.for_each_edge(f);
    }
}

pub(super) struct RecordingTarget {
    pub(super) edge_scans: Cell<usize>,
    pub(super) store: GraphStore,
    pub(super) last_batch: Option<ChangeBatch>,
    versioned: bool,
}

impl RecordingTarget {
    pub(super) fn new(store: GraphStore) -> Self {
        Self {
            store,
            last_batch: None,
            edge_scans: Cell::new(0),
            versioned: true,
        }
    }

    pub(super) fn without_revisions(mut self) -> Self {
        self.versioned = false;
        self
    }
}

impl GraphSource for RecordingTarget {
    fn instance_id(&self) -> Option<u64> {
        self.store.instance_id()
    }

    fn source_id(&self) -> GraphId {
        self.store.source_id()
    }

    fn revisions(&self) -> Option<GraphRevisions> {
        self.versioned.then_some(self.store.revisions())
    }

    fn policy(&self) -> GraphPolicy {
        self.store.policy()
    }

    fn node(&self, id: NodeId) -> Option<NodeFacts<'_>> {
        self.store.node(id)
    }

    fn for_each_node(&self, f: &mut dyn FnMut(NodeFacts<'_>)) {
        self.store.for_each_node(f);
    }

    fn edge(&self, id: EdgeId) -> Option<EdgeFacts<'_>> {
        self.store.edge(id)
    }

    fn for_each_edge(&self, f: &mut dyn FnMut(EdgeFacts<'_>)) {
        self.edge_scans.set(self.edge_scans.get() + 1);
        self.store.for_each_edge(f);
    }
}

impl GraphCommandTarget for RecordingTarget {
    fn apply_change_batch(&mut self, batch: &ChangeBatch) -> ApplyOutcome {
        if let Err(error) = batch.validate(self) {
            return ApplyOutcome::Rejected(error);
        }
        let transported = json_roundtrip(batch);
        assert_eq!(&transported, batch);
        let outcome = self.store.apply_change_batch(&transported);
        self.last_batch = Some(transported);
        outcome
    }
}

pub(super) fn json_roundtrip<T: Serialize + DeserializeOwned>(value: &T) -> T {
    serde_json::from_str(&serde_json::to_string(value).unwrap()).unwrap()
}
