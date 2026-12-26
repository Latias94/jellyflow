use super::support::{button, key, raw_frame, run_frame};
use egui::{Event, Key, Modifiers, Sense, pos2, vec2};
use jellyflow::*;
use jellyflow_egui::{
    DropPreviewLabels, FlowCanvasCallbacks, FlowCanvasResponse, FlowCanvasState, NodeRenderContext,
    ime_state,
};

struct ControlledHostDoc {
    rows: Graph,
    rev: GraphRevisions,
    copied: Option<Node>,
}

delegate_graph_source!(impl for ControlledHostDoc => |this| &this.rows;
    overrides {
        fn instance_id(&self) -> Option<u64> { Some(17) }
        fn revisions(&self) -> Option<GraphRevisions> { Some(self.rev) }
    }
);

impl ControlledHostDoc {
    fn new(rows: Graph) -> Self {
        Self {
            rows,
            rev: GraphRevisions::default(),
            copied: None,
        }
    }
}

impl GraphCommandTarget for ControlledHostDoc {
    fn copy_selection(&mut self, nodes: &[NodeId]) -> bool {
        let [id] = nodes else { return false };
        self.copied = self.rows.nodes.get(id).cloned();
        self.copied.is_some()
    }

    fn has_graph_clipboard(&self) -> bool {
        self.copied.is_some()
    }

    fn paste_clipboard(&mut self, offset: CanvasPoint) -> PasteOutcome {
        let Some(mut copy) = self.copied.clone() else {
            return PasteOutcome::Empty;
        };
        copy.pos = copy.pos + offset;
        let before = self.rev;
        let id = self.rows.add_node(copy.with_id(NodeId::new()));
        self.rev.topology += 1;
        let mut delta = GraphDelta::default();
        delta.added_nodes.push(id);
        PasteOutcome::Committed {
            receipt: ChangeReceipt::from_transition(self.document_key(), before, self.rev, delta),
            nodes: vec![id],
            edges: vec![],
        }
    }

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
}

fn card(x: f32, y: f32) -> Node {
    Node::new("topic", CanvasPoint::new(x, y), ()).with_sizing(NodeSizing::fixed(80., 40.))
}

fn render(ui: &mut egui::Ui, _: &ControlledHostDoc, node: &mut NodeRenderContext<'_>) {
    node.set_accessible_label("主题");
    let size = node
        .item
        .explicit_size
        .unwrap_or(CanvasSize::new(120., 64.));
    ui.allocate_exact_size(vec2(size.width, size.height) * node.zoom, Sense::hover());
}

fn step(
    ctx: &egui::Context,
    canvas: &mut FlowCanvasState,
    doc: &mut ControlledHostDoc,
    time: f64,
    events: Vec<Event>,
) -> FlowCanvasResponse {
    let mut response = None;
    run_frame(ctx, raw_frame(time, events), |ui| {
        response = Some(canvas.show(ui, doc, &mut FlowCanvasCallbacks::new(&mut render)));
    });
    response.unwrap()
}

#[test]
fn split_pane_copy_is_local_and_only_the_focused_pane_reports_the_commit() {
    let ctx = egui::Context::default();
    let mut rows = Graph::new();
    let original = rows.add_node(card(45., 60.));
    let mut doc = ControlledHostDoc::new(rows);
    let mut left = FlowCanvasState::default().with_id_salt("left");
    let mut right = FlowCanvasState::default().with_id_salt("right");
    left.select_node(&doc, Some(original));
    for (frame, events) in [
        vec![],
        vec![Event::Copy],
        vec![Event::Paste("native text".into())],
        vec![],
        vec![
            key(Key::V, Modifiers::COMMAND, true),
            Event::Paste("native text".into()),
            key(Key::V, Modifiers::COMMAND, false),
            key(Key::D, Modifiers::COMMAND, true),
        ],
    ]
    .into_iter()
    .enumerate()
    {
        let out = run_frame(&ctx, raw_frame(frame as f64 * 0.1, events), |ui| {
            ui.columns(2, |columns| {
                let a = left.show(
                    &mut columns[0],
                    &mut doc,
                    &mut FlowCanvasCallbacks::new(&mut render),
                );
                let b = right.show(
                    &mut columns[1],
                    &mut doc,
                    &mut FlowCanvasCallbacks::new(&mut render),
                );
                assert_ne!(a.response.id, b.response.id);
                assert!(a.committed_receipts.is_empty());
                match frame {
                    0 => a.response.request_focus(),
                    1 => {
                        assert!(a.events.contains(&CanvasEvent::ClipboardCopied));
                        b.response.request_focus();
                    }
                    2 => {
                        assert!(b.changed && !a.changed && b.paste_request.is_none());
                        let [receipt] = b.committed_receipts.as_slice() else {
                            panic!("expected one paste")
                        };
                        assert_eq!(receipt.document_key(), doc.document_key());
                        assert_eq!(receipt.revisions, doc.rev);
                        assert_eq!(receipt.delta.added_nodes.len(), 1);
                        assert_ne!(receipt.delta.added_nodes[0], original);
                        assert!(doc.node(receipt.delta.added_nodes[0]).is_some());
                    }
                    3 => {
                        assert!(b.committed_receipts.is_empty());
                        let mut bindings = right.engine.profile().bindings;
                        bindings.host_shortcut_policy = HostShortcutPolicy::EmitEvent;
                        right.set_input_bindings(bindings);
                        b.response.request_focus();
                    }
                    _ => {
                        for shortcut in [HostShortcut::Paste, HostShortcut::Duplicate] {
                            assert!(b.events.contains(&CanvasEvent::ShortcutRequested(shortcut)));
                        }
                        assert!(b.committed_receipts.is_empty());
                    }
                }
            })
        });
        assert!(
            out.platform_output
                .commands
                .iter()
                .all(|command| !matches!(command, egui::OutputCommand::CopyText(_)))
        );
    }
    assert_eq!(doc.node_count(), 2);
}

