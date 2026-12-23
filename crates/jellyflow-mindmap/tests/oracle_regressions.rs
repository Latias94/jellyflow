//! Deterministic public-API scenarios shared by native and immediate-mode hosts.
use BranchLayoutMode as Mode;
use BranchSide::{Auto, Left, Right};
use MindmapCommand as Cmd;
use jellyflow::*;
use jellyflow_layout::{LayoutGeometry, LayoutScratch};
use jellyflow_mindmap::*;
use std::cell::Cell;

#[path = "oracle_regressions/audit.rs"]
mod audit;
#[path = "oracle_regressions/compaction.rs"]
mod compaction;
#[path = "oracle_regressions/folds.rs"]
mod folds;
#[path = "oracle_regressions/placement.rs"]
mod placement;
#[path = "oracle_regressions/reflow.rs"]
mod reflow;
#[path = "oracle_regressions/study.rs"]
mod study;
#[path = "oracle_regressions/summaries.rs"]
mod summaries;
#[path = "oracle_regressions/theme.rs"]
mod theme;
#[path = "oracle_regressions/type_closure.rs"]
mod type_closure;

fn id(i: u64) -> NodeId {
    NodeId::from_u64(i)
}
fn card(i: u64, p: u64, side: BranchSide) -> Node {
    let mut n = Node::new("card", CanvasPoint::new(300. + i as f32, 230.), ())
        .with_id(id(i))
        .with_fixed_size(CanvasSize::new(100., 80.));
    n.branch_parent = (p != 0).then(|| id(p));
    n.branch_side = side;
    n.sibling_order = i as i64 * 10;
    n
}
fn graph(nodes: impl IntoIterator<Item = Node>) -> Graph {
    let mut g = Graph::with_id(GraphId::from_u128(104));
    for n in nodes {
        g.add_node(n);
    }
    g
}
fn spec(i: u64) -> PendingNodeSpec {
    PendingNodeSpec::new(id(i), CanvasSize::new(100., 80.))
}
fn children(s: &dyn GraphSource, p: u64) -> Vec<NodeId> {
    let mut out = vec![];
    s.for_each_branch_child((p != 0).then(|| id(p)), &mut |n| out.push(n));
    out
}
fn tidy() -> Cmd {
    Cmd::TidyAllForest {
        clear_manual_offsets: false,
        rebalance_wings: false,
    }
}
fn apply(s: &mut GraphStore, c: &Cmd) -> ApplyOutcome {
    apply_mindmap_command(
        s,
        &MindmapPolicy::default(),
        &LayoutGeometry::default(),
        &mut LayoutScratch::default(),
        c,
        |_| Node::new("topic", CanvasPoint::default(), ()),
    )
    .unwrap()
}
fn check(s: &mut GraphStore, c: Cmd) -> MindmapPlan {
    let before = s.graph().clone();
    let plan = plan_mindmap_command(
        s,
        &MindmapPolicy::default(),
        &LayoutGeometry::default(),
        &mut LayoutScratch::default(),
        &c,
    )
    .unwrap();
    assert_eq!(s.graph(), &before);
    assert_eq!(plan.base_revisions, GraphSource::revisions(s));
    assert_eq!(
        plan,
        serde_json::from_slice::<MindmapPlan>(&serde_json::to_vec(&plan).unwrap()).unwrap()
    );
    let replay: Cmd = serde_json::from_slice(&serde_json::to_vec(&c).unwrap()).unwrap();
    assert_eq!(c, replay);
    let result = apply(s, &replay);
    assert!(matches!(
        result,
        ApplyOutcome::Applied(_) | ApplyOutcome::Noop
    ));
    for (&node, &pos) in &plan.preview_positions {
        assert_eq!(pos, s.node(node).unwrap().pos);
    }
    for p in &plan.create_nodes {
        let n = s.node(p.spec.id).unwrap();
        assert_eq!(
            (
                p.pos,
                p.branch_parent,
                p.sibling_order,
                p.branch_side,
                p.branch_side_locked,
                p.branch_connector,
                p.branch_summary.as_ref(),
            ),
            (
                n.pos,
                n.branch_parent,
                n.sibling_order,
                n.branch_side,
                n.branch_side_locked,
                n.branch_connector,
                n.branch_summary,
            )
        );
    }
    plan
}
fn request(ids: &[u64], intent: DropIntent) -> DropRequest {
    let roots: Vec<_> = ids.iter().copied().map(id).collect();
    DropRequest::new(
        DropPreview::new(intent, None, None),
        roots.clone(),
        roots,
        CanvasPoint::default(),
        CanvasPoint::default(),
        None,
        ChangeBatch::default(),
    )
}
fn sibling(parent: u64, before: u64, after: u64, side: Option<BranchSide>) -> DropIntent {
    DropIntent::InsertSibling {
        parent: Some(id(parent)),
        before_node: (before != 0).then(|| id(before)),
        after_node: (after != 0).then(|| id(after)),
        side,
        sibling_order: -100,
        indicator_start: Default::default(),
        indicator_end: Default::default(),
    }
}
fn drop_commit(s: &mut GraphStore, r: DropRequest) -> DropCommitOutcome {
    handle_mindmap_drop(
        s,
        &MindmapPolicy::default(),
        &LayoutGeometry::default(),
        &mut LayoutScratch::default(),
        r,
        |_, _| unreachable!(),
        |_| None,
    )
}
fn pos(s: &GraphStore, i: u64) -> CanvasPoint {
    s.node(id(i)).unwrap().pos
}
fn undo(s: &mut GraphStore, g: &Graph) {
    assert!(s.undo());
    assert_eq!(s.graph(), g);
}

