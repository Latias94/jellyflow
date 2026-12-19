//! Exercise the Study contract through the same input path used by the native and web hosts.
use egui::{Event, Modifiers, PointerButton, RawInput};
use jellyflow::{GraphSource, ToolMode};

use super::*;

impl StudyScene {
    pub(crate) fn apply_test_excerpt(&mut self, intent: DropIntent) {
        let request = DropRequest::new(
            DropPreview::new(intent, None, None),
            vec![],
            vec![],
            CanvasPoint::default(),
            CanvasPoint::default(),
            Some(EXCERPT.into()),
            ChangeBatch::default(),
        );
        let outcome = commit_drop(
            &mut self.store,
            &self.layout_mode.policy(),
            &LayoutGeometry::sizes_from_view(self.canvas.engine.view()),
            request,
            1,
        );
        assert!(
            matches!(outcome, DropCommitOutcome::Committed { .. }),
            "{outcome:?}"
        );
    }
}

const ROOT: NodeId = NodeId::from_u64(1);
const LEFT: NodeId = NodeId::from_u64(2);
const RIGHT: NodeId = NodeId::from_u64(3);
const OTHER: NodeId = NodeId::from_u64(4);

struct Studio {
    scene: StudyScene,
    ctx: Context,
    time: f64,
}

impl Studio {
    fn new() -> Self {
        let mut graph = StudyGraph::new();
        for (id, x, y, parent, order, side) in [
            (ROOT, 400., 240., None, 0, BranchSide::Auto),
            (LEFT, 100., 240., Some(ROOT), 0, BranchSide::Left),
            (RIGHT, 740., 240., Some(ROOT), 10, BranchSide::Right),
            (OTHER, 0., 0., None, 10, BranchSide::Auto),
        ] {
            let mut card = StudyCard::excerpt(id.as_u128() as u32)
                .with_fixed_size(CanvasSize::new(140., 100.));
            card.id = id;
            card.pos = CanvasPoint::new(x, y);
            card.branch_parent = parent;
            card.branch_side = side;
            card.sibling_order = order;
            graph.add_node(card);
        }
        let mut scene = StudyScene::new(false);
        scene.store = StudyStore::new(graph);
        scene.settle_pass = 2;
        let mut studio = Self {
            scene,
            ctx: Context::default(),
            time: 0.,
        };
        studio.step(vec![]);
        studio
    }

    fn step(&mut self, events: Vec<Event>) -> FlowCanvasResponse {
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1050., 700.))),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        self.time += 0.05;
        let mut response = None;
        let mut output = self.ctx.run_ui(raw, |ui| {
            response = Some(self.scene.render_canvas(&self.ctx, ui));
        });
        output.textures_delta.clear();
        response.unwrap()
    }

    fn press(&mut self, at: Pos2) {
        self.step(vec![Event::PointerMoved(at), button(at, true)]);
    }

    fn undo_exactly_once(&mut self, before: &StudyGraph) {
        assert!(self.scene.store.undo());
        assert_eq!(self.scene.store.graph(), before);
        assert!(!self.scene.store.can_undo());
        self.scene.canvas.engine.sync(&self.scene.store);
    }
}

fn button(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    }
}

fn key(key: Key, modifiers: Modifiers) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    }
}

