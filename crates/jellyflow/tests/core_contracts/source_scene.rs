use jellyflow::*;

const SIZE: ViewSize = ViewSize::new(800., 600.);
const SAFE: ViewRect = ViewRect::new(ViewPoint::new(10., 20.), ViewSize::new(760., 560.));

fn fixture() -> (Graph, NodeId, NodeId, PortId, EdgeId) {
    let mut graph = Graph::new();
    let node = graph.add_node(Node::new("first", CanvasPoint::new(100., 180.), ()));
    let child = graph.add_node(
        Node::new("second", CanvasPoint::new(460., 180.), ()).with_branch_parent(node, 0),
    );
    let port = graph.add_port(Port::new(node, "out", PortDirection::Out));
    let input = graph.add_port(Port::new(child, "in", PortDirection::In));
    graph.add_port(Port::new(child, "unused", PortDirection::In));
    let edge = graph.add_edge(Edge::between_ports(node, port, child, input));
    (graph, node, child, port, edge)
}

struct Host<T>(T);

delegate_graph_source!(
    impl<T: GraphSource> for Host<T> => |this| &this.0;
    overrides {
        fn node_count(&self) -> usize { 123 }
        fn is_port_connected(&self, _: PortId) -> bool { true }
    }
);

delegate_graph_command_target!(
    impl<T> for Host<T> where T: GraphCommandTarget => |this| &mut this.0;
    overrides {
        fn undo(&mut self) -> bool { false }
        fn redo(&mut self) -> bool { true }
        fn paste_clipboard(&mut self, _: CanvasPoint) -> PasteOutcome { PasteOutcome::Empty }
    }
);

struct Wrapped(Host<GraphStore>);
delegate_graph_source!(impl for Wrapped => |this| &this.0;);
delegate_graph_command_target!(impl for Wrapped => |this| &mut this.0;);

#[test]
fn delegation_carries_overrides_indexes_and_clipboard_contracts() {
    let (graph, node, _, _, _) = fixture();
    let mut host = Wrapped(Host(GraphStore::new(graph)));
    assert_eq!(host.node_count(), 123);
    assert_eq!(host.edge_count(), 1);
    assert!(host.is_port_connected(PortId::from_u64(987)));
    assert!(host.paste_is_insert_only());
    assert!(host.pasted_nodes_have_ports(&[node]));
    assert!(!host.pasted_nodes_have_ports(&[]));
    assert!(host.copy_selection(&[node]));
    assert!(host.has_graph_clipboard());
    assert!(matches!(
        host.paste_clipboard(CanvasPoint::default()),
        PasteOutcome::Empty
    ));
    assert!(matches!(
        host.duplicate_selection_outcome(&[node], CanvasPoint::new(10., 0.)),
        PasteOutcome::Inserted { .. }
    ));
    assert!(!host.undo());
    assert!(host.redo());
    let read = ReadOnly::new(host);
    assert!(read.policy().is_read_only());
    assert_eq!(read.node_count(), 123);
    assert!(read.is_port_connected(PortId::from_u64(987)));
}

#[test]
fn bulk_ports_and_capabilities_include_tentative_disconnected_ports() {
    let (graph, node, child, port, edge) = fixture();
    let verify = |source: &dyn GraphSource, caps| {
        assert_eq!(source.index_capabilities(), caps);
        assert_eq!((source.node_count(), source.edge_count()), (2, 1));
        let mut ports = Vec::new();
        source.for_each_port(&mut |p| ports.push((p.node, p.id)));
        assert_eq!(ports.len(), 3);
        assert!(ports.contains(&(node, port)));
        assert_eq!(ports.iter().filter(|(id, _)| *id == child).count(), 2);
        let mut edges = vec![];
        source.for_each_port_edge(port, &mut |id| edges.push(id));
        assert_eq!(edges, [edge]);
        assert!(source.is_port_connected(port));
    };
    verify(&graph, GraphIndexCapabilities::NONE);
    let mut store = GraphStore::new(graph);
    let caps = GraphIndexCapabilities {
        container_children: false,
        ..store.index_capabilities()
    };
    assert!(caps.port_edges && caps.node_ports);
    let key = store.document_key();
    verify(&store, GraphIndexCapabilities::ALL);
    store
        .transaction(|tx| {
            let source = tx.as_source();
            verify(&source, GraphIndexCapabilities::ALL);
            assert_eq!(source.document_key(), key);
            assert_eq!(source.revisions(), None);
            Ok(())
        })
        .unwrap();
    verify(&ReadOnly::new(store), GraphIndexCapabilities::ALL);
}