#[test]
fn cross_wing_sibling_preserves_hidden_and_opposite_records_and_undo() {
    let mut hidden = card(4, 1, Left);
    hidden.hidden = true;
    let g = graph([
        card(1, 0, Auto),
        card(2, 1, Left),
        card(3, 1, Right),
        hidden,
        card(5, 1, Left),
        card(6, 1, Right),
    ]);
    let mut s = GraphStore::new(g.clone());
    assert_eq!(
        document_slot(&s, Some(id(1)), Some(Left), Some(id(2)), Some(id(5))),
        3
    );
    check(
        &mut s,
        Cmd::Drop(request(&[6], sibling(1, 2, 5, Some(Left)))),
    );
    let moved = s.node(id(6)).unwrap();
    assert!(moved.branch_side_locked);
    assert_eq!(moved.branch_side, Left);
    assert!(moved.pos.x < pos(&s, 1).x);
    assert_eq!(children(&s, 1), [2, 3, 4, 6, 5].map(id));
    undo(&mut s, &g);
    assert!(!s.can_undo());
    check(
        &mut s,
        Cmd::MoveSibling {
            node: id(2),
            direction: SiblingDirection::Next,
        },
    );
    assert_eq!(children(&s, 1), [5, 3, 4, 2, 6].map(id));
}
#[test]
fn vertical_and_mixed_sections_obey_growth_and_order() {
    for mode in [Mode::TopDown, Mode::BottomUp] {
        for mixed in [true, false] {
            let mut nodes = vec![
                card(1, 0, Auto),
                card(2, 1, Right),
                card(3, 0, Auto),
                card(4, 0, Auto),
            ];
            let p = if mixed { 2 } else { 1 };
            nodes[p - 1].branch_layout = Some(mode);
            let mut s = GraphStore::new(graph(nodes));
            check(
                &mut s,
                Cmd::Drop(request(
                    &[3],
                    DropIntent::AsChild {
                        parent: id(p as u64),
                        side: Auto,
                    },
                )),
            );
            check(
                &mut s,
                Cmd::Drop(request(&[4], sibling(p as u64, 0, 3, None))),
            );
            assert!(pos(&s, 4).x < pos(&s, 3).x);
            assert_eq!(pos(&s, 4).y > pos(&s, p as u64).y, mode == Mode::TopDown);
        }
    }
}
#[test]
fn local_insert_and_size_anchor_never_move_another_tree_or_flip_auto_wings() {
    let g = graph([
        card(1, 0, Auto),
        card(2, 1, Auto),
        card(3, 1, Auto),
        card(7, 0, Auto),
        card(8, 7, Auto),
    ]);
    let mut s = GraphStore::new(g.clone());
    let p = check(
        &mut s,
        Cmd::InsertChild {
            parent: id(1),
            new_node: spec(4),
            side: None,
        },
    );
    assert_eq!(p.affected_roots, [id(1)]);
    assert_eq!(p.edit_target, Some(id(4)));
    let wings = |s: &GraphStore| {
        [2, 3, 4].map(|i| {
            let n = s.node(id(i)).unwrap();
            assert_ne!(n.branch_side, Auto);
            assert!(!n.branch_side_locked);
            n.branch_side
        })
    };
    let before = wings(&s);
    let anchor = pos(&s, 4);
    let mut geometry = LayoutGeometry::default();
    geometry
        .node_sizes
        .insert(id(4), CanvasSize::new(100., 240.));
    apply_mindmap_command(
        &mut s,
        &MindmapPolicy::default(),
        &geometry,
        &mut LayoutScratch::default(),
        &Cmd::ReflowOnSizeChange {
            changed_nodes: vec![id(4)],
            anchor: Some(id(4)),
        },
        |_| unreachable!(),
    )
    .unwrap();
    assert_eq!(wings(&s), before);
    assert_eq!(pos(&s, 4), anchor);
    for i in [7, 8] {
        assert_eq!(pos(&s, i) - g.nodes[&id(i)].pos, CanvasPoint::default());
    }
}
#[test]
fn blank_drag_top_level_offsets_survive_reflow_and_tidy() {
    let mut s = GraphStore::new(graph([
        card(1, 0, Auto),
        card(2, 1, Right),
        card(3, 2, Auto),
        card(4, 3, Auto),
    ]));
    apply(&mut s, &tidy());
    for root in [2, 3] {
        let g = s.graph().clone();
        let delta = CanvasPoint::new(21., -37.);
        let mut r = request(
            &[root, root + 1],
            DropIntent::Canvas {
                pos: CanvasPoint::default(),
            },
        );
        r.drag_delta = delta;
        check(&mut s, Cmd::Drop(r));
        assert_eq!(pos(&s, root + 1), g.nodes[&id(root + 1)].pos + delta);
        assert_eq!(s.node(id(root)).unwrap().branch_offset, delta);
        assert_eq!(
            s.node(id(root + 1)).unwrap().branch_offset,
            CanvasPoint::default()
        );
        assert_eq!(apply(&mut s, &tidy()), ApplyOutcome::Noop);
        undo(&mut s, &g);
        assert!(s.redo());
    }
    check(
        &mut s,
        Cmd::TidySubtree {
            root: id(2),
            clear_manual_offsets: true,
            rebalance_wings: false,
        },
    );
    for i in [2, 3] {
        assert_eq!(s.node(id(i)).unwrap().branch_offset, CanvasPoint::default());
    }
}
#[test]
fn fold_compaction_is_local_to_one_window() {
    let mut s = GraphStore::new(graph([
        card(1, 0, Auto),
        card(2, 1, Right),
        card(3, 1, Right),
        card(4, 2, Auto),
        card(5, 2, Auto),
        card(6, 2, Auto),
        card(7, 3, Auto),
        card(8, 3, Auto),
    ]));
    apply(&mut s, &tidy());
    let rev = s.revisions();
    let mut a = CanvasView::default();
    a.sync_graph(&s);
    let b = a.clone();
    a.set_view_collapsed(&s, id(2), Some(true));
    let compact = |v| {
        compact_view_for_fold(
            &s,
            v,
            &MindmapPolicy::default(),
            id(1),
            &mut LayoutScratch::default(),
        )
        .unwrap()
    };
    let first = compact(&a);
    let second = compact(&b);
    assert!(!first.contains_key(&id(4)));
    assert!(second.contains_key(&id(4)));
    assert!(first[&id(3)].y - first[&id(2)].y < second[&id(3)].y - second[&id(2)].y);
    assert_eq!(second[&id(3)], pos(&s, 3));
    a.set_view_layout_overrides(id(1), first);
    assert_ne!(a.view_resting_pos(id(3)), b.view_resting_pos(id(3)));
    assert_eq!(s.revisions(), rev);
    assert!(!b.is_collapsed(id(2)));
}
#[test]
fn collector_stays_flat_and_discards_stale_cursors() {
    let mut s = GraphStore::new(graph([card(1, 0, Auto), card(2, 1, Left)]));
    let mut target = CollectorTarget::new(id(2));
    target.fallback_root = Some(id(1));
    let policy = MindmapPolicy::default();
    for i in 3..13 {
        let c = target.next_command(&s, &policy, spec(i)).unwrap();
        check(&mut s, c);
        target.after_sibling = Some(id(i));
    }
    assert_eq!(children(&s, 2), (3..13).map(id).collect::<Vec<_>>());
    check(
        &mut s,
        Cmd::DetachToRoot {
            nodes: vec![id(12)],
        },
    );
    assert_eq!(target.resolve(&s, &policy).unwrap().after_sibling, None);
    target.after_sibling = Some(id(11));
    check(
        &mut s,
        Cmd::Delete {
            nodes: vec![id(11)],
            mode: BranchDeleteMode::DeleteSubtree,
        },
    );
    assert_eq!(target.resolve(&s, &policy).unwrap().index, 8);
    check(
        &mut s,
        Cmd::Delete {
            nodes: vec![id(2)],
            mode: BranchDeleteMode::DeleteSubtree,
        },
    );
    assert_eq!(target.resolve(&s, &policy).unwrap().parent, id(1));
    target.fallback_root = None;
    assert!(target.resolve(&s, &policy).is_none());
}
#[test]
fn arrows_follow_wing_axis_and_visible_outline() {
    use ArrowDirection as D;
    for mode in [
        Mode::Bilateral,
        Mode::TopDown,
        Mode::BottomUp,
        Mode::IndentOutline,
    ] {
        let s = GraphStore::new(graph([
            card(1, 0, Auto).with_branch_layout(mode),
            card(2, 1, Left),
            card(3, 1, Right),
            card(4, 1, Left),
            card(5, 2, Auto),
            card(6, 3, Auto),
        ]));
        let mut view = CanvasView::default();
        view.sync_graph(&s);
        let nav = |i, d, j| {
            assert_eq!(
                navigate_branch(&s, &view, &MindmapPolicy::default(), id(i), d),
                Some(id(j))
            )
        };
        match mode {
            Mode::Bilateral => {
                nav(1, D::Left, 2);
                nav(1, D::Right, 3);
                nav(2, D::Right, 1);
                nav(2, D::Left, 5);
                nav(2, D::Down, 4);
                nav(4, D::Up, 2);
                nav(3, D::Right, 6);
                nav(3, D::Left, 1);
            }
            Mode::IndentOutline => {
                nav(5, D::Down, 3);
                nav(3, D::Up, 5);
                nav(2, D::Right, 5);
                nav(5, D::Left, 2);
            }
            _ => {
                let (out, back) = if mode == Mode::TopDown {
                    (D::Down, D::Up)
                } else {
                    (D::Up, D::Down)
                };
                nav(1, out, 2);
                nav(2, back, 1);
                nav(2, D::Right, 3);
                nav(3, D::Left, 2);
            }
        }
    }
}
#[test]
fn ime_and_inline_edit_precede_graph_keys() {
    use FocusScope::*;
    use LogicalKey::*;
    use MindmapKeyIntent as I;
    let key = |k| KeySample::new(k, Default::default());
    for k in [Enter, Escape, Delete] {
        for scope in [
            CanvasNode,
            OutlineRow,
            InlineTextEdit {
                ime_composing: false,
            },
        ] {
            assert_eq!(
                resolve_mindmap_key(scope, key(k).with_composing(true)),
                None
            );
        }
        assert_eq!(
            resolve_mindmap_key(
                InlineTextEdit {
                    ime_composing: true
                },
                key(k)
            ),
            None
        );
    }
    assert_eq!(
        resolve_mindmap_key(
            InlineTextEdit {
                ime_composing: false
            },
            key(Escape)
        ),
        Some(I::ExitEdit)
    );
    assert_eq!(
        resolve_mindmap_key(CanvasNode, key(Tab)),
        Some(I::InsertChild)
    );
    assert_eq!(resolve_mindmap_key(OutlineRow, key(Tab)), Some(I::Indent));
    assert_eq!(
        resolve_mindmap_key(CanvasNode, key(Escape)),
        Some(I::CancelDragOrClearSelection)
    );
}