#[test]
fn study_mindmap_parity() {
    let mut studio = Studio::new();
    let initial = studio.scene.store.graph().clone();
    studio.press(pos2(170., 290.));
    let slot = pos2(810., 244.);
    studio.step(vec![Event::PointerMoved(slot)]);
    let engine = &studio.scene.canvas.engine;
    let preview = engine
        .presentation(&studio.scene.store)
        .drop_preview
        .unwrap();
    assert!(
        matches!(
            preview.intent,
            DropIntent::InsertSibling {
                parent: Some(ROOT),
                side: Some(BranchSide::Right),
                after_node: Some(RIGHT),
                ..
            }
        ),
        "{preview:?}"
    );
    assert!(engine.view().drag_preview_overrides().contains_key(&RIGHT));
    assert_eq!(studio.scene.store.graph(), &initial);
    let response = studio.step(vec![button(slot, false)]);
    assert!(response.drop_committed(), "{:?}", response.events);
    let graph = studio.scene.store.graph();
    assert_eq!(graph.nodes[&LEFT].branch_parent, Some(ROOT));
    assert_eq!(graph.nodes[&LEFT].branch_side, BranchSide::Right);
    assert!(graph.nodes[&LEFT].pos.x > graph.nodes[&ROOT].pos.x);
    assert!(graph.nodes[&LEFT].sibling_order < graph.nodes[&RIGHT].sibling_order);
    assert_eq!(graph.nodes[&OTHER].pos, CanvasPoint::new(0., 0.));
    studio.undo_exactly_once(&initial);

    for cut in [false, true] {
        let mut studio = Studio::new();
        let before = studio.scene.store.graph().clone();
        let response = if cut {
            studio.scene.canvas.set_tool_mode(ToolMode::Cut);
            studio.press(pos2(660., 210.));
            let end = pos2(660., 370.);
            studio.step(vec![Event::PointerMoved(end)]);
            studio.step(vec![button(end, false)])
        } else {
            let mid = pos2(660., 290.);
            studio.press(mid);
            studio.step(vec![button(mid, false)]);
            assert!(
                studio
                    .scene
                    .canvas
                    .engine
                    .view()
                    .selection()
                    .structural_branches
                    .contains(&RIGHT)
            );
            studio.step(vec![key(Key::Delete, Modifiers::NONE)])
        };
        assert!(
            response
                .events
                .iter()
                .any(|e| matches!(e, CanvasEvent::BranchesDetached { nodes } if nodes == &[RIGHT])),
            "{:?}",
            response.events
        );
        studio.step(vec![]);
        assert_eq!(studio.scene.store.graph().nodes[&RIGHT].branch_parent, None);
        assert!(
            studio
                .scene
                .canvas
                .engine
                .view()
                .structural_route(RIGHT)
                .is_none()
        );
        studio.undo_exactly_once(&before);
    }

    let mut studio = Studio::new();
    let before = studio.scene.store.graph().clone();
    let at = pos2(531., 290.);
    studio
        .scene
        .canvas
        .begin_external_drag(ExternalDragPayload::new(EXCERPT, "Excerpt"));
    studio.press(at);
    let response = studio.step(vec![button(at, false)]);
    assert!(response.drop_handled() && response.external_drop().is_none());
    assert_eq!(
        response
            .events
            .iter()
            .filter(|event| matches!(event,
        CanvasEvent::DropCommitted { external_payload_id: Some(id), .. } if id == EXCERPT))
            .count(),
        1
    );
    studio.step(vec![]);
    assert_eq!(
        studio.scene.store.graph().nodes.len(),
        before.nodes.len() + 1
    );
    let inserted = *studio
        .scene
        .canvas
        .engine
        .view()
        .selection()
        .nodes
        .first()
        .unwrap();
    assert_eq!(
        studio.scene.store.graph().nodes[&inserted].branch_parent,
        Some(ROOT)
    );
    studio.undo_exactly_once(&before);

    let scene = &mut studio.scene;
    scene.canvas.select_node(&scene.store, Some(ROOT));
    let mut collected = Vec::new();
    for _ in 0..10 {
        scene.spawn_quick_card();
        let id = *scene
            .canvas
            .engine
            .view()
            .selection()
            .nodes
            .first()
            .unwrap();
        assert_eq!(scene.canvas.engine.view().ancestors(id), [ROOT]);
        assert_eq!(
            scene.store.graph().nodes[&OTHER].pos,
            CanvasPoint::new(0., 0.)
        );
        collected.push(id);
    }
    let mut children = vec![];
    scene
        .store
        .for_each_branch_child(Some(ROOT), &mut |id| children.push(id));
    assert_eq!(&children[2..], collected);
    scene.apply_layout(StudyLayoutMode::Shoal);
    let graph = scene.store.graph();
    assert!(graph.edges.is_empty());
    for id in children {
        assert_eq!(graph.nodes[&id].branch_parent, Some(ROOT));
        assert!(graph.nodes[&id].pos.x > graph.nodes[&ROOT].pos.x);
    }
}