#[test]
fn frame_reports_only_accepted_geometry_changes_including_port_removal() {
    let (graph, node, _, port, _) = fixture();
    let store = GraphStore::new(graph);
    let mut engine = CanvasEngine::new(CanvasProfile::mindmap());
    let measure = |engine: &mut CanvasEngine, ports| {
        let mount = engine.begin_frame(&store, SIZE);
        engine
            .finish_frame(
                &store,
                mount,
                [NodeMeasurement::new(
                    node,
                    CanvasSize::new(172., 94.),
                    ports,
                )],
            )
            .geometry_measured
    };
    assert!(measure(&mut engine, PortMeasurement::Unreported));
    assert!(!measure(&mut engine, PortMeasurement::Unreported));
    let ports = PortMeasurement::Measured(vec![MeasuredPort {
        id: port,
        side: HandlePosition::Right,
        rect_in_node: CanvasRect::new(CanvasPoint::new(160., 20.), CanvasSize::new(10., 10.)),
    }]);
    assert!(measure(&mut engine, ports.clone()));
    assert!(!measure(&mut engine, ports.clone()));
    assert!(measure(&mut engine, PortMeasurement::Empty));
    let stale = engine.begin_frame(&store, SIZE);
    engine.set_viewport(ViewportTransform::new(CanvasPoint::default(), 0.2).unwrap());
    assert!(!measure(&mut engine, ports));
    assert_eq!(engine.lod(), NodeLod::Overview);
    assert!(
        !engine
            .finish_frame(
                &store,
                stale,
                [NodeMeasurement::new(
                    node,
                    CanvasSize::new(200., 200.),
                    PortMeasurement::Empty
                )]
            )
            .geometry_measured
    );
    assert_eq!(
        engine.view().node_size(node),
        Some(CanvasSize::new(172., 94.))
    );
}

#[test]
fn panel_corners_thresholds_and_oversized_children() {
    use MiniMapPlacement::*;
    let insets = ViewInsets::new(10., 20., 30., 40.);
    let panel =
        |placement, size, min| resolve_minimap_panel_rect(SIZE, placement, size, min, insets);
    let size = ViewSize::new(100., 80.);
    for (corner, x, y) in [
        (TopLeft, 40., 10.),
        (TopRight, 680., 10.),
        (BottomLeft, 40., 490.),
        (BottomRight, 680., 490.),
    ] {
        assert_eq!(
            panel(corner, size, SIZE),
            Some(ViewRect::new(ViewPoint::new(x, y), size))
        );
    }
    assert_eq!(panel(Hidden, size, SIZE), None);
    assert_eq!(panel(TopLeft, SIZE, SIZE), insets.inset_rect(SIZE));
    assert_eq!(panel(TopLeft, size, ViewSize::new(801., 1.)), None);
    assert_eq!(panel(TopLeft, size, ViewSize::new(f32::NAN, 1.)), None);
    assert_eq!(panel(TopLeft, ViewSize::default(), SIZE), None);
    assert_eq!(
        resolve_minimap_panel_rect(SIZE, TopLeft, size, SIZE, ViewInsets::all(500.)),
        None
    );
    assert_eq!(
        resolve_minimap_panel_rect(SIZE, TopLeft, size, SIZE, ViewInsets::all(f32::NAN))
            .unwrap()
            .origin,
        ViewPoint::default()
    );
    let outside = ViewRect::new(ViewPoint::new(-50., 900.), size);
    assert_eq!(
        SAFE.clamp_child(outside, 6.).origin,
        ViewPoint::new(16., 494.)
    );
    assert_eq!(
        SAFE.clamp_child(outside, -5.).origin,
        ViewPoint::new(10., 500.)
    );
    assert_eq!(
        SAFE.clamp_child(ViewRect::new(outside.origin, SIZE), 6.),
        ViewRect::new(ViewPoint::new(16., 26.), SIZE)
    );
}