const SCREEN: ViewSize = ViewSize::new(1000., 800.);
fn pointer(x: f32, y: f32) -> PointerSample {
    PointerSample::new(
        ViewPoint::new(x, y),
        PointerButton::Left,
        Default::default(),
        SCREEN,
        0.,
        1,
    )
}
fn context() -> InputContext {
    let mut c = InputContext::default();
    c.has_keyboard_focus = true;
    c
}
#[test]
fn derived_delete_and_cut_detach_without_regrowth() {
    let mut a = card(1, 0, Auto);
    a.pos = CanvasPoint::new(100., 160.);
    let mut b = card(2, 1, Right);
    b.pos = CanvasPoint::new(400., 160.);
    let g = graph([a, b]);
    for cut in [false, true] {
        let mut s = GraphStore::new(g.clone());
        let mut engine = CanvasEngine::new(CanvasProfile::mindmap_derived());
        let mount = engine.begin_frame(&s, SCREEN);
        engine.finish_frame(&s, mount, []);
        let mut send = |input| engine.dispatch(&mut s, input, context());
        let effects = if cut {
            engine.set_tool_mode(ToolMode::Cut);
            engine.dispatch(
                &mut s,
                CanvasInput::PointerDown(pointer(300., 100.)),
                context(),
            );
            engine.dispatch(
                &mut s,
                CanvasInput::PointerMove(pointer(300., 300.)),
                context(),
            );
            engine.dispatch(
                &mut s,
                CanvasInput::PointerUp(pointer(300., 300.)),
                context(),
            )
        } else {
            send(CanvasInput::PointerDown(pointer(300., 200.)));
            send(CanvasInput::PointerUp(pointer(300., 200.)));
            send(CanvasInput::Key(KeySample::new(
                LogicalKey::Delete,
                Default::default(),
            )))
        };
        assert!(
            effects
                .events
                .iter()
                .any(|e| matches!(e,CanvasEvent::BranchesDetached{nodes} if nodes==&[id(2)]))
        );
        assert_eq!(s.node(id(2)).unwrap().branch_parent, None);
        assert_eq!(apply(&mut s, &tidy()), ApplyOutcome::Noop);
        let mount = engine.begin_frame(&s, SCREEN);
        engine.finish_frame(&s, mount, []);
        assert!(engine.view().structural_route(id(2)).is_none());
        undo(&mut s, &g);
    }
}
#[test]
fn stationary_ghost_escape_and_release_are_exact() {
    let mut a = card(1, 0, Auto);
    a.pos = CanvasPoint::new(200., 200.);
    let mut b = card(2, 1, Right);
    b.pos = CanvasPoint::new(400., 200.);
    let mut moving = card(3, 0, Auto);
    moving.pos = CanvasPoint::new(100., 100.);
    let g = graph([a, b, moving]);
    for cancel in [true, false] {
        let mut s = GraphStore::new(g.clone());
        let rev = s.revisions();
        let mut engine = CanvasEngine::new(CanvasProfile::mindmap());
        engine.dispatch(
            &mut s,
            CanvasInput::PointerDown(pointer(150., 140.)),
            context(),
        );
        let mut callbacks = vec![];
        let end = pointer(440., 202.);
        for i in 0..100 {
            let input = if i % 10 == 0 {
                CanvasInput::PointerMove(end)
            } else {
                CanvasInput::Tick { dt_secs: 1. / 60. }
            };
            engine.dispatch_with_handlers(
                &mut s,
                input,
                context(),
                |s, v, p, roots| {
                    let positions = plan_ghost_slot(
                        s,
                        v,
                        &MindmapPolicy::default(),
                        p,
                        roots,
                        &mut LayoutScratch::default(),
                    )
                    .unwrap();
                    callbacks.push(positions.clone());
                    Some(positions)
                },
                |_, _, _| unreachable!("preview never commits"),
            );
            assert_eq!(engine.drop_probe_pos(id(2)), Some(g.nodes[&id(2)].pos));
        }
        assert_eq!(callbacks.len(), 1);
        let preview = &callbacks[0];
        assert_ne!(preview[&id(2)], pos(&s, 2));
        assert_eq!(s.revisions(), rev);
        if cancel {
            engine.dispatch(
                &mut s,
                CanvasInput::Key(KeySample::new(LogicalKey::Escape, Default::default())),
                context(),
            );
            assert_eq!(s.revisions(), rev);
            assert!(!s.can_undo());
            assert!(engine.view().drag_preview_overrides().is_empty());
        } else {
            let before = engine.capture_layout_rect_snapshot(&s);
            let mut committed = None;
            let effects = engine.dispatch_with_drop_handler(
                &mut s,
                CanvasInput::PointerUp(end),
                context(),
                |store, view, request| {
                    assert_eq!(view.view_resting_pos(id(3)), Some(pos(store, 3)));
                    let (outcome, plan) = jellyflow_mindmap::handle_mindmap_drop_detailed(
                        store,
                        &MindmapPolicy::default(),
                        view,
                        &mut LayoutScratch::default(),
                        request,
                        |_, _| unreachable!(),
                        |_| None,
                    );
                    committed = plan;
                    outcome
                },
            );
            let report = jellyflow_mindmap::MindmapCommitReport::after_drop(
                &mut engine,
                &s,
                &committed.unwrap(),
                effects,
                Some(before),
            )
            .unwrap();
            assert_eq!(report.next_selection, Some(id(3)));
            assert_eq!(report.effects.committed_receipts().count(), 1);
            assert_eq!(report.effects.wake, Some(engine.wake_demand()));
            let effects = report.effects;
            assert!(
                effects
                    .events
                    .iter()
                    .any(|e| matches!(e, CanvasEvent::DropCommitted { .. }))
            );
            for (&n, &p) in preview {
                assert_eq!(s.node(n).unwrap().pos, p);
            }
            undo(&mut s, &g);
        }
    }
}

