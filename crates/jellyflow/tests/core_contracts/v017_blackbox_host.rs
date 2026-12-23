use jellyflow::*;

pub(super) struct ControlledHostDoc {
    rows: Graph,
    rev: GraphRevisions,
    instance: u64,
    undo: Vec<DocumentStamp>,
    redo: Vec<DocumentStamp>,
    clipboard: GraphFragment,
}

impl ControlledHostDoc {
    pub(super) fn new(rows: Graph) -> Self {
        Self {
            rows,
            rev: GraphRevisions::default(),
            instance: 1,
            undo: vec![],
            redo: vec![],
            clipboard: GraphFragment::new(),
        }
    }
}

impl GraphSource for ControlledHostDoc {
    fn source_id(&self) -> GraphId {
        self.rows.source_id()
    }

    fn instance_id(&self) -> Option<u64> {
        Some(self.instance)
    }

    fn revisions(&self) -> Option<GraphRevisions> {
        Some(self.rev)
    }

    fn node(&self, id: NodeId) -> Option<NodeFacts<'_>> {
        self.rows.node(id)
    }

    fn edge(&self, id: EdgeId) -> Option<EdgeFacts<'_>> {
        self.rows.edge(id)
    }

    fn for_each_node(&self, f: &mut dyn FnMut(NodeFacts<'_>)) {
        self.rows.for_each_node(f)
    }

    fn for_each_edge(&self, f: &mut dyn FnMut(EdgeFacts<'_>)) {
        self.rows.for_each_edge(f)
    }

    fn port(&self, id: PortId) -> Option<PortFacts<'_>> {
        self.rows.port(id)
    }

    fn for_each_port(&self, f: &mut dyn FnMut(PortFacts<'_>)) {
        self.rows.for_each_port(f)
    }
}

// The history fixture contains only replay guards for edits superseded by remote writes.
fn discard_conflicts(stack: &mut Vec<DocumentStamp>, current: DocumentStamp) -> UndoOutcome {
    let mut skipped_conflicted = 0;
    while let Some(stamp) = stack.pop() {
        assert_ne!(stamp, current);
        skipped_conflicted += 1;
    }
    UndoOutcome::Empty { skipped_conflicted }
}

impl GraphCommandTarget for ControlledHostDoc {
    fn apply_change_batch(&mut self, batch: &ChangeBatch) -> ApplyOutcome {
        if let Err(err) = batch.validate(self) {
            return ApplyOutcome::Rejected(err);
        }
        let mut rows = self.rows.clone();
        let mut delta = GraphDelta::default();
        for change in &batch.changes {
            match change {
                GraphChange::MoveNodes(moves) => {
                    for &(id, pos) in moves {
                        if !pos.is_finite() {
                            return ApplyOutcome::Rejected(CommitError::InvalidGeometry);
                        }
                        rows.nodes.get_mut(&id).unwrap().pos = pos;
                        delta.dirty_nodes.push(id);
                    }
                    delta.geometry_changed = true;
                }
                GraphChange::SpliceNodeOntoEdge {
                    edge,
                    node,
                    in_anchor,
                    out_anchor,
                    ..
                } => {
                    let original = rows.edges.remove(edge).unwrap();
                    let mut left = Edge::between_nodes(original.source, *node);
                    left.source_anchor = original.source_anchor;
                    left.target_anchor = *in_anchor;
                    let mut right = Edge::between_nodes(*node, original.target);
                    right.source_anchor = *out_anchor;
                    right.target_anchor = original.target_anchor;
                    delta.removed_edges.push(*edge);
                    delta
                        .added_edges
                        .extend([rows.add_edge(left), rows.add_edge(right)]);
                }
                GraphChange::SetNodesLocked { nodes, locked } => {
                    for id in nodes {
                        rows.nodes.get_mut(id).unwrap().locked = *locked;
                        delta.dirty_nodes.push(*id);
                    }
                    delta.hierarchy_changed = true;
                }
                GraphChange::Delete { nodes, .. } => {
                    for id in nodes {
                        rows.remove_node(*id).unwrap();
                        delta.removed_nodes.push(*id);
                    }
                }
                GraphChange::Connect {
                    source,
                    source_anchor,
                    target,
                    target_anchor,
                    kind,
                } => {
                    let a = ConnectionEndpoint::new(*source, *source_anchor);
                    let b = ConnectionEndpoint::new(*target, *target_anchor);
                    if let ConnectionDecision::Rejected(reason) =
                        evaluate_connection(self, &self.policy(), a, b, *kind, None, None)
                    {
                        return ApplyOutcome::Rejected(reason.into());
                    }
                    panic!("Expected an invalid connection");
                }
                _ => panic!("Unexpected host command {change:?}"),
            }
        }
        if delta.is_empty() {
            return ApplyOutcome::Noop;
        }
        let base = self.rev;
        if delta.geometry_changed {
            self.rev.geometry += 1;
        }
        if !delta.added_edges.is_empty()
            || !delta.removed_nodes.is_empty()
            || delta.hierarchy_changed
        {
            self.rev.topology += 1;
        }
        self.rows = rows;
        ApplyOutcome::Applied(ChangeReceipt::from_transition(
            self.document_key(),
            base,
            self.rev,
            delta,
        ))
    }

    fn undo_outcome(&mut self) -> UndoOutcome {
        let now = DocumentStamp::of(self);
        discard_conflicts(&mut self.undo, now)
    }

    fn redo_outcome(&mut self) -> UndoOutcome {
        let now = DocumentStamp::of(self);
        discard_conflicts(&mut self.redo, now)
    }

    fn has_graph_clipboard(&self) -> bool {
        !self.clipboard.is_empty()
    }

    fn copy_selection(&mut self, ids: &[NodeId]) -> bool {
        if ids.is_empty() {
            return false;
        }
        self.clipboard = GraphFragment::new()
            .with_nodes(ids.iter().map(|id| self.rows.nodes[id].clone()))
            .with_edges(
                self.rows
                    .edges
                    .values()
                    .filter(|e| ids.contains(&e.source) && ids.contains(&e.target))
                    .cloned(),
            );
        true
    }

    fn paste_clipboard(&mut self, step: CanvasPoint) -> PasteOutcome {
        if self.clipboard.is_empty() {
            return PasteOutcome::Empty;
        }
        let base = self.rev;
        let mut remap = std::collections::BTreeMap::new();
        let mut delta = GraphDelta::default();
        for mut row in self.clipboard.nodes.clone() {
            let old = row.id;
            row.id = NodeId::new();
            row.pos.x += step.x;
            row.pos.y += step.y;
            remap.insert(old, row.id);
            delta.added_nodes.push(self.rows.add_node(row));
        }
        for mut edge in self.clipboard.edges.clone() {
            edge.id = EdgeId::new();
            edge.source = remap[&edge.source];
            edge.target = remap[&edge.target];
            delta.added_edges.push(self.rows.add_edge(edge));
        }
        self.rev.topology += 1;
        PasteOutcome::Committed {
            nodes: delta.added_nodes.clone(),
            edges: delta.added_edges.clone(),
            receipt: ChangeReceipt::from_transition(self.document_key(), base, self.rev, delta),
        }
    }
}

const SIZE: ViewSize = ViewSize::new(800., 600.);
fn card(x: f32, y: f32) -> Node {
    Node::new("card", CanvasPoint::new(x, y), ()).with_sizing(NodeSizing::fixed(100., 80.))
}

fn frame(engine: &mut CanvasEngine, doc: &ControlledHostDoc) -> FramePlan {
    let mount = engine.begin_frame(doc, SIZE);
    engine.finish_frame(doc, mount, [])
}

fn send(
    engine: &mut CanvasEngine,
    doc: &mut ControlledHostDoc,
    input: CanvasInput,
) -> CanvasEffects {
    engine.dispatch(doc, input, InputContext::default())
}

#[test]
fn flat_port_rows_support_proximity_and_a_typed_splice() {
    let mut rows = Graph::new();
    let a = rows.add_node(card(0., 100.));
    let mid = rows.add_node(card(250., 100.));
    let b = rows.add_node(card(500., 100.));
    let out = rows.add_port(Port::new(a, "out", PortDirection::Out));
    let input = rows.add_port(Port::new(mid, "in", PortDirection::In));
    let output = rows.add_port(Port::new(mid, "out", PortDirection::Out));
    let end = rows.add_port(Port::new(b, "in", PortDirection::In));
    let mut original = Edge::between_nodes(a, b);
    original.source_anchor = EdgeAnchor::port(out);
    original.target_anchor = EdgeAnchor::port(end);
    let edge = rows.add_edge(original);
    let mut doc = ControlledHostDoc::new(rows);
    assert_eq!(doc.index_capabilities(), GraphIndexCapabilities::default());
    let mut ids = Vec::new();
    doc.visit_node_ports(mid, &mut |p| ids.push(p.id));
    assert_eq!(ids.len(), 2);
    let mut e = CanvasEngine::default();
    frame(&mut e, &doc);
    let hits = e
        .view()
        .ports_near(&doc, ViewPoint::new(300., 140.), 90., |_| true);
    assert_eq!(hits.len(), 2);
    for id in [input, output] {
        assert!(hits.iter().any(|hit| hit.0 == id));
    }
    let changes = build_splice_changes(&doc, edge, mid, |o, i| {
        [(out, input), (output, end)].contains(&(o, i))
    })
    .unwrap();
    let batch = ChangeBatch::new(changes).with_geometry_stamp(DocumentStamp::of(&doc));
    let expected = SpliceExpectation::from_batch(&doc, &batch, edge).unwrap();
    let ApplyOutcome::Applied(receipt) = doc.apply_change_batch(&batch) else {
        panic!("splice rejected")
    };
    assert!(verify_splice_commit(&doc, &receipt, &expected));
    assert_eq!(doc.edge_count(), 2);
}

#[test]
fn remote_content_guards_history_and_rejects_reloaded_documents() {
    let mut rows = Graph::new();
    let id = rows.add_node(card(100., 100.));
    let mut doc = ControlledHostDoc::new(rows);
    let mut engine = CanvasEngine::default();
    frame(&mut engine, &doc);
    let guard = DocumentStamp::of(&doc);
    doc.undo.push(guard);
    doc.redo.extend([guard, guard]);
    let before = doc.rev;
    doc.rows.nodes.get_mut(&id).unwrap().kind = "annotation".into();
    doc.rev.content += 1;
    let mut content = ContentDelta::default();
    content.nodes.push(id);
    let receipt =
        ChangeReceipt::from_transition(doc.document_key(), before, doc.rev, GraphDelta::default())
            .with_content_delta(content);
    assert!(receipt.summary.changed && receipt.delta.is_empty());
    assert!(engine.sync_remote_receipt(&doc, &receipt).redraw);
    assert!(engine.is_spatially_synced_with(&doc));
    for (undo, skipped_conflicted) in [(true, 1), (false, 2)] {
        let fx = if undo {
            engine.undo(&mut doc)
        } else {
            engine.redo(&mut doc)
        };
        assert!(fx.events.contains(&CanvasEvent::UndoConflict {
            undo,
            skipped_conflicted
        }));
        assert!(
            fx.events
                .contains(&CanvasEvent::MutationRejected(CommitError::UndoConflict {
                    skipped_conflicted
                }))
        );
    }
    assert!(matches!(
        doc.undo_outcome(),
        UndoOutcome::Empty {
            skipped_conflicted: 0
        }
    ));
    doc.instance += 1;
    let fx = engine.sync_remote_receipt(&doc, &receipt);
    assert!(
        fx.events
            .contains(&CanvasEvent::MutationRejected(CommitError::StaleInstance))
    );
    assert!(!engine.is_spatially_synced_with(&doc));
}

#[test]
fn rejected_cut_preserves_clipboard_and_import_remaps_internal_edges() {
    let mut rows = Graph::new();
    let a = rows.add_node(card(0., 0.));
    let b = rows.add_node(card(180., 0.));
    let edge = rows.add_edge(Edge::between_nodes(a, b));
    let mut protected = card(360., 0.);
    protected.deletable = Some(false);
    let denied = rows.add_node(protected);
    let mut doc = ControlledHostDoc::new(rows);
    assert!(doc.copy_selection(&[a, b]));
    let original = doc.clipboard.clone();
    let mut editor = CanvasEngine::default();
    editor.select_all(&doc);
    let cut = editor.cut_selection(&mut doc);
    assert_eq!(
        cut.last_apply_outcome().cloned(),
        Some(ApplyOutcome::Rejected(CommitError::NotDeletable(denied)))
    );
    assert!(!cut.events.contains(&CanvasEvent::ClipboardCopied));
    assert_eq!(editor.view().selection().nodes.len(), 3);
    assert_eq!(doc.clipboard, original);
    assert_eq!(doc.node_count(), 3);
    assert_eq!(doc.rev, GraphRevisions::default());
    let mut other = ControlledHostDoc::new(Graph::new());
    other.clipboard = GraphFragment::from(GraphClipboard::from(original.clone()));
    assert_eq!(other.clipboard, original);
    let mut destination = CanvasEngine::default();
    frame(&mut destination, &other);
    let pasted = destination.paste_graph_clipboard(&mut other);
    let Some(ApplyOutcome::Applied(receipt)) = pasted.last_apply_outcome().cloned() else {
        panic!("missing paste receipt")
    };
    let (nodes, edges) = pasted
        .events
        .iter()
        .find_map(|event| match event {
            CanvasEvent::ClipboardPasted { nodes, edges } => Some((nodes, edges)),
            _ => None,
        })
        .expect("the editor can select and announce the imported records");
    assert_eq!(receipt.base_revisions, Some(GraphRevisions::default()));
    assert!(!receipt.full_resync);
    assert!(destination.is_spatially_synced_with(&other));
    assert!(
        nodes
            .iter()
            .all(|node| destination.view().selection().nodes.contains(node))
    );
    assert_eq!(receipt.document_key(), other.document_key());
    assert_ne!(receipt.document, doc.source_id());
    assert_eq!(&receipt.delta.added_nodes, nodes);
    assert_eq!(&receipt.delta.added_edges, edges);
    assert_eq!((nodes.len(), edges.len()), (2, 1));
    assert_ne!(edge, edges[0]);
    assert!(nodes.iter().all(|id| doc.node(*id).is_none()));
    let wire = other.edge(edges[0]).unwrap();
    assert_eq!((wire.source, wire.target), (nodes[0], nodes[1]));
    assert!(other.rows.validate().is_ok());
}

#[test]
fn typed_rejections_and_lock_overrides_preserve_authored_behavior() {
    let mut rows = Graph::new();
    let mut node = card(40., 40.);
    node.draggable = Some(true);
    node.resizable = Some(false);
    let id = rows.add_node(node);
    let mut doc = ControlledHostDoc::new(rows);
    let mut e = CanvasEngine::default();
    frame(&mut e, &doc);
    for locked in [true, false] {
        assert!(matches!(
            e.set_nodes_locked(&mut doc, vec![id], locked),
            ApplyOutcome::Applied(_)
        ));
        let facts = doc.node(id).unwrap();
        assert_eq!(facts.locked, locked);
        assert_eq!(
            (facts.draggable, facts.resizable),
            (Some(true), Some(false))
        );
        assert_eq!(doc.policy().node_draggable(&facts), !locked);
        assert!(!doc.policy().node_resizable(&facts));
    }
    let invalid = GraphChange::MoveNodes(vec![(id, CanvasPoint::new(f32::NAN, 1.))]);
    assert_eq!(
        e.command(&mut doc, vec![invalid]),
        ApplyOutcome::Rejected(CommitError::InvalidGeometry)
    );
    let missing = NodeId::new();
    let connect = GraphChange::Connect {
        source: id,
        target: missing,
        source_anchor: EdgeAnchor::default(),
        target_anchor: EdgeAnchor::default(),
        kind: EdgeKind::Flow,
    };
    assert_eq!(
        e.command(&mut doc, vec![connect]),
        ApplyOutcome::Rejected(CommitError::ConnectionRejected(
            ConnectionRejection::MissingNode(missing)
        ))
    );
}

#[test]
fn indicators_avoid_clipped_cards_and_consume_clicks_when_the_edge_is_full() {
    for height in [80., 600.] {
        let mut rows = Graph::new();
        let y = (600. - height) / 2.;
        let behind = rows.add_node(card(720., y).with_sizing(NodeSizing::fixed(100., height)));
        let rep = rows.add_node(card(1400., 260.));
        rows.add_node(card(-500., 100.).with_is_container(true));
        let mut doc = ControlledHostDoc::new(rows);
        let mut engine = CanvasEngine::default();
        engine.set_offscreen_indicator_policy(OffscreenIndicatorPolicy::standard());
        let plan = frame(&mut engine, &doc);
        let [pill] = plan.offscreen_indicators() else {
            panic!("expected one card indicator")
        };
        assert_eq!(pill.representative, rep);
        let rect = ViewRect::new(ViewPoint::new(720., y), ViewSize::new(100., height));
        assert!(!pill.screen_rect.intersects(rect));
        let pos = pill.screen_pos;
        assert_eq!(
            plan.hit_plan.pick(engine.view(), &doc, pos),
            HitTarget::OffscreenIndicator(rep)
        );
        let sample = PointerSample::new(
            pos,
            PointerButton::Left,
            ModifiersState::default(),
            SIZE,
            1.,
            1,
        );
        assert_eq!(
            send(&mut engine, &mut doc, CanvasInput::PointerMove(sample)).cursor,
            Some(CursorHint::Pointer)
        );
        assert!(send(&mut engine, &mut doc, CanvasInput::PointerDown(sample)).consumed);
        let fx = send(&mut engine, &mut doc, CanvasInput::PointerUp(sample));
        assert!(fx.consumed && fx.needs_tick && engine.is_camera_active());
        assert!(fx.events.contains(&CanvasEvent::OffscreenIndicatorClicked {
            representative: rep,
            count: 1,
            includes_selected: false
        }));
        assert!(!engine.view().selection().nodes.contains(&behind));
        engine.settle_animations();
        let center = engine
            .viewport()
            .screen_point_for_canvas(CanvasPoint::new(1450., 300.))
            .unwrap();
        assert!(center.distance_to(ViewPoint::new(400., 300.)) < 0.01);
    }
}

#[test]
fn bottom_right_indicator_slides_clear_of_the_visible_minimap() {
    let mut rows = Graph::new();
    let rep = rows.add_node(card(1350., 960.));
    let doc = ControlledHostDoc::new(rows);
    let mut engine = CanvasEngine::default();
    engine.set_offscreen_indicator_policy(OffscreenIndicatorPolicy::standard());
    let panel = ViewRect::new(ViewPoint::new(600., 450.), ViewSize::new(190., 140.));
    engine.set_minimap_override(Some(None), None);
    let hidden = frame(&mut engine, &doc);
    assert!(
        hidden.offscreen_indicators()[0]
            .screen_rect
            .intersects(panel)
    );
    engine.set_minimap_override(Some(Some(panel)), None);
    let plan = frame(&mut engine, &doc);
    assert_eq!(plan.minimap_projection.unwrap().panel_rect, panel);
    let pill = &plan.offscreen_indicators()[0];
    assert!(!pill.screen_rect.intersects(panel));
    assert_eq!(
        plan.hit_plan.pick(engine.view(), &doc, pill.screen_pos),
        HitTarget::OffscreenIndicator(rep)
    );
}

#[test]
fn wheel_zoom_brakes_a_coast_monotonically_below_the_launch_floor() {
    let inertia = PanInertia::default()
        .with_launch_speed(260.)
        .with_stop_speed(12.);
    let free = ViewportConstraints::unconstrained();
    let mut animator = ViewportAnimator::default();
    for speed in [260_f32.next_down(), 260.] {
        animator.start_coast(
            ViewportTransform::default(),
            ViewDelta::new(speed, 0.),
            inertia,
            free,
        );
        assert_eq!(animator.is_active(), speed >= 260.);
    }
    for step in 1..=200 {
        animator.advance(0.005, SIZE, free).unwrap();
        let speed = 260. * (-inertia.decay_rate * step as f32 * 0.005).exp();
        assert_eq!(animator.is_active(), speed >= 12.);
        if !animator.is_active() {
            break;
        }
    }
    assert!(!animator.is_active());
    let mut profile = CanvasProfile::default();
    profile.bindings.wheel_mode = WheelMode::Zoom;
    profile.motion.pan_inertia = Some(inertia);
    profile.motion.wheel_zoom_smoothing = Some(ViewportTransition::SPRING);
    let mut e = CanvasEngine::new(profile);
    let mut doc = ControlledHostDoc::new(Graph::new());
    frame(&mut e, &doc);
    let sample = |x, t| {
        PointerSample::new(
            ViewPoint::new(x, 200.),
            PointerButton::Middle,
            ModifiersState::default(),
            SIZE,
            t,
            1,
        )
    };
    for input in [
        CanvasInput::PointerDown(sample(80., 0.)),
        CanvasInput::PointerMove(sample(120., 0.02)),
        CanvasInput::PointerMove(sample(160., 0.04)),
        CanvasInput::PointerUp(sample(160., 0.04)),
        CanvasInput::Tick { dt_secs: 0.02 },
    ] {
        send(&mut e, &mut doc, input);
    }
    let mut last = e.viewport().pan.x;
    assert!(last > 80. && e.is_camera_active());
    // Zoom at the left edge so every change in horizontal pan comes from braking.
    let wheel = WheelSample::new(
        ViewPoint::new(0., 200.),
        ViewDelta::new(0., 40.),
        ModifiersState::default(),
        SIZE,
    );
    assert!(send(&mut e, &mut doc, CanvasInput::Wheel(wheel)).needs_tick);
    let mut goal = e.viewport_destination();
    assert!(goal.zoom > 1. && goal.pan.x > last);
    for step in 0..200 {
        if (1..=4).contains(&step) {
            assert!(send(&mut e, &mut doc, CanvasInput::Wheel(wheel)).needs_tick);
            let next = e.viewport_destination();
            assert!(next.zoom > goal.zoom && next.pan.x > last);
            goal = next;
        }
        send(&mut e, &mut doc, CanvasInput::Tick { dt_secs: 0.005 });
        let x = e.viewport().pan.x;
        assert!(
            x <= goal.pan.x && (x > last || x == goal.pan.x),
            "{last} -> {x}"
        );
        last = x;
        if !e.is_camera_active() {
            break;
        }
    }
    assert_eq!(e.viewport(), goal);
    assert!(!e.is_camera_active());
}
