use jellyflow::PointerButton::{Left, Right};
use jellyflow::PointerCaptureEffect::{Capture, NoChange, Release};
use jellyflow::{
    CanvasHitTarget, CanvasInputSession, CanvasPoint, CanvasRect, CanvasSize, CanvasView,
    ConnectionPreview, ConnectionRejection, Edge, EdgeAnchor, EdgeFacts, EdgeId, EdgeKind,
    EdgePaintPlan, EdgePathRef, EdgeRoute, Graph, GraphChange, GraphId, GraphPolicy,
    GraphRevisions, GraphSource, GraphStore, InputPreset, InteractionConfig, MeasuredPort,
    MeasurementKind, MiniMapOptions, MiniMapProjection, MiniMapScene, Node, NodeFacts, NodeId,
    NodeSizing, PathCommand, PointerButton, Port, PortDirection, PortFacts, PortId,
    RenderLayoutOptions, RenderLayoutPlan, SessionEffects, ViewPoint, ViewRect, ViewSize,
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
struct Workflow(Document);

impl GraphSource for Workflow {
    fn source_id(&self) -> GraphId {
        self.0.id
    }

    fn revisions(&self) -> Option<GraphRevisions> {
        None
    }

    fn node(&self, id: NodeId) -> Option<NodeFacts<'_>> {
        let mut facts = self.0.node(id)?;
        facts.pos = self.0.nodes[&id].data;
        Some(facts)
    }

    fn for_each_node(&self, visit: &mut dyn FnMut(NodeFacts<'_>)) {
        for id in self.0.nodes.keys() {
            visit(self.node(*id).unwrap());
        }
    }

    fn port(&self, id: PortId) -> Option<PortFacts<'_>> {
        self.0.port(id)
    }

    fn for_each_node_port(&self, id: NodeId, visit: &mut dyn FnMut(PortFacts<'_>)) {
        self.0.for_each_node_port(id, visit);
    }

    fn edge(&self, id: EdgeId) -> Option<EdgeFacts<'_>> {
        self.0.edge(id)
    }

    fn for_each_edge(&self, visit: &mut dyn FnMut(EdgeFacts<'_>)) {
        self.0.for_each_edge(visit);
    }
}

enum Event {
    Down(PointerButton, ViewPoint),
    Move(ViewPoint),
    Up(PointerButton, ViewPoint),
    Tick,
}
use Event::{Down, Move, Tick, Up};

#[derive(Default)]
struct ImmediateCanvas {
    view: CanvasView,
    input: CanvasInputSession,
}

struct Frame {
    layout: RenderLayoutPlan,
    paint: EdgePaintPlan,
    preview: Option<ConnectionPreview>,
    projection: MiniMapProjection,
    minimap: MiniMapScene,
}

impl ImmediateCanvas {
    fn frame(&mut self, source: &dyn GraphSource, frozen: Option<MiniMapProjection>) -> Frame {
        let view = &mut self.view;
        view.sync_graph(source);
        self.input.controller_mut().prune_hover(source, view);
        let policy = GraphPolicy::default();
        let mut options = RenderLayoutOptions::default().with_viewport_size(SIZE);
        options.include_unmeasured_offscreen = view.measured_node_sizes().is_empty();
        let before = self.input.presentation(source, view);
        let layout = view.build_render_layout_plan(source, &before, &policy, options);
        let mounted = layout
            .foreground_nodes
            .iter()
            .chain(&layout.measure_only_nodes);
        for card in mounted {
            let mut ports = Vec::new();
            source.for_each_node_port(card.id, &mut |port| {
                let origin = match port.id {
                    OUT => CanvasPoint::new(120.0, 12.0),
                    TAKEN => CanvasPoint::new(12.0, 12.0),
                    _ => CanvasPoint::new(12.0, 68.0),
                };
                let rect_in_node = CanvasRect::new(origin, CanvasSize::new(8.0, 8.0));
                ports.push(MeasuredPort {
                    id: port.id,
                    rect_in_node,
                    side: port.resolved_side(),
                });
            });
            let bounds = CanvasRect::new(card.canonical_pos, CARD);
            let kind = if card.accepts_canonical_measurement() {
                MeasurementKind::Canonical
            } else {
                MeasurementKind::PresentationOnly
            };
            view.set_node_geometry(source, card.id, bounds, Some(&ports), kind);
        }

        let after = self.input.presentation(source, view);
        let paint = view.build_edge_paint_plan(source, SIZE, &after);
        let projection = frozen.unwrap_or_else(|| {
            let world = MiniMapProjection::world_bounds(source, view, &after, SIZE).unwrap();
            let panel = ViewRect::new(ViewPoint::new(308.0, 250.0), ViewSize::new(196.0, 126.0));
            MiniMapProjection::build(world, panel, 8.0).unwrap()
        });
        let minimap = build_minimap_scene(
            source,
            view,
            &after,
            SIZE,
            projection,
            MiniMapOptions::default(),
        );
        Frame {
            layout,
            paint,
            preview: after.connection_preview,
            projection,
            minimap,
        }
    }

    fn event(&mut self, source: &dyn GraphSource, event: Event) -> SessionEffects {
        let (input, view) = (&mut self.input, &mut self.view);
        let policy = GraphPolicy::default();
        let mods = Default::default();
        match event {
            Down(button, p) => match (button, view.pick_layer(source, p, 8.0, 8.0)) {
                (Left, CanvasHitTarget::ForegroundNode(node)) => {
                    input.on_node_drag_down(source, view, node, p, mods, &policy)
                }
                (Left, CanvasHitTarget::Port(port)) => {
                    input.on_port_pointer_down(source, view, port, p, &policy, None)
                }
                _ => input.on_canvas_pointer_down(source, view, button, p, mods, &policy),
            },
            Move(p) => input.on_pointer_move(source, view, p, SIZE, &policy, None),
            Up(button, p) => input.on_pointer_up(source, view, Some(button), p, &policy, None),
            Tick => input.on_tick(source, view, 0.0625, SIZE, &policy, None),
        }
    }
}

fn exercise<S: GraphSource>(
    source: &mut S,
    apply: impl Fn(&mut S, &[GraphChange]),
) -> ImmediateCanvas {
    let mut ui = ImmediateCanvas::default();
    ui.input.set_preset(InputPreset::Blueprint);
    ui.input.set_context_menu_enabled(true);
    let mut cfg = InteractionConfig::default();
    cfg.grid_snap = Some(CanvasSize::new(16.0, 16.0));
    cfg.alignment_snap_px = None;
    cfg.enable_semantic_drop = false;
    ui.input.set_interaction_config(cfg);

    let first = ui.frame(source, None);
    assert_eq!(first.layout.foreground_nodes[0].id, SENDER);
    assert_eq!(first.layout.measure_only_nodes[0].id, RECEIVER);
    let edge = &first.paint.resting_edges[0];
    assert_eq!(edge.path, EdgePathRef::Cached(EDGE));
    assert_eq!(edge.target_marker_backoff_px, 13.5);
    let path = edge.path.path(&ui.view).unwrap();
    let commands = [
        PathCommand::MoveTo(OUT_ANCHOR),
        PathCommand::LineTo(IN_ANCHOR),
    ];
    assert_eq!(path.commands, commands);
    let project = |point| first.projection.canvas_to_minimap(point);
    let sender_center = CanvasPoint::new(START.x + CARD.width * 0.5, START.y + CARD.height * 0.5);
    let receiver_center = CanvasPoint::new(768.0 + CARD.width * 0.5, 96.0 + CARD.height * 0.5);
    assert_eq!(
        first.minimap.edges,
        [(project(sender_center), project(receiver_center))]
    );
    assert_eq!(source.node(RECEIVER).unwrap().sizing, NodeSizing::auto());

    let bounds = ui.view.content_bounds(source, false).unwrap();
    let target = fit_viewport(bounds, SIZE, 32.0, 0.1, 4.0).unwrap();
    assert_eq!(target.pan, CanvasPoint::new(64.0, 240.0));
    assert_eq!(target.zoom, 0.5);
    let transition = ViewportTransition::millis(125);
    let (input, view) = (&mut ui.input, &mut ui.view);
    let mut effects = input.animate_viewport_to(view, target, transition);
    for more in [true, false] {
        assert!(effects.needs_tick);
        effects = ui.event(source, Tick);
        assert!(effects.needs_redraw);
        assert_eq!(effects.needs_tick, more);
        let zoom = ui.frame(source, None).layout.viewport.zoom;
        assert!(zoom < 1.0 && (zoom > target.zoom) == more);
    }
    assert_eq!(ui.view.viewport, target);
    assert!(!ui.input.viewport_animator().is_active());
    let idle = ui.event(source, Tick);
    assert!(!idle.needs_tick && !idle.needs_redraw);

    let screen = |point| target.screen_point_for_canvas(point).unwrap();
    let press = screen(CanvasPoint::new(32.0, 128.0));
    let drag = screen(CanvasPoint::new(53.0, 155.0));
    assert_eq!(ui.event(source, Down(Left, press)).capture, Capture(Left));
    ui.event(source, Move(drag));
    for event in [Down(Right, drag), Up(Right, drag)] {
        let ignored = ui.event(source, event);
        assert_eq!(ignored.capture, NoChange);
        assert!(ignored.context_menu.is_none());
        assert_eq!(ui.input.captured_button(), Some(Left));
    }
    let moving = ui.frame(source, None);
    let cards = &moving.layout.foreground_nodes;
    let card = cards.iter().find(|card| card.id == SENDER).unwrap();
    assert_eq!(card.pos, SNAPPED);
    assert_eq!(card.canonical_pos, START);
    assert_eq!(card.screen_top_left, screen(SNAPPED));
    assert!(card.selected);
    let EdgePathRef::Dynamic(path) = &moving.paint.resting_edges[0].path else {
        panic!("the moving edge must use its live path");
    };
    assert_eq!(path.commands[0], PathCommand::MoveTo(MOVED_ANCHOR));
    assert_eq!(source.node(SENDER).unwrap().pos, START);
    let moved = ui.event(source, Up(Left, drag));
    assert_eq!(moved.capture, Release);
    let expected_move = GraphChange::MoveNodes(vec![(SENDER, SNAPPED)]);
    assert_eq!(moved.changes(), &[expected_move]);
    apply(source, moved.changes());
    assert_eq!(source.node(SENDER).unwrap().pos, SNAPPED);
    ui.frame(source, None);

    let out = screen(MOVED_ANCHOR);
    let duplicate = Some(ConnectionRejection::DuplicateConnection);
    let free_anchor = CanvasPoint::new(780.0, 168.0);
    for (to, anchor, rejection) in [(TAKEN, IN_ANCHOR, duplicate), (FREE, free_anchor, None)] {
        let end = screen(anchor);
        assert_eq!(ui.event(source, Down(Left, out)).capture, Capture(Left));
        ui.event(source, Move(end));
        let preview = ui.frame(source, None).preview.unwrap();
        let allowed = rejection.is_none();
        assert_eq!(preview.target_port, Some(to));
        assert_eq!(preview.valid, Some(allowed));
        assert_eq!(preview.rejection, rejection);
        assert_eq!(preview.cursor_canvas, anchor);
        let path = preview.path.unwrap();
        assert_eq!(path.commands[0], PathCommand::MoveTo(MOVED_ANCHOR));
        assert!(
            matches!(path.commands.last(), Some(PathCommand::CubicTo { to, .. }) if *to == anchor)
        );
        let wire = ui.event(source, Up(Left, end));
        assert_eq!(wire.capture, Release);
        assert!(wire.dropped_wire.is_none());
        let expected = allowed.then_some(GraphChange::Connect {
            source: SENDER,
            source_anchor: EdgeAnchor::Port(OUT),
            target: RECEIVER,
            target_anchor: EdgeAnchor::Port(to),
            kind: EdgeKind::Flow,
        });
        assert_eq!(wire.changes(), expected.as_slice());
        if allowed {
            apply(source, wire.changes());
        }
        assert_eq!(source.is_port_connected(FREE), allowed);
    }

    assert_eq!(ui.event(source, Down(Right, out)).capture, Capture(Right));
    let click = ui.event(source, Up(Right, out));
    assert_eq!(click.capture, Release);
    let menu = click.context_menu.unwrap();
    assert_eq!(menu.target, CanvasHitTarget::Port(OUT));
    assert_eq!(menu.canvas_pos, MOVED_ANCHOR);
    assert_eq!(ui.view.viewport, target);
    assert_eq!(ui.event(source, Down(Right, out)).capture, Capture(Right));
    for event in [Down(Left, out), Up(Left, out)] {
        assert_eq!(ui.event(source, event).capture, NoChange);
        assert_eq!(ui.input.captured_button(), Some(Right));
    }
    let pan = ViewPoint::new(out.x + 24.0, out.y + 16.0);
    assert_eq!(ui.event(source, Move(pan)).capture, NoChange);
    assert_eq!(ui.input.captured_button(), Some(Right));
    let release = ui.event(source, Up(Right, pan));
    assert_eq!(release.capture, Release);
    assert!(release.context_menu.is_none());
    assert_eq!(ui.view.viewport.pan, CanvasPoint::new(112.0, 272.0));
    assert_eq!(ui.input.captured_button(), None);

    let before = ui.frame(source, None);
    assert_eq!(before.paint.resting_edges.len(), 2);
    assert!(before.preview.is_none());
    let frozen = before.projection;
    let first_center = CanvasPoint::new(568.0, 144.0);
    let second_center = CanvasPoint::new(640.0, 192.0);
    let screen_center = ViewPoint::new(256.0, 192.0);
    for center in [first_center, second_center] {
        let cursor = frozen.canvas_to_minimap(center);
        let mut target = ui.view.viewport;
        target.pan = frozen.viewport_pan_for_center(frozen.minimap_to_canvas(cursor), target, SIZE);
        assert!(ui.input.set_viewport(&mut ui.view, target).needs_redraw);
        let during = ui.frame(source, Some(frozen));
        assert_eq!(during.minimap.nodes, before.minimap.nodes);
        assert_eq!(during.minimap.edges, before.minimap.edges);
        assert_ne!(during.minimap.viewport_rect, before.minimap.viewport_rect);
        let actual = during
            .layout
            .viewport
            .canvas_point_at_screen(screen_center)
            .unwrap();
        assert!(actual.distance_to(center) < 1e-3);
    }
    assert_ne!(ui.frame(source, None).projection, frozen);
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

    let mut controlled = Workflow(graph.clone());
    exercise(&mut controlled, |domain, changes| match changes {
        [GraphChange::MoveNodes(moves)] => {
            for &(node, pos) in moves {
                domain.0.nodes.get_mut(&node).unwrap().data = pos;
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
            domain.0.add_edge(Edge::with_anchors(
                *source,
                EdgeAnchor::Port(*from),
                *target,
                EdgeAnchor::Port(*to),
                2,
            ));
        }
        _ => panic!("unexpected domain changes: {changes:?}"),
    });
    assert_eq!(controlled.0.nodes[&SENDER].pos, START);
    assert_eq!(controlled.0.nodes[&SENDER].data, SNAPPED);

    let mut store = GraphStore::new(graph);
    let mut ui = exercise(&mut store, |store, changes| {
        assert!(store.apply_changes(changes).unwrap().changed);
    });
    assert_eq!(store.graph().nodes[&SENDER].data, START);
    assert!(store.undo());
    assert!(!store.is_port_connected(FREE));
    assert!(store.undo() && !store.can_undo());
    let undone = ui.frame(&store, None);
    assert_eq!(undone.paint.resting_edges.len(), 1);
    assert_eq!(store.graph().nodes[&SENDER].pos, START);
    assert!(store.redo() && store.redo() && !store.can_redo());
    let redone = ui.frame(&store, None);
    assert_eq!(redone.paint.resting_edges.len(), 2);
    assert_eq!(store.graph().nodes[&SENDER].pos, SNAPPED);
    assert!(store.is_port_connected(FREE));
}