#[test]
fn ending_an_edit_in_the_first_pane_preserves_sibling_composition() {
    let ctx = egui::Context::default();
    let mut rows = Graph::new();
    let id = rows.add_node(card(50., 70.));
    let mut doc = ControlledHostDoc::new(rows);
    let mut panes = ["left", "right"].map(|salt| {
        let mut pane = FlowCanvasState::default().with_id_salt(salt);
        pane.select_node(&doc, Some(id));
        pane.begin_edit(id);
        pane
    });
    let input = Event::Ime(egui::ImeEvent::Preedit {
        text: "输入".into(),
        active_range_chars: None,
    });
    run_frame(&ctx, raw_frame(0., vec![input]), |ui| {
        let mut owner = None;
        ui.columns(2, |columns| {
            for (column, pane) in columns.iter_mut().zip(&mut panes) {
                let mut editor =
                    |ui: &mut egui::Ui, _: &ControlledHostDoc, _: &mut NodeRenderContext<'_>| {
                        let edit = ui.text_edit_singleline(&mut String::new());
                        edit.request_focus();
                        owner = Some(edit.id);
                    };
                pane.show(column, &mut doc, &mut FlowCanvasCallbacks::new(&mut editor));
            }
        });
        assert!(owner.is_some() && ime_state(&ctx).active);
        panes[0].end_edit_with_policy(&ctx, EndEditFocusPolicy::Preserve);
        assert_eq!(ctx.memory(|m| m.focused()), owner);
        assert!(ime_state(&ctx).active);
    });
}

struct Chinese;
impl CanvasA11yFormatter for Chinese {
    fn format(&self, element: jellyflow::CanvasA11yElement<'_>) -> String {
        use jellyflow::CanvasA11yElement::*;
        match element {
            Canvas { total_nodes, .. } => format!("画布，共{total_nodes}项"),
            MiniMap { total_nodes, .. } => format!("缩略图，共{total_nodes}项"),
            Node { title, .. } => format!("节点{}", title.unwrap_or_default()),
            _ => jellyflow::default_a11y_label(element),
        }
    }
}