struct Meter<'a> {
    store: &'a GraphStore,
    reads: Cell<usize>,
    node_reads: Cell<usize>,
    scans: Option<Cell<usize>>,
}
impl<'a> Meter<'a> {
    fn new(store: &'a GraphStore) -> Self {
        Self {
            store,
            reads: Cell::new(0),
            node_reads: Cell::new(0),
            scans: None,
        }
    }
}
impl GraphSource for Meter<'_> {
    fn instance_id(&self) -> Option<u64> {
        self.store.instance_id()
    }
    fn source_id(&self) -> GraphId {
        self.store.source_id()
    }
    fn revisions(&self) -> Option<GraphRevisions> {
        GraphSource::revisions(self.store)
    }
    fn index_capabilities(&self) -> GraphIndexCapabilities {
        if self.scans.is_some() {
            GraphIndexCapabilities::NONE
        } else {
            self.store.index_capabilities()
        }
    }
    fn node(&self, id: NodeId) -> Option<NodeFacts<'_>> {
        self.node_reads.set(self.node_reads.get() + 1);
        self.store.node(id)
    }
    fn for_each_node(&self, f: &mut dyn FnMut(NodeFacts<'_>)) {
        let scans = self.scans.as_ref().expect("unexpected full node scan");
        scans.set(scans.get() + 1);
        self.store.for_each_node(f);
    }
    fn for_each_branch_child(&self, id: Option<NodeId>, f: &mut dyn FnMut(NodeId)) {
        assert!(self.scans.is_none(), "unexpected unindexed child lookup");
        self.store.for_each_branch_child(id, f);
    }
    fn for_each_branch_summary_child(&self, id: NodeId, f: &mut dyn FnMut(NodeId)) {
        assert!(self.scans.is_none(), "unexpected unindexed summary lookup");
        self.store.for_each_branch_summary_child(id, f);
    }
    fn for_each_summary_for_target(&self, id: NodeId, f: &mut dyn FnMut(NodeId)) {
        assert!(self.scans.is_none(), "unexpected unindexed target lookup");
        self.store.for_each_summary_for_target(id, f);
    }
    fn for_each_container_child(&self, id: NodeId, f: &mut dyn FnMut(NodeId)) {
        assert!(
            self.scans.is_none(),
            "unexpected unindexed container lookup"
        );
        self.store.for_each_container_child(id, f);
    }
    fn edge(&self, id: EdgeId) -> Option<EdgeFacts<'_>> {
        self.reads.set(self.reads.get() + 1);
        self.store.edge(id)
    }
    fn for_each_edge(&self, f: &mut dyn FnMut(EdgeFacts<'_>)) {
        self.reads.set(self.reads.get() + 1);
        self.store.for_each_edge(f);
    }
    fn for_each_node_edge(&self, id: NodeId, f: &mut dyn FnMut(EdgeId)) {
        self.reads.set(self.reads.get() + 1);
        self.store.for_each_node_edge(id, f);
    }
}
#[test]
fn five_thousand_node_drop_zero_edge_reads_and_exact_undo() {
    let mut g = graph((1..=5000).map(|i| card(i, if i == 1 { 0 } else { (i - 2) / 5 + 1 }, Auto)));
    for i in 2..=5000 {
        g.add_edge(
            Edge::with_anchors(
                id(i),
                EdgeAnchor::default(),
                id(i - 1),
                EdgeAnchor::default(),
                (),
            )
            .with_kind(EdgeKind::Reference)
            .with_id(EdgeId::from_u64(i)),
        );
    }
    let mut s = GraphStore::new(g.clone());
    let r = request(
        &[7],
        DropIntent::AsChild {
            parent: id(3),
            side: Right,
        },
    );
    let meter = Meter::new(&s);
    let plan = plan_mindmap_command(
        &meter,
        &MindmapPolicy::default(),
        &LayoutGeometry::default(),
        &mut LayoutScratch::default(),
        &Cmd::Drop(r.clone()),
    )
    .unwrap();
    assert_eq!(meter.reads.get(), 0);
    assert_eq!(plan.preview_positions.len(), 5000);
    // The same meter must observe indexed reads when routes are explicitly requested.
    let mut routed = MindmapPolicy::default();
    routed.compute_edge_routes = true;
    plan_mindmap_command(
        &meter,
        &routed,
        &LayoutGeometry::default(),
        &mut LayoutScratch::default(),
        &Cmd::Drop(r.clone()),
    )
    .unwrap();
    assert!(meter.reads.get() >= 5000);
    #[allow(clippy::disallowed_methods, reason = "timing log in scale test")]
    let start = std::time::Instant::now();
    let result = drop_commit(&mut s, r);
    eprintln!(
        "5000 nodes, 5-ary drop {:?}, measured planner edge reads 0",
        start.elapsed()
    );
    assert!(matches!(
        result,
        DropCommitOutcome::Committed {
            semantic_completed: true,
            ..
        }
    ));
    assert_eq!(s.node(id(7)).unwrap().branch_parent, Some(id(3)));
    for (&node, &p) in &plan.preview_positions {
        assert_eq!(s.node(node).unwrap().pos, p);
    }
    undo(&mut s, &g);
    assert!(!s.can_undo());
}

