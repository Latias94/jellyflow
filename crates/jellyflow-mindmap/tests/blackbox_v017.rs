use jellyflow::*;
use jellyflow_layout::{LayoutGeometry, LayoutScratch};
use jellyflow_mindmap::*;

struct ControlledMindmapDoc {
    rows: Graph,
    rev: GraphRevisions,
    instance: u64,
}

delegate_graph_source!(impl for ControlledMindmapDoc => |this| &this.rows;
    overrides {
        fn instance_id(&self) -> Option<u64> { Some(self.instance) }
        fn revisions(&self) -> Option<GraphRevisions> { Some(self.rev) }
    }
);

impl ControlledMindmapDoc {
    fn new(rows: Graph) -> Self {
        Self {
            rows,
            instance: 71,
            rev: GraphRevisions::default(),
        }
    }

    fn commit(&mut self, batch: &ChangeBatch, created: &[PendingNodePlacement]) -> ApplyOutcome {
        if let Err(error) = batch.validate(self) {
            return ApplyOutcome::Rejected(error);
        }
        let mut draft = self.rows.clone();
        let mut delta = GraphDelta::default();
        for placement in created {
            delta
                .added_nodes
                .push(draft.add_node(placement.into_node(())));
        }
        let mut dirty = std::collections::BTreeSet::new();
        for change in &batch.changes {
            match change {
                GraphChange::MoveNodes(moves) => {
                    for &(id, pos) in moves {
                        draft.nodes.get_mut(&id).unwrap().pos = pos;
                        dirty.insert(id);
                    }
                    delta.geometry_changed = true;
                }
                GraphChange::ReparentBranch {
                    node,
                    parent,
                    sibling_order,
                    side,
                } => {
                    let row = draft.nodes.get_mut(node).unwrap();
                    row.branch_parent = *parent;
                    row.sibling_order = *sibling_order;
                    if let Some(side) = side {
                        row.branch_side = *side;
                    }
                    dirty.insert(*node);
                }
                GraphChange::SetContainer { node, container } => {
                    draft.nodes.get_mut(node).unwrap().container = *container;
                    dirty.insert(*node);
                }
                GraphChange::SetBranchOffset { node, offset } => {
                    draft.nodes.get_mut(node).unwrap().branch_offset = *offset;
                    dirty.insert(*node);
                }
                GraphChange::SetBranchSideLocked { node, locked } => {
                    draft.nodes.get_mut(node).unwrap().branch_side_locked = *locked;
                    dirty.insert(*node);
                }
                GraphChange::ReorderSiblings { ordered_nodes, .. } => {
                    for (order, id) in ordered_nodes.iter().enumerate() {
                        draft.nodes.get_mut(id).unwrap().sibling_order = order as i64;
                        dirty.insert(*id);
                    }
                }
                _ => panic!("Unexpected edit {change:?}"),
            }
        }
        draft.validate().unwrap();
        delta.dirty_nodes = dirty
            .into_iter()
            .filter(|id| !delta.added_nodes.contains(id))
            .collect();
        delta.hierarchy_changed = true;
        let base = self.rev;
        self.rows = draft;
        self.rev.topology += 1;
        self.rev.geometry += u64::from(delta.geometry_changed);
        ApplyOutcome::Applied(ChangeReceipt::from_transition(
            self.document_key(),
            base,
            self.rev,
            delta,
        ))
    }
}

impl GraphCommandTarget for ControlledMindmapDoc {
    fn apply_change_batch(&mut self, batch: &ChangeBatch) -> ApplyOutcome {
        self.commit(batch, &[])
    }
}

impl MindmapCommitTarget for ControlledMindmapDoc {
    fn commit_mindmap_plan(&mut self, plan: &MindmapPlan) -> ApplyOutcome {
        self.commit(&plan.into_stamped_batch(), &plan.create_nodes)
    }
}

fn pending(id: NodeId) -> PendingNodeSpec {
    let mut spec = PendingNodeSpec::new(id, CanvasSize::new(100., 80.));
    spec.sizing = NodeSizing::fixed_size(spec.size_hint);
    spec
}

fn card(x: f32) -> Node {
    Node::new("topic", CanvasPoint::new(x, 100.), ()).with_sizing(NodeSizing::fixed(100., 80.))
}