#[test]
fn localized_landmark_and_child_preview_reach_the_native_output() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut rows = Graph::new();
    rows.add_node(card(140., 190.));
    let mut doc = ControlledHostDoc::new(rows);
    let mut profile = CanvasProfile::mindmap();
    profile.drop.child_zone = ChildDropZoneMode::ExternalSideBadge {
        width_px: 88.,
        height_px: 26.,
        gap_px: 10.,
    };
    let mut canvas = FlowCanvasState::new(profile)
        .with_a11y_formatter(Chinese)
        .with_host_reduce_motion(true);
    crate::support::configure_minimap(&mut canvas, |m| m.placement = MiniMapPlacement::TopRight);
    canvas.appearance = canvas
        .appearance
        .with_drop_preview_labels(DropPreviewLabels {
            child: "添加子节点",
            detach: "分离",
        });
    let out = run_frame(&ctx, raw_frame(0., vec![]), |ui| {
        canvas.show(ui, &mut doc, &mut FlowCanvasCallbacks::new(&mut render));
    });
    let tree = out.platform_output.accesskit_update.unwrap().nodes;
    assert!(tree.iter().any(|(_, n)| n.label() == Some("画布，共1项")));
    assert!(tree.iter().any(|(_, n)| n.label() == Some("节点主题")));
    assert!(tree.iter().any(|(_, n)| n.label() == Some("缩略图，共1项")
        && n.role() == egui::Role::Group
        && n.bounds().is_some()));
    canvas.begin_external_drag(jellyflow_egui::ExternalDragPayload::new(
        "topic",
        "New topic",
    ));
    let at = pos2(180., 210.);
    step(
        &ctx,
        &mut canvas,
        &mut doc,
        0.1,
        vec![button(pos2(10., 10.), true), Event::PointerMoved(at)],
    );
    let out = run_frame(&ctx, raw_frame(0.2, vec![Event::PointerMoved(at)]), |ui| {
        canvas.show(ui, &mut doc, &mut FlowCanvasCallbacks::new(&mut render));
    });
    assert!(
        out.shapes
            .iter()
            .any(|s| matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()=="添加子节点"))
    );
}

#[test]
fn full_detail_wraps_before_auto_height_is_locked_for_both_simplified_levels() {
    let ctx = egui::Context::default();
    let mut rows = Graph::new();
    let mut sizing = NodeSizing::auto();
    sizing.width = AxisSize::range(Some(180.), Some(320.));
    let id = rows.add_node(card(40., 40.).with_sizing(sizing));
    let mut doc = ControlledHostDoc::new(rows);
    let mut canvas = FlowCanvasState::default().with_host_reduce_motion(true);
    assert!(canvas.appearance.lock_simplified_lod_size);
    run_frame(&ctx, raw_frame(0., vec![]), |ui| {
        let mut wrap = |ui: &mut egui::Ui, _: &ControlledHostDoc, n: &mut NodeRenderContext<'_>| {
            assert_eq!(n.lod(), NodeLod::Full);
            assert_eq!(ui.min_rect().width(), 180.);
            assert_eq!(ui.max_rect().width(), 320.);
            let label = ui.add(egui::Label::new("画布内容自动换行".repeat(20)).wrap());
            assert!(label.rect.height() > ui.text_style_height(&egui::TextStyle::Body) * 2.);
        };
        let response = canvas.show(ui, &mut doc, &mut FlowCanvasCallbacks::new(&mut wrap));
        assert!(response.measurement_delta.nodes.contains(&id));
        assert!(response.committed_receipts.is_empty());
    });
    let bounds = canvas.node_screen_bounds(&doc, id).unwrap();
    assert!((180.0..=320.0).contains(&bounds.width()));
    for (time, lod) in [(0.1, NodeLod::Compact), (0.2, NodeLod::Overview)] {
        canvas.set_node_lod_override(id, Some(lod));
        let mut called = false;
        run_frame(&ctx, raw_frame(time, vec![]), |ui| {
            let mut small =
                |ui: &mut egui::Ui, _: &ControlledHostDoc, n: &mut NodeRenderContext<'_>| {
                    called = true;
                    assert_eq!(n.lod(), lod);
                    assert_eq!(ui.min_rect(), n.rect);
                    assert_eq!(ui.clip_rect(), n.rect);
                    ui.allocate_exact_size(vec2(10., 12.), Sense::hover());
                };
            let response = canvas.show(ui, &mut doc, &mut FlowCanvasCallbacks::new(&mut small));
            assert!(response.measurement_delta.is_empty());
        });
        assert!(called);
        assert_eq!(canvas.node_screen_bounds(&doc, id), Some(bounds));
    }
}