#[test]
fn subtree_layout_and_automatic_insertion_stay_undoable() {
    let g = graph([
        card(1, 0, Auto),
        card(2, 1, Left),
        card(3, 2, Auto),
        card(4, 1, Right),
    ]);
    let mut store = GraphStore::new(g.clone());
    check(
        &mut store,
        Cmd::SetSubtreeLayout {
            node: id(2),
            layout: Some(Mode::BottomUp),
        },
    );
    assert_eq!(
        store.node(id(2)).unwrap().branch_layout,
        Some(Mode::BottomUp)
    );
    assert!(pos(&store, 3).y < pos(&store, 2).y);
    undo(&mut store, &g);
    check(
        &mut store,
        Cmd::InsertSibling {
            anchor: id(2),
            position: SiblingPosition::After,
            new_node: spec(5),
            side: None,
        },
    );
    let placed = store.node(id(5)).unwrap();
    assert_eq!(placed.branch_side, Left);
    assert!(!placed.branch_side_locked);
    let mut target = CollectorTarget::new(id(1));
    target.after_sibling = Some(id(5));
    target.side = Some(Right);
    assert_eq!(
        target
            .resolve(&store, &MindmapPolicy::default())
            .unwrap()
            .after_sibling,
        None
    );
    undo(&mut store, &g);
}

