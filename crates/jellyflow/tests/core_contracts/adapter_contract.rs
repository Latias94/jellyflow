use std::cell::Cell;

use jellyflow::PointerButton::{Left, Right};
use jellyflow::PointerCaptureEffect::{Capture, NoChange, Release};
use jellyflow::{
    ApplyOutcome, CanvasEffects, CanvasEngine, CanvasEvent, CanvasInput, CanvasPoint,
    CanvasProfile, CanvasRect, CanvasSize, ChangeBatch, ChangeReceipt, CommitError,
    ConnectionDecision, ConnectionRejection, Edge, EdgeAnchor, EdgeFacts, EdgeId, EdgePathRef,
    EdgeRoute, FramePlan, Graph, GraphChange, GraphCommandTarget, GraphDelta, GraphId,
    GraphRevisions, GraphSource, GraphStore, HitTarget, InputContext, MeasuredPort, MiniMapOptions,
    MiniMapScene, Node, NodeFacts, NodeId, NodeMeasurement, NodeSizing, PathCommand, PointerButton,
    PointerSample, Port, PortDirection, PortFacts, PortId, PortMeasurement, ViewPoint, ViewSize,
    ViewportTransition, build_minimap_scene, fit_viewport,
};

const SIZE: ViewSize = ViewSize::new(512.0, 384.0);
const CARD: CanvasSize = CanvasSize::new(128.0, 96.0);
const SENDER: NodeId = NodeId::from_u128(1);
const RECEIVER: NodeId = NodeId::from_u128(2);
const OUT: PortId = PortId::from_u128(1);
const TAKEN: PortId = PortId::from_u128(2);
const FREE: PortId = PortId::from_u128(3);
const EDGE: EdgeId = EdgeId::from_u128(1);
const START: CanvasPoint = CanvasPoint::new(0.0, 96.0);
const SNAPPED: CanvasPoint = CanvasPoint::new(16.0, 128.0);
const OUT_ANCHOR: CanvasPoint = CanvasPoint::new(128.0, 112.0);
const IN_ANCHOR: CanvasPoint = CanvasPoint::new(780.0, 112.0);
const MOVED_ANCHOR: CanvasPoint = CanvasPoint::new(144.0, 144.0);

type Document = Graph<CanvasPoint, u8, bool>;

// The host owns the card positions in its typed payload and reuses Graph for topology.
struct Workflow {
    document: Document,
    revisions: Option<GraphRevisions>,
    full_resync: bool,
    node_walks: Cell<usize>,
    port_probes: Cell<usize>,
    clipboard: Vec<NodeId>,
}

impl Workflow {
    fn new(document: Document) -> Self {
        Self {
            document,
            revisions: None,
            full_resync: true,
            node_walks: Cell::new(0),
            port_probes: Cell::new(0),
            clipboard: Vec::new(),
        }
    }
}

impl GraphSource for Workflow {
    fn source_id(&self) -> GraphId {
        self.document.id
    }

    fn revisions(&self) -> Option<GraphRevisions> {
        self.revisions
    }

    fn node(&self, id: NodeId) -> Option<NodeFacts<'_>> {
        let mut facts = self.document.node(id)?;
        facts.pos = self.document.nodes[&id].data;
        Some(facts)
    }

    fn for_each_node(&self, visit: &mut dyn FnMut(NodeFacts<'_>)) {
        self.node_walks.set(self.node_walks.get() + 1);
        for id in self.document.nodes.keys() {
            visit(self.node(*id).unwrap());
        }
    }

    fn port(&self, id: PortId) -> Option<PortFacts<'_>> {
        self.document.port(id)
    }

    fn for_each_node_port(&self, id: NodeId, visit: &mut dyn FnMut(PortFacts<'_>)) {
        self.port_probes.set(self.port_probes.get() + 1);
        self.document.for_each_node_port(id, visit);
    }

    fn edge(&self, id: EdgeId) -> Option<EdgeFacts<'_>> {
        self.document.edge(id)
    }

    fn for_each_edge(&self, visit: &mut dyn FnMut(EdgeFacts<'_>)) {
        self.document.for_each_edge(visit);
    }
}

impl GraphCommandTarget for Workflow {
    fn paste_is_insert_only(&self) -> bool {
        true
    }