#[test]
fn chrome_clears_only_its_own_overlapping_handles_and_clamps_to_safe_area() {
    let (graph, node, child, _, edge) = fixture();
    let mut profile = CanvasProfile::default();
    profile.connection.node_connect_handle_sides = SideMask::ALL;
    profile.connection.node_connect_handle_visibility =
        jellyflow::NodeConnectHandleVisibility::HoveredOrSelected;
    let mut engine = CanvasEngine::new(profile);
    engine.select_node(&graph, Some(node));
    let mount = engine.begin_frame(&graph, SIZE);
    let mut frame = engine.finish_frame(&graph, mount, []);
    let rect = frame
        .foreground_nodes
        .iter()
        .find(|item| item.id == node)
        .unwrap()
        .screen_rect();
    frame.hovered_node_rect = Some((node, rect));
    let size = ViewSize::new(rect.size.width, 20.);
    let top = *frame
        .connect_handles()
        .iter()
        .find(|h| h.side == HandlePosition::Top)
        .unwrap();
    let (owner, bounds, chrome) = frame.place_node_hover_chrome(SAFE, size, 6.).unwrap();
    assert_eq!((owner, bounds), (node, rect));
    assert_eq!(
        chrome.origin.y + 20.,
        top.screen_pos.y - top.hit_radius_px - 4.
    );
    let overlay = frame.place_selection_overlay(SAFE, size, 6.).unwrap();
    assert_eq!(
        overlay.origin.y + 20.,
        top.screen_pos.y - top.hit_radius_px - 8.
    );
    assert_eq!(overlay.center().unwrap().x, rect.center().unwrap().x);
    let narrow = frame
        .place_node_hover_chrome(SAFE, ViewSize::new(10., 20.), 6.)
        .unwrap()
        .2;
    assert_eq!(narrow.origin.y + 20., rect.origin.y - 4.);
    engine.select_node(&graph, Some(child));
    let mount = engine.begin_frame(&graph, SIZE);
    let mut frame = engine.finish_frame(&graph, mount, []);
    frame.hovered_node_rect = Some((node, rect));
    frame.selection_screen_bounds = Some(rect);
    assert_eq!(
        frame
            .place_node_hover_chrome(SAFE, size, 6.)
            .unwrap()
            .2
            .origin
            .y
            + 20.,
        rect.origin.y - 4.
    );
    assert_eq!(
        frame
            .place_selection_overlay(SAFE, size, 6.)
            .unwrap()
            .origin
            .y
            + 20.,
        rect.origin.y - 8.
    );
    let pos = ViewPoint::new(1., 2.);
    frame.hovered_edge_midpoint = Some((edge, pos));
    assert_eq!(
        frame.place_edge_hover_action(SAFE, size),
        Some((edge, pos, ViewRect::new(SAFE.origin, size)))
    );
    frame.hovered_edge_midpoint = Some((edge, ViewPoint::new(-1., 2.)));
    assert!(frame.place_edge_hover_action(SAFE, size).is_none());
    frame.presentation.drag_roots.insert(node);
    assert!(frame.place_selection_overlay(SAFE, size, 6.).is_none());
    assert!(frame.place_node_hover_chrome(SAFE, size, 6.).is_none());
}