#[test]
fn height_growth_keeps_auto_wings_and_unrelated_root() {
    let mut scene = Studio::new().scene;
    let mut graph = scene.store.graph().clone();
    for id in [LEFT, RIGHT] {
        let node = graph.nodes.get_mut(&id).unwrap();
        node.branch_side = BranchSide::Auto;
        node.sizing = NodeSizing::fixed_width(140.);
    }
    let third = NodeId::from_u64(5);
    let mut card = StudyCard::excerpt(5).with_branch_parent(ROOT, 20);
    card.id = third;
    graph.add_node(card);
    scene.store = StudyStore::new(graph);
    assert!(apply_mindmap_layout(
        &mut scene.store,
        None,
        scene.layout_mode
    ));
    let wings = |store: &StudyStore| {
        [LEFT, RIGHT, third].map(|id| {
            let node = &store.graph().nodes[&id];
            assert!(!node.branch_side_locked);
            assert_ne!(node.branch_side, BranchSide::Auto);
            assert_eq!(
                node.branch_side == BranchSide::Left,
                node.pos.x < store.graph().nodes[&ROOT].pos.x
            );
            node.branch_side
        })
    };
    let initial = wings(&scene.store);
    let original = scene.store.graph().nodes[&LEFT].pos;
    let mut geometry = LayoutGeometry::default();
    for height in [700., 1400.] {
        geometry
            .node_sizes
            .insert(LEFT, CanvasSize::new(140., height));
        let outcome = apply_mindmap_command(
            &mut scene.store,
            &scene.layout_mode.policy(),
            &geometry,
            &mut LayoutScratch::default(),
            &MindmapCommand::ReflowOnSizeChange {
                changed_nodes: vec![LEFT],
                anchor: None,
            },
            |_| unreachable!(),
        )
        .unwrap();
        assert!(matches!(outcome, ApplyOutcome::Applied(_)));
        assert_ne!(scene.store.graph().nodes[&LEFT].pos, original);
        assert_eq!(wings(&scene.store), initial);
        assert_eq!(
            scene.store.graph().nodes[&OTHER].pos,
            CanvasPoint::new(0., 0.)
        );
    }
}

#[test]
fn canvas_keys_respect_wings_and_ime_composition() {
    let mut studio = Studio::new();
    let point = pos2(470., 290.);
    studio.press(point);
    studio.step(vec![button(point, false)]);
    let selected = |s: &Studio| {
        *s.scene
            .canvas
            .engine
            .view()
            .selection()
            .nodes
            .first()
            .unwrap()
    };
    studio.step(vec![key(Key::ArrowLeft, Modifiers::NONE)]);
    assert_eq!(selected(&studio), LEFT);
    studio.step(vec![Event::Ime(egui::ImeEvent::Preedit {
        text: "go".into(),
        active_range_chars: None,
    })]);
    studio.step(vec![key(Key::Enter, Modifiers::NONE)]);
    studio.step(vec![
        Event::Ime(egui::ImeEvent::Commit("語".into())),
        key(Key::Tab, Modifiers::NONE),
    ]);
    assert!(!studio.scene.store.can_undo());
    studio.step(vec![key(Key::Enter, Modifiers::NONE)]);
    let sibling = selected(&studio);
    assert_ne!(sibling, LEFT);
    assert_eq!(
        studio.scene.store.graph().nodes[&sibling].branch_side,
        BranchSide::Left
    );
    studio.step(vec![key(Key::Tab, Modifiers::NONE)]);
    let child = selected(&studio);
    assert_eq!(
        studio.scene.store.graph().nodes[&child].branch_parent,
        Some(sibling)
    );
    studio.step(vec![key(Key::Tab, Modifiers::SHIFT)]);
    assert_eq!(
        studio.scene.store.graph().nodes[&child].branch_parent,
        Some(ROOT)
    );
}