    fn copy_selection(&mut self, ids: &[NodeId]) -> bool {
        self.clipboard = ids.to_vec();
        !ids.is_empty()
    }

    fn paste_clipboard(&mut self, step: CanvasPoint) -> jellyflow::PasteOutcome {
        if self.clipboard.is_empty() {
            return jellyflow::PasteOutcome::Empty;
        }
        let nodes = self
            .clipboard
            .iter()
            .map(|id| {
                let pos = self.document.nodes[id].data + step;
                self.document.add_node(Node::new("copy", pos, pos))
            })
            .collect();
        self.revisions.as_mut().unwrap().topology += 1;
        jellyflow::PasteOutcome::Inserted {
            nodes,
            edges: vec![],
        }
    }

    fn apply_change_batch(&mut self, batch: &ChangeBatch) -> ApplyOutcome {
        if let Err(error) = batch.validate(self) {
            return ApplyOutcome::Rejected(error);
        }
        let base = self.revisions.unwrap_or_default();
        let mut delta = GraphDelta::default();
        match batch.changes.as_slice() {
            [GraphChange::Delete { nodes, .. }] => {
                for &id in nodes {
                    if self
                        .node(id)
                        .is_some_and(|n| self.policy().node_deletable(&n))
                    {
                        self.document.remove_node(id);
                        delta.removed_nodes.push(id);
                    }
                }
            }
            [GraphChange::MoveNodes(moves)] => {
                for &(node, pos) in moves {
                    self.document.nodes.get_mut(&node).unwrap().data = pos;
                    delta.dirty_nodes.push(node);
                }
                if !self.full_resync
                    && let Some(revisions) = &mut self.revisions
                {
                    revisions.geometry += 1;
                }
            }
            [
                GraphChange::Connect {
                    source,
                    source_anchor: EdgeAnchor::Port(from),
                    target,
                    target_anchor: EdgeAnchor::Port(to),
                    ..
                },
            ] => {
                let edge = self.document.add_edge(Edge::with_anchors(
                    *source,
                    EdgeAnchor::Port(*from),
                    *target,
                    EdgeAnchor::Port(*to),
                    2,
                ));
                delta.added_edges.push(edge);
                if !self.full_resync
                    && let Some(revisions) = &mut self.revisions
                {
                    revisions.topology += 1;
                }
            }
            _ => panic!("unexpected domain changes: {:?}", batch.changes),
        }
        ApplyOutcome::Applied(
            ChangeReceipt::new(
                self.source_id(),
                self.revisions.unwrap_or_default(),
                if self.full_resync {
                    GraphDelta::default()
                } else {
                    delta
                },
            )
            .with_base_revisions(base)
            .with_full_resync(self.full_resync),
        )
    }
}

enum Event {
    Down(PointerButton, ViewPoint),
    Move(ViewPoint),
    Up(PointerButton, ViewPoint),
    Tick,
}
use Event::{Down, Move, Tick, Up};

struct ImmediateCanvas {
    engine: CanvasEngine,
    time: f64,
}

struct Frame {
    plan: FramePlan,
    minimap: MiniMapScene,
    measure_only: Vec<NodeId>,
}

impl ImmediateCanvas {
    fn frame(&mut self, source: &impl GraphSource) -> Frame {
        let mount = self.engine.begin_frame(source, SIZE);
        let measure_only = mount
            .measure_only_nodes
            .iter()
            .map(|card| card.id)
            .collect();
        let measurements: Vec<_> = mount
            .foreground_nodes
            .iter()
            .chain(&mount.measure_only_nodes)
            .map(|card| {
                let mut ports = Vec::new();
                source.for_each_node_port(card.id, &mut |port| {
                    let origin = match port.id {
                        OUT => CanvasPoint::new(120.0, 12.0),
                        TAKEN => CanvasPoint::new(12.0, 12.0),
                        _ => CanvasPoint::new(12.0, 68.0),
                    };
                    ports.push(MeasuredPort {
                        id: port.id,
                        rect_in_node: CanvasRect::new(origin, CanvasSize::new(8.0, 8.0)),
                        side: port.resolved_side(),
                    });
                });
                NodeMeasurement::new(card.id, CARD, PortMeasurement::Measured(ports))
            })
            .collect();
        let plan = self.engine.finish_frame(source, mount, measurements);
        let minimap = build_minimap_scene(
            source,
            self.engine.view(),
            &plan.presentation,
            SIZE,
            plan.minimap_projection.unwrap(),
            MiniMapOptions::default(),
        );
        Frame {
            plan,
            minimap,
            measure_only,
        }
    }