#[test]
fn branch_edits_commit_placement_and_reparenting_once() {
    let mut rows = Graph::new();
    let root = rows.add_node(card(100.));
    let mut doc = ControlledMindmapDoc::new(rows);
    let [a, b, wrap] = std::array::from_fn(|_| NodeId::new());
    let mut scratch = LayoutScratch::default();
    let side = Some(BranchSide::Right);
    for (id, cmd) in [
        (
            a,
            MindmapCommand::InsertChild {
                parent: root,
                new_node: pending(a),
                side,
            },
        ),
        (
            b,
            MindmapCommand::InsertSibling {
                anchor: a,
                position: SiblingPosition::After,
                new_node: pending(b),
                side,
            },
        ),
        (
            wrap,
            MindmapCommand::WrapSelection {
                targets: vec![a, b],
                parent: pending(wrap),
                side,
            },
        ),
    ] {
        let plan = plan_mindmap_command(
            &doc,
            &MindmapPolicy::default(),
            &LayoutGeometry::default(),
            &mut scratch,
            &cmd,
        )
        .unwrap();
        let base = doc.rev;
        assert!(plan.validate_for(&doc).is_ok());
        assert_eq!(
            plan.into_stamped_batch().expected_geometry_rev,
            Some(base.geometry)
        );
        assert!(doc.node(id).is_none());
        let ApplyOutcome::Applied(receipt) = apply_mindmap_plan_to(&mut doc, &plan) else {
            panic!("expected a commit")
        };
        assert_eq!(receipt.base_revisions, Some(base));
        assert_eq!(receipt.delta.added_nodes, [id]);
        // Wrapping creates a new root for the selection, even for former siblings.
        let expected_parent = (id != wrap).then_some(root);
        assert_eq!(doc.node(id).unwrap().branch_parent, expected_parent);
        assert!(matches!(
            plan.validate_for(&doc),
            Err(CommitError::StaleRevision { .. })
        ));
        assert!(matches!(
            apply_mindmap_plan_to(&mut doc, &plan),
            ApplyOutcome::Rejected(CommitError::StaleRevision { .. })
        ));
    }
    let mut kids = vec![];
    doc.for_each_branch_child(Some(wrap), &mut |id| kids.push(id));
    assert_eq!(kids, [a, b]);
    assert_eq!(doc.node_count(), 4);
}

#[test]
fn external_drop_clamps_the_center_to_the_expanded_frame_before_commit() {
    let mut rows = Graph::new();
    let bounds = CanvasRect::new(CanvasPoint::new(100., 100.), CanvasSize::new(300., 240.));
    let container =
        rows.add_node(Node::container_frame("group", bounds, ()).with_container_collapsed(true));
    let mut doc = ControlledMindmapDoc::new(rows);
    let mut view = CanvasView::new();
    view.sync_graph(&doc);
    view.set_view_layout_overrides(container, [(container, CanvasPoint::new(700., 400.))]);
    let mut request = DropRequest::new(
        DropPreview::new(DropIntent::InsideContainer { container }, None, None),
        vec![],
        vec![],
        CanvasPoint::default(),
        CanvasPoint::default(),
        Some("note".into()),
        ChangeBatch::default().with_geometry_stamp(DocumentStamp::of(&doc)),
    );
    request.drop_canvas_pos = Some(CanvasPoint::new(705., 410.));
    let id = NodeId::new();
    let mut spec = pending(id);
    spec.origin = (0.5, 0.5);
    let plan = plan_external_mindmap_drop(
        &doc,
        &view,
        &request,
        &MindmapPolicy::default(),
        &mut LayoutScratch::default(),
        Some(spec),
    )
    .unwrap();
    assert!(doc.node(id).is_none());
    assert!(matches!(
        apply_mindmap_plan_to(&mut doc, &plan),
        ApplyOutcome::Applied(_)
    ));
    let child = doc.node(id).unwrap();
    assert_eq!(child.container, Some(container));
    assert_eq!(child.pos, CanvasPoint::new(150., 140.));
    assert!(doc.node(container).unwrap().container_collapsed);
}

fn folded_tree() -> (ControlledMindmapDoc, NodeId, NodeId, NodeId) {
    let mut rows = Graph::new();
    let root = rows.add_node(card(40.));
    // Keep a second subtree folded so opening the first still requires compaction.
    let child = |x, parent, order| {
        card(x)
            .with_branch_parent(parent, order)
            .with_branch_side(BranchSide::Right)
    };
    let branch = rows.add_node(child(600., root, 0).with_collapsed(true));
    let sibling = rows.add_node(child(900., root, 1).with_collapsed(true));
    rows.add_node(child(1200., sibling, 0));
    let target = rows.add_node(child(2400., branch, 0));
    (ControlledMindmapDoc::new(rows), root, branch, target)
}