#[test]
fn root_enter_depth_edits_switch_and_promotion_preserve_document_order() {
    let g = graph([
        card(1, 0, Auto),
        card(2, 1, Left),
        card(3, 1, Right),
        card(4, 1, Left),
        card(5, 4, Auto),
    ]);
    let mut s = GraphStore::new(g.clone());
    check(
        &mut s,
        Cmd::InsertSibling {
            anchor: id(1),
            position: SiblingPosition::After,
            new_node: spec(6),
            side: Some(Right),
        },
    );
    assert_eq!(children(&s, 1), [6, 2, 3, 4].map(id));
    undo(&mut s, &g);
    check(
        &mut s,
        Cmd::Indent {
            nodes: vec![id(4), id(5)],
        },
    );
    assert_eq!(children(&s, 2), [id(4)]);
    assert_eq!(children(&s, 4), [id(5)]);
    check(&mut s, Cmd::Outdent { nodes: vec![id(4)] });
    assert_eq!(children(&s, 1), [2, 4, 3].map(id));
    assert_eq!(s.node(id(4)).unwrap().branch_side, Left);
    check(
        &mut s,
        Cmd::SwitchSide {
            node: id(4),
            side: Right,
        },
    );
    check(
        &mut s,
        Cmd::TidyAllForest {
            clear_manual_offsets: false,
            rebalance_wings: true,
        },
    );
    let n = s.node(id(4)).unwrap();
    assert_eq!(n.branch_side, Right);
    assert!(n.branch_side_locked);
    let before = s.graph().clone();
    check(
        &mut s,
        Cmd::Delete {
            nodes: vec![id(4)],
            mode: BranchDeleteMode::PromoteChildren,
        },
    );
    assert_eq!(children(&s, 1), [2, 5, 3].map(id));
    let n = s.node(id(5)).unwrap();
    assert_eq!((n.branch_side, n.sibling_order), (Right, 10));
    undo(&mut s, &before);
    check(
        &mut s,
        Cmd::Delete {
            nodes: vec![id(4)],
            mode: BranchDeleteMode::DeleteSubtree,
        },
    );
    assert!(s.node(id(5)).is_none());
    undo(&mut s, &before);
}