    fn event(&mut self, source: &mut impl GraphCommandTarget, event: Event) -> CanvasEffects {
        self.time += 0.0625;
        let sample =
            |button, pos| PointerSample::new(pos, button, Default::default(), SIZE, self.time, 1);
        let input = match event {
            Down(button, pos) => CanvasInput::PointerDown(sample(button, pos)),
            Move(pos) => {
                CanvasInput::PointerMove(sample(self.engine.captured_button().unwrap_or(Left), pos))
            }
            Up(button, pos) => CanvasInput::PointerUp(sample(button, pos)),
            Tick => CanvasInput::Tick { dt_secs: 0.0625 },
        };
        self.engine.dispatch(source, input, InputContext::default())
    }
}

fn exercise(source: &mut impl GraphCommandTarget) -> ImmediateCanvas {
    let mut profile = CanvasProfile::shader_graph();
    profile.bindings.context_menu = true;
    profile.gestures.grid_snap = Some(CanvasSize::new(16.0, 16.0));
    profile.gestures.alignment_snap_px = None;
    profile.drop.enable_container_drop = false;
    profile.drop.edge_drop_mode = jellyflow::EdgeDropMode::Disabled;
    profile.scene.include_unmeasured_offscreen = true;
    let mut ui = ImmediateCanvas {
        engine: CanvasEngine::new(profile),
        time: 0.0,
    };

    let first = ui.frame(source);
    assert_eq!(first.plan.foreground_nodes[0].id, SENDER);
    assert_eq!(first.measure_only, [RECEIVER]);
    let edge = &first.plan.edge_plan.resting_edges[0];
    assert_eq!(edge.path, EdgePathRef::Cached(EDGE));
    assert_eq!(edge.target_marker_backoff_px, 13.5);
    let path = first.plan.edge_plan.path(edge, ui.engine.view()).unwrap();
    let commands = [
        PathCommand::MoveTo(OUT_ANCHOR),
        PathCommand::LineTo(IN_ANCHOR),
    ];
    assert_eq!(path.commands, commands);
    let project = |point| {
        first
            .plan
            .minimap_projection
            .unwrap()
            .canvas_to_minimap(point)
    };
    let sender_center = CanvasPoint::new(START.x + CARD.width * 0.5, START.y + CARD.height * 0.5);
    let receiver_center = CanvasPoint::new(768.0 + CARD.width * 0.5, 96.0 + CARD.height * 0.5);
    assert_eq!(
        first.minimap.edges,
        [(project(sender_center), project(receiver_center))]
    );
    assert_eq!(source.node(RECEIVER).unwrap().sizing, NodeSizing::auto());

    let bounds = ui.engine.view().content_bounds(source, false).unwrap();
    let target = fit_viewport(bounds, SIZE, 32.0, 0.1, 4.0).unwrap();
    assert_eq!(target.pan, CanvasPoint::new(64.0, 240.0));
    assert_eq!(target.zoom, 0.5);
    let transition = ViewportTransition::millis(125);
    let mut effects = ui.engine.animate_viewport_to(target, transition);
    for more in [true, true, false] {
        assert!(effects.needs_tick);
        effects = ui.event(source, Tick);
        assert!(effects.redraw);
        assert_eq!(effects.needs_tick, more);
        let zoom = ui.frame(source).plan.viewport.zoom;
        assert!(zoom < 1.0 && (zoom > target.zoom) == more);
    }
    assert_eq!(ui.engine.viewport(), target);
    assert!(!ui.engine.needs_tick());
    let idle = ui.event(source, Tick);
    assert!(!idle.needs_tick && !idle.redraw);

    let screen = |point| target.screen_point_for_canvas(point).unwrap();
    let press = screen(CanvasPoint::new(32.0, 128.0));
    let drag = screen(CanvasPoint::new(53.0, 155.0));
    assert_eq!(ui.event(source, Down(Left, press)).capture, Capture(Left));
    ui.event(source, Move(drag));
    for event in [Down(Right, drag), Up(Right, drag)] {
        let ignored = ui.event(source, event);
        assert_eq!(ignored.capture, NoChange);
        assert!(
            !ignored
                .events
                .iter()
                .any(|event| matches!(event, CanvasEvent::ContextMenuRequested(_)))
        );
        assert_eq!(ui.engine.captured_button(), Some(Left));
    }
    let moving = ui.frame(source);
    let cards = &moving.plan.foreground_nodes;
    let card = cards.iter().find(|card| card.id == SENDER).unwrap();
    assert_eq!(card.pos, SNAPPED);
    assert_eq!(card.canonical_pos, START);
    assert_eq!(card.screen_top_left, screen(SNAPPED));
    assert!(card.selected);
    let path = moving
        .plan
        .edge_plan
        .path(&moving.plan.edge_plan.resting_edges[0], ui.engine.view())
        .unwrap();
    let EdgePathRef::Dynamic(_) = &moving.plan.edge_plan.resting_edges[0].path else {
        panic!("the moving edge must use its live path");
    };
    assert_eq!(path.commands[0], PathCommand::MoveTo(MOVED_ANCHOR));
    assert_eq!(source.node(SENDER).unwrap().pos, START);
    let moved = ui.event(source, Up(Left, drag));
    assert_eq!(moved.capture, Release);
    let Some(ApplyOutcome::Applied(_)) = moved.last_apply_outcome().cloned() else {
        panic!(
            "move was not committed: {:?}",
            moved.last_apply_outcome().cloned()
        );
    };
    assert_eq!(source.node(SENDER).unwrap().pos, SNAPPED);
    ui.frame(source);

    let out = screen(MOVED_ANCHOR);
    let duplicate = Some(ConnectionRejection::DuplicateConnection);
    let free_anchor = CanvasPoint::new(780.0, 168.0);
    for (to, anchor, rejection) in [(TAKEN, IN_ANCHOR, duplicate), (FREE, free_anchor, None)] {
        let end = screen(anchor);
        assert_eq!(ui.event(source, Down(Left, out)).capture, Capture(Left));
        ui.event(source, Move(end));
        let preview = ui
            .frame(source)
            .plan
            .presentation
            .connection_preview
            .unwrap();
        let allowed = rejection.is_none();
        let (target, decision) = preview.target.unwrap();
        assert_eq!(target.anchor, EdgeAnchor::Port(to));
        assert_eq!(decision.is_allowed(), allowed);
        if let Some(reason) = rejection {
            assert_eq!(decision, ConnectionDecision::Rejected(reason));
        }
        assert_eq!(preview.cursor_canvas, anchor);
        let path = preview.path.unwrap();
        assert_eq!(path.commands[0], PathCommand::MoveTo(MOVED_ANCHOR));
        assert!(
            matches!(path.commands.last(), Some(PathCommand::CubicTo { to, .. }) if *to == anchor)
        );
        let wire = ui.event(source, Up(Left, end));
        assert_eq!(wire.capture, Release);
        assert!(
            !wire
                .events
                .iter()
                .any(|event| matches!(event, CanvasEvent::WireDropped(_)))
        );
        assert_eq!(
            matches!(
                wire.last_apply_outcome().cloned(),
                Some(ApplyOutcome::Applied(_))
            ),
            allowed
        );
        assert_eq!(source.is_port_connected(FREE), allowed);
    }

    assert_eq!(ui.event(source, Down(Right, out)).capture, Capture(Right));
    let click = ui.event(source, Up(Right, out));
    assert_eq!(click.capture, Release);
    let Some(CanvasEvent::ContextMenuRequested(menu)) = click.events.first() else {
        panic!("context menu missing");
    };
    assert_eq!(menu.target, HitTarget::Port(OUT));
    assert_eq!(menu.canvas_pos, MOVED_ANCHOR);
    assert_eq!(ui.engine.viewport(), target);
    assert_eq!(ui.event(source, Down(Right, out)).capture, Capture(Right));
    for event in [Down(Left, out), Up(Left, out)] {
        assert_eq!(ui.event(source, event).capture, NoChange);
        assert_eq!(ui.engine.captured_button(), Some(Right));
    }
    let pan = ViewPoint::new(out.x + 24.0, out.y + 16.0);
    assert_eq!(ui.event(source, Move(pan)).capture, NoChange);
    assert_eq!(ui.engine.captured_button(), Some(Right));
    let release = ui.event(source, Up(Right, pan));
    assert_eq!(release.capture, Release);
    assert!(
        !release
            .events
            .iter()
            .any(|event| matches!(event, CanvasEvent::ContextMenuRequested(_)))
    );
    assert_eq!(ui.engine.viewport().pan, CanvasPoint::new(112.0, 272.0));
    assert_eq!(ui.engine.captured_button(), None);

    let before = ui.frame(source);
    assert_eq!(before.plan.edge_plan.resting_edges.len(), 2);
    assert!(before.plan.presentation.connection_preview.is_none());
    let frozen = before.plan.minimap_projection.unwrap();
    let first_center = CanvasPoint::new(568.0, 144.0);
    let second_center = CanvasPoint::new(640.0, 192.0);
    let screen_center = ViewPoint::new(256.0, 192.0);
    for (center, down) in [(first_center, true), (second_center, false)] {
        let cursor = frozen.canvas_to_minimap(center);
        let effects = ui.event(
            source,
            if down {
                Down(Left, cursor)
            } else {
                Move(cursor)
            },
        );
        assert!(effects.redraw);
        assert_eq!(ui.engine.captured_button(), Some(Left));
        let during = ui.frame(source);
        assert_eq!(during.plan.minimap_projection, Some(frozen));
        assert_eq!(during.minimap.nodes, before.minimap.nodes);
        assert_eq!(during.minimap.edges, before.minimap.edges);
        assert_ne!(during.minimap.viewport_rect, before.minimap.viewport_rect);
        let actual = during
            .plan
            .viewport
            .canvas_point_at_screen(screen_center)
            .unwrap();
        assert!(actual.distance_to(center) < 1e-3);
    }
    assert_eq!(
        ui.event(source, Up(Left, frozen.canvas_to_minimap(second_center)))
            .capture,
        Release
    );
    assert_ne!(ui.frame(source).plan.minimap_projection, Some(frozen));
    ui
}