#[test]
fn indicator_navigation_and_camera_commands_respect_motion_and_gesture_ownership() {
    let ctx = egui::Context::default();
    let mut rows = Graph::new();
    let root = rows.add_node(card(60., 120.));
    let far = rows.add_node(card(1300., 220.).with_branch_parent(root, 0));
    let mut doc = ControlledHostDoc::new(rows);
    let mut canvas = FlowCanvasState::default();
    canvas.set_offscreen_indicator_policy(OffscreenIndicatorPolicy::standard());
    step(&ctx, &mut canvas, &mut doc, 0., vec![]);
    step(
        &ctx,
        &mut canvas,
        &mut doc,
        0.1,
        vec![
            button(pos2(90., 140.), true),
            Event::PointerMoved(pos2(180., 170.)),
        ],
    );
    assert!(canvas.engine.has_active_gesture());
    canvas.cancel_active_gesture();
    assert!(!canvas.engine.has_active_gesture());
    step(
        &ctx,
        &mut canvas,
        &mut doc,
        0.2,
        vec![button(pos2(180., 170.), false)],
    );
    let pos = pos2(618., 240.);
    assert_eq!(
        canvas.pick_detail(&doc, pos).unwrap().part,
        CanvasPart::OffscreenIndicator {
            representative: far
        }
    );
    let click = step(
        &ctx,
        &mut canvas,
        &mut doc,
        0.3,
        vec![
            Event::PointerMoved(pos),
            button(pos, true),
            button(pos, false),
        ],
    );
    assert!(click.events.iter().any(|ev|matches!(ev,CanvasEvent::OffscreenIndicatorClicked{representative,..} if *representative==far)));
    assert!(canvas.is_camera_active() && !canvas.is_viewport_settling());
    canvas.set_host_reduce_motion(true);
    assert!(canvas.is_motion_disabled() && !canvas.is_camera_active());
    canvas.focus_node_with(
        &doc,
        far,
        FocusOptions::default().with_viewport_anchor(ViewportAnchor::new(0.22, 0.5)),
    );
    assert!(
        canvas
            .node_screen_bounds(&doc, far)
            .unwrap()
            .center()
            .distance(pos2(140.8, 240.))
            < 1.
    );
    canvas.set_host_reduce_motion(false);
    canvas.fit_subtree(&doc, root, Some(1), None, Some(ViewportTransition::SPRING));
    canvas.settle_animations();
    for id in [root, far] {
        assert!(
            egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(640., 480.))
                .contains_rect(canvas.node_screen_bounds(&doc, id).unwrap())
        );
    }
    assert!(
        canvas
            .export_svg(&doc, &SvgExportOptions::default())
            .contains("<svg")
    );
    let mut raw = raw_frame(0.4, vec![]);
    raw.screen_rect = Some(egui::Rect::from_min_size(
        egui::Pos2::ZERO,
        vec2(700., 480.),
    ));
    run_frame(&ctx, raw, |ui| {
        canvas.show(ui, &mut doc, &mut FlowCanvasCallbacks::new(&mut render));
    });
    assert!(canvas.is_viewport_settling() && !canvas.is_camera_active());
}

#[test]
fn unhandled_drop_falls_back_to_one_verified_splice_transaction() {
    let ctx = egui::Context::default();
    let mut rows = Graph::new();
    let left = rows.add_node(card(40., 200.));
    let right = rows.add_node(card(480., 200.));
    let middle = rows.add_node(card(260., 60.));
    let edge = rows.add_edge(Edge::between_nodes(left, right));
    let mut doc = ControlledHostDoc::new(rows);
    let expected = SpliceExpectation::new(
        doc.document_key(),
        &doc.edge(edge).unwrap(),
        middle,
        EdgeAnchor::default(),
        EdgeAnchor::default(),
    );
    let mut canvas = FlowCanvasState::new(CanvasProfile::shader_graph());
    let drop = pos2(300., 220.);
    step(&ctx, &mut canvas, &mut doc, 0., vec![]);
    step(
        &ctx,
        &mut canvas,
        &mut doc,
        0.05,
        vec![button(pos2(300., 80.), true)],
    );
    let mut calls = vec![];
    let mut receipts = vec![];
    for (time, event) in [
        (0.1, Event::PointerMoved(drop)),
        (0.15, button(drop, false)),
    ] {
        run_frame(&ctx, raw_frame(time, vec![event]), |ui| {
            let mut draw = render;
            let mut callbacks = FlowCanvasCallbacks::new(&mut draw);
            let mut fallback = |_: &mut ControlledHostDoc, _: &jellyflow::CanvasView, _| {
                DropCommitOutcome::Unhandled
            };
            let mut splice = |_: &ControlledHostDoc, id, node| {
                calls.push((id, node));
                Some((EdgeAnchor::default(), EdgeAnchor::default()))
            };
            callbacks.on_drop_handler = Some(&mut fallback);
            callbacks.edge_splice = Some(&mut splice);
            let response = canvas.show(ui, &mut doc, &mut callbacks);
            if time == 0.15 {
                assert!(response.drop_committed() && response.drop_handled());
            }
            receipts.extend(response.committed_receipts);
        });
    }
    assert_eq!(calls, [(edge, middle)]);
    assert_eq!(receipts.len(), 1);
    assert!(verify_splice_commit(&doc, &receipts[0], &expected));
    assert_eq!(doc.edge_count(), 2);
    assert_eq!(doc.node(middle).unwrap().pos, CanvasPoint::new(260., 200.));
}