#[test]
fn rejected_drops_and_failed_layout_leave_no_history_or_revisions() {
    let g = graph([card(1, 0, Auto), card(2, 1, Left)]);
    let mut s = GraphStore::new(g.clone());
    let rev = s.revisions();
    let mut stale = request(
        &[2],
        DropIntent::AsChild {
            parent: id(1),
            side: Right,
        },
    );
    stale.default_batch = ChangeBatch::default().with_expected_geometry_rev(rev.geometry + 1);
    assert!(matches!(
        drop_commit(&mut s, stale),
        DropCommitOutcome::Rejected(CommitError::StaleRevision { .. })
    ));
    let cyclic = request(
        &[1],
        DropIntent::AsChild {
            parent: id(2),
            side: Right,
        },
    );
    assert!(matches!(
        drop_commit(&mut s, cyclic),
        DropCommitOutcome::Rejected(_)
    ));
    let mut bad = MindmapPolicy::default();
    bad.spacing.nodesep = f32::NAN;
    let called = Cell::new(false);
    let outcome = apply_mindmap_command(
        &mut s,
        &bad,
        &LayoutGeometry::default(),
        &mut LayoutScratch::default(),
        &Cmd::InsertChild {
            parent: id(1),
            new_node: spec(3),
            side: None,
        },
        |_| {
            called.set(true);
            card(3, 0, Auto)
        },
    );
    assert!(called.get());
    assert!(matches!(outcome, Err(MindmapError::Layout(_))));
    s.set_policy(GraphPolicy::read_only());
    assert!(matches!(
        drop_commit(
            &mut s,
            request(
                &[2],
                DropIntent::DetachBranch {
                    pos: CanvasPoint::default()
                }
            )
        ),
        DropCommitOutcome::Rejected(CommitError::ReadOnly)
    ));
    assert_eq!(s.graph(), &g);
    assert_eq!(s.revisions(), rev);
    assert!(!s.can_undo());
}