#[test]
fn immediate_mode_adapter_runs_on_store_and_controlled_source() {
    let mut graph = Document::new();
    let receiver = CanvasPoint::new(768.0, 96.0);
    graph.add_node(Node::new("sender", START, START).with_id(SENDER));
    graph.add_node(Node::new("receiver", receiver, receiver).with_id(RECEIVER));
    graph.add_port(Port::with_data(SENDER, "out", PortDirection::Out, true).with_id(OUT));
    graph.add_port(Port::with_data(RECEIVER, "taken", PortDirection::In, true).with_id(TAKEN));
    graph.add_port(Port::with_data(RECEIVER, "free", PortDirection::In, true).with_id(FREE));
    graph.add_edge(
        Edge::with_anchors(
            SENDER,
            EdgeAnchor::Port(OUT),
            RECEIVER,
            EdgeAnchor::Port(TAKEN),
            1,
        )
        .with_id(EDGE)
        .with_route(EdgeRoute::Straight),
    );

    let mut controlled = Workflow::new(graph.clone());
    exercise(&mut controlled);
    assert_eq!(controlled.document.nodes[&SENDER].pos, START);
    assert_eq!(controlled.document.nodes[&SENDER].data, SNAPPED);

    let mut store = GraphStore::new(graph);
    let mut ui = exercise(&mut store);
    assert_eq!(store.graph().nodes[&SENDER].data, START);
    assert!(store.undo());
    assert!(!store.is_port_connected(FREE));
    assert!(store.undo() && !store.can_undo());
    let undone = ui.frame(&store);
    assert_eq!(undone.plan.edge_plan.resting_edges.len(), 1);
    assert_eq!(store.graph().nodes[&SENDER].pos, START);
    assert!(store.redo() && store.redo() && !store.can_redo());
    let redone = ui.frame(&store);
    assert_eq!(redone.plan.edge_plan.resting_edges.len(), 2);
    assert_eq!(store.graph().nodes[&SENDER].pos, SNAPPED);
    assert!(store.is_port_connected(FREE));
}