#[test]
fn edge_predicates_distinguish_derived_branches_and_splices() {
    let (_, node, child, _, edge) = fixture();
    let mut state = InteractionPresentation::default();
    let authored = ViewEdgeId::Authored(edge);
    let branch = ViewEdgeId::Structural(child);
    state.cut_edges.insert(edge);
    assert!(state.is_edge_marked_for_cut(authored));
    assert!(!state.is_edge_marked_for_cut(branch));
    state.cut_structural_branches.insert(child);
    assert!(state.is_edge_marked_for_cut(branch));
    let pos = CanvasPoint::new(4., 7.);
    let fallback = CanvasPoint::default();
    let splice = DropIntent::SpliceEdge {
        edge,
        canvas_pos: pos,
    };
    state.drop_preview = Some(DropPreview::for_edge(splice, edge));
    assert!(state.is_edge_splice_target(authored));
    assert!(!state.is_edge_splice_target(branch));
    for intent in [
        splice,
        DropIntent::Canvas { pos },
        DropIntent::DetachBranch { pos },
    ] {
        assert_eq!(intent.canvas_position(fallback), pos);
    }
    assert_eq!(
        DropIntent::InsideContainer { container: node }.canvas_position(fallback),
        fallback
    );
    let endpoint = |point| EdgeEndpointPosition {
        point,
        position: HandlePosition::Top,
    };
    let path = straight_edge_path(endpoint(pos), endpoint(fallback)).unwrap();
    let mut bracket = SummaryBracketPaintItem::new(child, node, HandlePosition::Top, path);
    assert!(!bracket.is_elevated());
    bracket.selected = true;
    assert!(bracket.is_elevated());
    bracket.selected = false;
    bracket.hovered = true;
    assert!(bracket.is_elevated());
    bracket.hovered = false;
    bracket.emphasis = NodeEmphasis::Highlighted;
    assert!(bracket.is_elevated());
    assert_eq!(
        std::collections::HashSet::from([
            CanvasPaintLayer::BehindBackdrop,
            CanvasPaintLayer::AboveBackdrop,
            CanvasPaintLayer::AboveForeground,
        ])
        .len(),
        3
    );
}

#[test]
fn menu_requests_are_document_bound_but_survive_unrelated_edits() {
    let (mut graph, node, child, port, edge) = fixture();
    let mut store = GraphStore::new(graph.clone());
    let mut profile = CanvasProfile::default();
    profile.bindings.context_menu = true;
    let mut engine = CanvasEngine::new(profile);
    let mount = engine.begin_frame(&store, SIZE);
    engine.finish_frame(&store, mount, []);
    let sample = PointerSample::new(
        ViewPoint::new(120., 200.),
        PointerButton::Right,
        ModifiersState::default(),
        SIZE,
        1.,
        1,
    );
    let request = [
        CanvasInput::PointerDown(sample),
        CanvasInput::PointerUp(sample),
    ]
    .into_iter()
    .flat_map(|input| {
        engine
            .dispatch(&mut store, input, InputContext::default())
            .events
    })
    .find_map(|event| match event {
        CanvasEvent::ContextMenuRequested(req) => Some(req),
        _ => None,
    })
    .unwrap();
    assert_eq!(request.target, HitTarget::Node(node));
    assert_eq!(request.document, Some(store.document_key()));
    assert_eq!(request.revisions, Some(store.revisions()));
    let mut port_request = request;
    port_request.document = Some(graph.document_key());
    port_request.target = HitTarget::Port(port);
    port_request.part = CanvasPart::Port { node, port };
    assert!(port_request.is_valid_for(&graph));
    let mut changed = graph.clone();
    changed.ports.get_mut(&port).unwrap().node = child;
    assert!(!port_request.is_valid_for(&changed));
    let summary = changed.add_node(
        Node::new("summary", CanvasPoint::default(), ())
            .with_branch_summary(BranchSummary::new(node, [child])),
    );
    let mut bracket = port_request;
    bracket.part = CanvasPart::SummaryBracket(summary);
    bracket.target = HitTarget::Background;
    assert!(bracket.is_valid_for(&changed));
    changed.remove_node(summary);
    assert!(!bracket.is_valid_for(&changed));
    store
        .move_nodes([(child, CanvasPoint::new(600., 100.))])
        .unwrap();
    assert!(request.is_valid_for(&store));
    assert!(!request.is_valid_for(&GraphStore::new(graph.clone())));
    let targets = [
        HitTarget::Node(node),
        HitTarget::Port(port),
        HitTarget::StructuralBranch(child),
        HitTarget::Edge(edge),
        HitTarget::Bend(edge),
        HitTarget::Connect(node, HandlePosition::Left),
        HitTarget::Reconnect(edge, EdgeEndpoint::Source),
        HitTarget::NodeAdornment(node, 1),
        HitTarget::Resize(node, ResizeHandle::Right),
        HitTarget::DropBadge(node, BranchSide::Left),
    ];
    assert!(targets.iter().all(|target| target.exists_in(&graph)));
    graph.remove_node(node);
    assert!(targets.iter().all(|target| !target.exists_in(&graph)));
    for target in [
        HitTarget::Background,
        HitTarget::Occluder,
        HitTarget::Overlay(OverlayId::new(1)),
        HitTarget::MiniMap,
    ] {
        assert!(target.exists_in(&graph));
    }
    store.delete([node], []);
    assert!(!request.is_valid_for(&store));
}