#[test]
fn external_sibling_and_merge_are_atomic_and_container_fit_is_scoped() {
    let mut frame = card(5, 0, Auto);
    frame.is_container = true;
    let g = graph([card(1, 0, Auto), card(2, 1, Left), card(3, 1, Right), frame]);
    let mut s = GraphStore::new(g.clone());
    let mut r = request(&[], sibling(1, 0, 2, Some(Left)));
    r.external_payload_id = Some("excerpt".into());
    let out = handle_mindmap_drop(
        &mut s,
        &MindmapPolicy::default(),
        &LayoutGeometry::default(),
        &mut LayoutScratch::default(),
        r,
        |_, _| unreachable!(),
        |_| Some(card(4, 0, Auto)),
    );
    assert!(matches!(out, DropCommitOutcome::Committed { .. }));
    assert_eq!(children(&s, 1), [4, 2, 3].map(id));
    assert_eq!(s.node(id(4)).unwrap().branch_side, Left);
    undo(&mut s, &g);
    let merge = request(&[2], DropIntent::MergeInto { target: id(3) });
    let out = handle_mindmap_drop(
        &mut s,
        &MindmapPolicy::default(),
        &LayoutGeometry::default(),
        &mut LayoutScratch::default(),
        merge,
        |tx, _| {
            tx.merge_node_topology(id(2), id(3), Default::default())?;
            Ok(())
        },
        |_| None,
    );
    assert!(matches!(out, DropCommitOutcome::Committed { .. }));
    assert!(s.node(id(2)).is_none());
    undo(&mut s, &g);
    let mut policy = MindmapPolicy::default();
    policy.container_fit = Some(Default::default());
    let r = request(&[2], DropIntent::InsideContainer { container: id(5) });
    let out = handle_mindmap_drop(
        &mut s,
        &policy,
        &LayoutGeometry::default(),
        &mut LayoutScratch::default(),
        r,
        |_, _| unreachable!(),
        |_| None,
    );
    assert!(matches!(out, DropCommitOutcome::Committed { .. }));
    let n = s.node(id(2)).unwrap();
    assert_eq!((n.branch_parent, n.container), (Some(id(1)), Some(id(5))));
    assert_ne!(pos(&s, 5), g.nodes[&id(5)].pos);
    undo(&mut s, &g);
}

#[test]
fn explicit_detach_and_blank_drag_policy_clear_only_the_moved_root() {
    let off = CanvasPoint::new(30., 5.);
    let g = graph([
        card(1, 0, Auto),
        card(2, 1, Left).with_branch_offset(off),
        card(3, 2, Auto).with_branch_offset(off),
    ]);
    for behavior in [
        BlankDragBehavior::DetachToRoot,
        BlankDragBehavior::DetachZone,
    ] {
        let mut policy = MindmapPolicy::default();
        policy.blank_drag = behavior;
        let mut s = GraphStore::new(g.clone());
        let mut r = request(
            &[2, 3],
            if behavior == BlankDragBehavior::DetachZone {
                DropIntent::DetachBranch { pos: off }
            } else {
                DropIntent::Canvas { pos: off }
            },
        );
        r.drag_delta = off;
        let out = handle_mindmap_drop(
            &mut s,
            &policy,
            &LayoutGeometry::default(),
            &mut LayoutScratch::default(),
            r,
            |_, _| unreachable!(),
            |_| None,
        );
        assert!(matches!(out, DropCommitOutcome::Committed { .. }));
        let n = s.node(id(2)).unwrap();
        assert_eq!(n.branch_parent, None);
        assert_eq!(n.branch_offset, CanvasPoint::default());
        assert_eq!(n.pos, g.nodes[&id(2)].pos + off);
        assert_eq!(s.node(id(3)).unwrap().branch_offset, off);
        undo(&mut s, &g);
    }
}