#[test]
fn receipts_sync_precise_geometry_without_a_scan_and_force_full_sync_when_requested() {
    let mut graph = Document::new();
    graph.add_node(Node::new("sender", START, START).with_id(SENDER));
    let mut target = Workflow::new(graph);
    target.revisions = Some(GraphRevisions::default());
    target.full_resync = false;
    let mut engine = CanvasEngine::default();
    engine.sync(&target);
    assert_eq!(target.node_walks.get(), 1);

    for (pos, full_resync, geometry, walks) in [(SNAPPED, false, 1, 1), (START, true, 1, 2)] {
        target.full_resync = full_resync;
        let outcome = engine.command(
            &mut target,
            vec![GraphChange::MoveNodes(vec![(SENDER, pos)])],
        );
        let ApplyOutcome::Applied(receipt) = outcome else {
            panic!("expected an applied move, got {outcome:?}");
        };
        assert_eq!(receipt.full_resync, full_resync);
        assert_eq!(receipt.revisions.geometry, geometry);
        assert_eq!(
            engine.view().node_rect(&target, SENDER).unwrap().origin,
            pos
        );
        engine.sync(&target);
        assert_eq!(target.node_walks.get(), walks);
    }
}

#[test]
fn legacy_clipboard_paste_is_incremental_without_per_node_port_probes() {
    use jellyflow::{KeySample, LogicalKey, ModifiersState, PasteOutcome};
    let mut doc = Document::new();
    for _ in 0..32 {
        doc.add_node(Node::new("source", START, START));
    }
    let mut target = Workflow::new(doc);
    target.revisions = Some(GraphRevisions::default());
    let mut engine = CanvasEngine::default();
    let mut ctx = InputContext::default();
    ctx.has_keyboard_focus = true;
    let key = |ch| {
        CanvasInput::Key(KeySample::new(
            LogicalKey::Char(ch),
            ModifiersState::new(false, false, true, false, true),
        ))
    };
    let paste = |engine: &mut CanvasEngine, target: &mut Workflow| {
        engine.dispatch_with_paste_handler(target, key('v'), ctx, None, false, |_, request| {
            assert!(!request.has_graph_clipboard);
            PasteOutcome::Unhandled
        })
    };
    assert!(!paste(&mut engine, &mut target).consumed);
    engine.dispatch(&mut target, key('a'), ctx);
    engine.dispatch(&mut target, key('c'), ctx);
    let walks = target.node_walks.get();
    let base = target.revisions;
    let effects = paste(&mut engine, &mut target);
    assert!(effects.consumed);
    let Some(ApplyOutcome::Applied(receipt)) = effects.last_apply_outcome().cloned() else {
        panic!()
    };
    assert_eq!(receipt.base_revisions, base);
    assert_eq!(receipt.delta.added_nodes.len(), 32);
    assert_eq!(target.node_walks.get(), walks);
    assert_eq!(target.port_probes.get(), 0);
}