#[test]
fn wrapper_document_identity_and_unindexed_shortest_path_use_wrapper_facts() {
    struct Counted(Graph, std::cell::Cell<usize>);
    delegate_graph_source!(impl for Counted => |this| &this.0;
        overrides {
            fn instance_id(&self)->Option<u64>{Some(27)}
            fn for_each_edge(&self,f:&mut dyn FnMut(EdgeFacts<'_>)) {
                self.1.set(self.1.get()+1);
                self.0.for_each_edge(f);
            }
        }
    );
    let mut graph: Graph = Graph::new();
    let nodes: Vec<_> = (0..40)
        .map(|_| graph.add_node(Node::new("card", CanvasPoint::default(), ())))
        .collect();
    for pair in nodes.windows(2) {
        graph.add_edge(Edge::between_nodes(pair[0], pair[1]));
    }
    let counted = Counted(graph, Default::default());
    assert_eq!(
        counted.document_key(),
        DocumentKey::new(counted.source_id(), Some(27))
    );
    let view = CanvasView::new();
    assert_eq!(
        view.shortest_path(&counted, nodes[0], nodes[39]),
        Some(nodes)
    );
    assert_eq!(counted.1.get(), 1);
}

#[test]
fn menu_accepts_published_empty_primary_and_rejects_reused_slot() {
    let (graph, _, _, _, edge) = fixture();
    let mut store = GraphStore::new(graph);
    let mut profile = CanvasProfile::default();
    profile.bindings.context_menu = true;
    profile.scene.include_unlabeled_edge_labels = true;
    let mut engine = CanvasEngine::new(profile);
    let mount = engine.begin_frame(&store, SIZE);
    let mut frame = engine.finish_frame(&store, mount, []);
    let mut hits = FrameHits::default();
    let p = ViewPoint::new(340., 400.);
    hits.push_label(edge, 0, Some(ViewRect::new(p, ViewSize::new(30., 30.))));
    assert!(engine.publish_frame_hits(&mut frame, hits));
    let sample = PointerSample::new(p, PointerButton::Right, Default::default(), SIZE, 1., 1);
    let request = [
        CanvasInput::PointerDown(sample),
        CanvasInput::PointerUp(sample),
    ]
    .into_iter()
    .flat_map(|input| {
        engine
            .dispatch(&mut store, input, Default::default())
            .events
    })
    .find_map(|event| match event {
        CanvasEvent::ContextMenuRequested(req) => Some(req),
        _ => None,
    })
    .unwrap();
    assert_eq!(request.part, CanvasPart::EdgeLabel { edge, slot: 0 });
    assert!(request.is_valid_for(&store));
    store
        .mutate(|g| g.edges.get_mut(&edge).unwrap().label = Some("replacement".into()))
        .unwrap();
    assert!(!request.is_valid_for(&store));
}