#[test]
fn fold_compacts_the_visible_tree_without_document_changes() {
    let mut scene = StudyScene::new(false);
    scene.canvas.engine.sync(&scene.store);
    let before = scene.store.graph().clone();
    let root = before
        .nodes
        .values()
        .find(|n| n.data.title == "Spatial Knowledge Engine")
        .unwrap()
        .id;
    let top = before
        .nodes
        .values()
        .find(|n| n.data.title == "FlexTree & Semantic LOD")
        .unwrap()
        .id;
    let bottom = before
        .nodes
        .values()
        .find(|n| n.data.title == "Fold, Hoist & Cross-Links")
        .unwrap()
        .id;
    scene.toggle_fold(top);
    let view = scene.canvas.engine.view();
    assert!(view.view_layout_overrides().contains_key(&root));
    assert!(view.view_resting_pos(bottom).unwrap().y < before.nodes[&bottom].pos.y);
    scene.toggle_fold(top);
    assert!(
        scene
            .canvas
            .engine
            .view()
            .view_layout_overrides()
            .is_empty()
    );
    assert_eq!(scene.store.graph(), &before);
    assert!(!scene.store.can_undo());
}

#[test]
fn alt_merge_promotes_children_preserves_references_and_undoes_once() {
    let mut studio = Studio::new();
    let mut graph = studio.scene.store.graph().clone();
    let child = graph.add_node(StudyCard::excerpt(5).with_branch_parent(LEFT, 0));
    let mut link = Edge::between_nodes(LEFT, OTHER).with_kind(EdgeKind::Reference);
    link.data = "Citation".into();
    let link = graph.add_edge(link);
    studio.scene.store = StudyStore::new(graph.clone());
    studio.step(vec![]);
    studio.press(pos2(170., 290.));
    let at = pos2(810., 290.);
    studio.step(vec![Event::PointerMoved(at)]);
    let response = studio.step(vec![Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::ALT,
    }]);
    assert!(response.drop_committed(), "{:?}", response.events);
    let merged = studio.scene.store.graph();
    assert!(!merged.nodes.contains_key(&LEFT));
    assert_eq!(merged.nodes[&child].branch_parent, Some(RIGHT));
    assert!(
        merged.nodes[&RIGHT]
            .data
            .excerpt
            .contains(&graph.nodes[&LEFT].data.title)
    );
    assert_eq!(merged.edges.len(), 1);
    assert_eq!(merged.edges[&link].source, RIGHT);
    assert_eq!(merged.edges[&link].data, "Citation");
    studio.undo_exactly_once(&graph);
}

#[test]
fn internal_child_drop_and_stale_external_release_are_atomic() {
    let mut studio = Studio::new();
    let initial = studio.scene.store.graph().clone();
    let at = pos2(870., 290.);
    studio.press(pos2(170., 290.));
    studio.step(vec![Event::PointerMoved(at)]);
    let response = studio.step(vec![button(at, false)]);
    assert!(response.drop_committed(), "{:?}", response.events);
    assert_eq!(
        studio.scene.store.graph().nodes[&LEFT].branch_parent,
        Some(RIGHT)
    );
    studio.undo_exactly_once(&initial);

    let mut studio = Studio::new();
    studio
        .scene
        .canvas
        .begin_external_drag(ExternalDragPayload::new(EXCERPT, "Excerpt"));
    studio.press(at);
    studio.scene.canvas.engine.command(
        &mut studio.scene.store,
        vec![jellyflow::GraphChange::MoveNodes(vec![(
            RIGHT,
            CanvasPoint::new(720., 240.),
        )])],
    );
    let changed = studio.scene.store.graph().clone();
    let response = studio.step(vec![button(at, false)]);
    assert!(response.drop_handled() && response.external_drop().is_none());
    assert!(!response.drop_committed());
    assert!(
        response
            .events
            .iter()
            .any(|event| matches!(event, CanvasEvent::MutationRejected(_)))
    );
    assert_eq!(studio.scene.store.graph(), &changed);
}