#[test]
fn cut_rejects_atomically_when_any_node_is_not_deletable_without_touching_clipboard() {
    let mut doc = Document::new();
    let first = doc.add_node(Node::new("first", START, START));
    let mut locked = Node::new("locked", START, START);
    locked.deletable = Some(false);
    let second = doc.add_node(locked);
    let mut target = Workflow::new(doc);
    let delete = |nodes| {
        ChangeBatch::new(vec![GraphChange::Delete {
            nodes,
            edges: vec![],
        }])
    };
    assert_eq!(
        target.cut_selection(&delete(vec![second])),
        ApplyOutcome::Rejected(CommitError::NotDeletable(second))
    );
    assert!(target.clipboard.is_empty());
    assert_eq!(
        target.cut_selection(&delete(vec![first, second])),
        ApplyOutcome::Rejected(CommitError::NotDeletable(second))
    );
    assert!(target.clipboard.is_empty());
    assert!(target.node(first).is_some() && target.node(second).is_some());
    assert!(matches!(
        target.cut_selection(&delete(vec![first])),
        ApplyOutcome::Applied(_)
    ));
    assert_eq!(target.clipboard, [first]);
    let stale = delete(vec![second]).with_source_id(GraphId::new());
    assert!(matches!(
        target.cut_selection(&stale),
        ApplyOutcome::Rejected(CommitError::StaleDocument { .. })
    ));
    assert_eq!(target.clipboard, [first]);
    assert!(target.node(first).is_none() && target.node(second).is_some());
}