#[test]
fn two_phase_compact_reveal_and_return_preserve_frame_and_settle_signals() {
    let (doc, root, branch, target) = folded_tree();
    let policy = MindmapPolicy::default();
    let mut scratch = LayoutScratch::default();
    let mut engine = CanvasEngine::default();
    let mount = engine.begin_frame(&doc, ViewSize::new(320., 220.));
    engine.finish_frame(&doc, mount, []);
    engine.select_node(&doc, Some(root));
    let initial = engine.viewport();
    let mut stack = RevealReturnStack::default();
    let options = RevealOptions::default().with_restore_selection(true);
    let (plan, reveal) = reveal_node_compacted(
        &doc,
        &mut engine,
        &policy,
        &mut scratch,
        target,
        options,
        Some(ViewportTransition::FAST),
    )
    .unwrap()
    .unwrap();
    assert_eq!(plan.unfolded_ancestors, [branch]);
    assert!(engine.view().is_node_effectively_visible(target));
    assert!(reveal.redraw && reveal.needs_visual_frame);
    assert_eq!(reveal.needs_visual_frame, engine.needs_visual_frame());
    assert!(
        !reveal
            .events
            .iter()
            .any(|event| matches!(event, CanvasEvent::ViewportSettled(_)))
    );
    let settled = engine.settle_animations();
    assert!(
        settled
            .events
            .iter()
            .any(|event| matches!(event, CanvasEvent::ViewportSettled(_)))
    );
    assert_eq!(engine.viewport(), plan.target_viewport);
    stack.push(plan.restore, root);
    engine.select_node(&doc, Some(target));
    let animated = CompactionOptions::new(true);
    let (back, payload) = pop_reveal_return_compacted(
        &mut stack,
        &doc,
        &mut engine,
        &policy,
        &mut scratch,
        animated,
        Some(ViewportTransition::FAST),
    )
    .unwrap()
    .unwrap();
    assert_eq!(payload, root);
    assert!(stack.is_empty() && back.needs_visual_frame && back.redraw);
    assert!(
        !back
            .events
            .iter()
            .any(|event| matches!(event, CanvasEvent::ViewportSettled(_)))
    );
    assert!(engine.view().is_collapsed(branch));
    assert!(engine.view().selection().nodes.contains(&root));
    assert!(
        engine
            .settle_animations()
            .events
            .iter()
            .any(|event| matches!(event, CanvasEvent::ViewportSettled(_)))
    );
    assert_eq!(engine.viewport(), initial);
    let effects = toggle_fold_compacted_with_effects(
        &doc,
        &mut engine,
        &policy,
        &mut scratch,
        branch,
        animated,
    )
    .unwrap();
    assert_eq!(
        effects
            .events
            .iter()
            .filter(|event| **event
                == CanvasEvent::NodeFoldToggled {
                    node: branch,
                    collapsed: false,
                    view_local: true
                })
            .count(),
        1
    );
    assert_eq!(effects.wake, Some(engine.wake_demand()));
    assert_eq!(effects.needs_visual_frame, engine.needs_visual_frame());
    assert!(doc.node(branch).unwrap().collapsed);
}

#[test]
fn immediate_compaction_reports_the_final_camera_in_both_directions() {
    let (doc, _, _, target) = folded_tree();
    let mut engine = CanvasEngine::default();
    let size = ViewSize::new(320., 220.);
    let mount = engine.begin_frame(&doc, size);
    engine.finish_frame(&doc, mount, []);
    let start = engine.viewport();
    let policy = MindmapPolicy::default();
    let mut scratch = LayoutScratch::default();
    let options = RevealOptions::default();
    let first = engine
        .plan_reveal(&doc, RevealTarget::Node(target), size, options)
        .unwrap();
    let (plan, reveal) = reveal_node_compacted(
        &doc,
        &mut engine,
        &policy,
        &mut scratch,
        target,
        options,
        None,
    )
    .unwrap()
    .unwrap();
    assert_ne!(first.target_viewport, plan.target_viewport);
    assert_eq!(engine.viewport(), plan.target_viewport);
    assert!(
        matches!(reveal.events.iter().rev().find(|e| matches!(e, CanvasEvent::ViewportSettled(_))), Some(CanvasEvent::ViewportSettled(s)) if s.viewport == plan.target_viewport)
    );
    let mut stack = RevealReturnStack::default();
    stack.push(plan.restore, ());
    let (back, ()) = pop_reveal_return_compacted(
        &mut stack,
        &doc,
        &mut engine,
        &policy,
        &mut scratch,
        CompactionOptions::new(true),
        None,
    )
    .unwrap()
    .unwrap();
    assert_eq!(engine.viewport(), start);
    assert!(
        matches!(back.events.iter().rev().find(|e| matches!(e, CanvasEvent::ViewportSettled(_))), Some(CanvasEvent::ViewportSettled(s)) if s.viewport == start)
    );
    assert_eq!(back.needs_visual_frame, engine.needs_visual_frame());
}

#[test]
fn controlled_plan_creates_moves_and_keeps_the_displayed_anchor_stable() {
    let mut rows = Graph::new();
    let root = rows.add_node(card(100.));
    let mut doc = ControlledMindmapDoc::new(rows);
    let mut engine = CanvasEngine::new(CanvasProfile::mindmap());
    engine.sync(&doc);
    let child = NodeId::new();
    let mut plan = plan_mindmap_command(
        &doc,
        &MindmapPolicy::default(),
        &LayoutGeometry::from_view(&doc, engine.view()),
        &mut LayoutScratch::default(),
        &MindmapCommand::InsertChild {
            parent: root,
            new_node: pending(child),
            side: Some(BranchSide::Right),
        },
    )
    .unwrap();
    let initial = engine.presented_pos(root).unwrap();
    let delta = CanvasPoint::new(25., 40.);
    plan.anchor_node = Some(root);
    plan.anchor_world_delta = delta;
    plan.changes
        .push(GraphChange::MoveNodes(vec![(root, initial + delta)]));
    let camera = engine.viewport();
    let report = apply_mindmap_plan_to_engine(&mut engine, &mut doc, &plan, true);
    let ApplyOutcome::Applied(receipt) = &report.apply_outcome else {
        panic!("{report:?}");
    };
    assert_eq!(receipt.delta.added_nodes, [child]);
    assert_eq!(doc.rev.topology, 1);
    assert_eq!(doc.node(child).unwrap().branch_parent, Some(root));
    assert_eq!(doc.node(root).unwrap().pos, initial + delta);
    assert_eq!(engine.presented_pos(root), Some(initial + delta));
    assert_eq!(engine.viewport().pan, camera.pan - delta);
    assert_eq!(report.anchor_world_delta, delta);
    assert_eq!(report.next_selection, Some(child));
    assert_eq!(report.edit_target, Some(child));
    assert!(engine.view().selection().nodes.contains(&child));
    assert_eq!(engine.editing_node(), Some(child));
    assert!(engine.is_layout_animating());
    assert_eq!(report.effects.wake, Some(engine.wake_demand()));
    assert_eq!(report.effects.apply_outcomes, [report.apply_outcome]);
    let stale = apply_mindmap_plan_to_engine(&mut engine, &mut doc, &plan, true);
    let wake = engine.wake_demand();
    assert_eq!(stale.effects.rejections().count(), 1);
    assert_eq!(stale.effects.cursor, None);
    assert_eq!(stale.effects.wake, Some(wake));
    assert_eq!(stale.effects.needs_tick, wake.needs_tick());
    assert_eq!(stale.effects.needs_visual_frame, wake.needs_visual_frame());
    assert_eq!(doc.rev.topology, 1);
    assert_eq!(engine.viewport().pan, camera.pan - delta);
}

#[test]
fn store_commit_preserves_multi_selection_and_compensates_only_displayed_movement() {
    let mut rows: Graph = Graph::new();
    let root = rows.add_node(card(0.));
    let mut store = GraphStore::new(rows);
    let mut engine = CanvasEngine::new(CanvasProfile::mindmap());
    engine.sync(&store);
    engine.set_view_layout_overrides(root, [(root, CanvasPoint::new(150., 20.))], false);
    let child = NodeId::new();
    let mut plan = plan_mindmap_command(
        &store,
        &MindmapPolicy::default(),
        &LayoutGeometry::default(),
        &mut LayoutScratch::default(),
        &MindmapCommand::InsertChild {
            parent: root,
            new_node: pending(child),
            side: None,
        },
    )
    .unwrap();
    plan.next_selection = Some(vec![child, root]);
    plan.anchor_node = Some(root);
    plan.anchor_world_delta = CanvasPoint::new(100., 0.);
    plan.changes.push(GraphChange::MoveNodes(vec![(
        root,
        CanvasPoint::new(100., 100.),
    )]));
    let camera = engine.viewport();
    let report = apply_mindmap_plan_to_engine(&mut engine, &mut store, &plan, false);
    assert_eq!(report.effects.committed_receipts().count(), 1);
    assert_eq!(engine.viewport(), camera);
    assert_eq!(engine.view().selection().nodes.len(), 2);
    assert!(store.undo());
    assert!(store.node(child).is_none());
    assert_eq!(store.node(root).unwrap().pos.x, 0.);
    assert!(!store.can_undo());
}
