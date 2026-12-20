//! Exercise the Study contract through the same input path used by the native and web hosts.
use egui::{Event, Modifiers, PointerButton, Pos2, RawInput};
use jellyflow::{ChangeBatch, GraphSource, ToolMode};
use jellyflow_mindmap::apply_mindmap_command;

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
        let note_size = self.note_size();
        let outcome = commit_drop(
            &mut self.store,
            &self.layout_mode.policy(),
            &LayoutGeometry::sizes_from_view(self.canvas.engine.view()),
            request,
            1,
            note_size,
            |_, _| note_size,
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
        self.frame(events).0
    }

    fn frame(&mut self, events: Vec<Event>) -> (FlowCanvasResponse, egui::FullOutput) {
        self.render(events, false)
    }

    fn render(
        &mut self,
        events: Vec<Event>,
        toolbar: bool,
    ) -> (FlowCanvasResponse, egui::FullOutput) {
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1050., 700.))),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        self.time += 0.05;
        let mut response = None;
        let mut output = self.ctx.run_ui(raw, |ui| {
            if toolbar {
                self.scene.ui_toolbar(ui);
            }
            response = Some(self.scene.render_canvas(&self.ctx, ui));
        });
        output.textures_delta.clear();
        (response.unwrap(), output)
    }

    fn click_label(&mut self, label: &str, toolbar: bool) -> egui::FullOutput {
        let output = self.render(vec![], toolbar).1;
        let at = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(t) if t.galley.text() == label => {
                    Some(t.pos + t.galley.size() * 0.5)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("Missing button {label}"));
        self.render(vec![Event::PointerMoved(at), button(at, true)], toolbar);
        self.render(vec![button(at, false)], toolbar).1
    }

    fn draft(&mut self, title: &str) {
        self.scene.start_rename(ROOT);
        self.step(vec![]);
        *self.scene.rename.as_mut().unwrap().edit.draft_mut() = title.into();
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
fn alt_merge_reflows_a_long_excerpt_before_committing() {
    let mut studio = Studio::new();
    let mut graph = studio.scene.store.graph().clone();
    graph.nodes.get_mut(&LEFT).unwrap().data.excerpt =
        "Another line of reading notes.\n".repeat(22);
    graph.nodes.get_mut(&RIGHT).unwrap().sizing = NodeSizing::fixed_width(140.);
    let sibling = graph.add_node(
        StudyCard::excerpt(5)
            .with_branch_parent(ROOT, 20)
            .with_branch_side(BranchSide::Right),
    );
    graph.nodes.get_mut(&sibling).unwrap().pos = CanvasPoint::new(740., 420.);
    studio.scene.store = StudyStore::new(graph.clone());
    studio.scene.canvas.reduce_motion = true;
    studio.step(vec![]);
    studio.press(pos2(170., 251.));
    let at = pos2(810., 280.);
    studio.step(vec![Event::PointerMoved(at)]);
    let response = studio.step(vec![Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::ALT,
    }]);
    assert!(response.drop_committed(), "{:?}", response.events);
    studio.step(vec![]);
    let scene = &studio.scene;
    let view = scene.canvas.engine.view();
    let merged = view.node_rect(&scene.store, RIGHT).unwrap();
    let other = view.node_rect(&scene.store, sibling).unwrap();
    assert!(merged.size.height > 300.);
    assert!(merged.bottom() < other.top(), "{merged:?} {other:?}");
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

#[test]
fn bookmarks_follow_the_document_across_theme_changes_and_reload() {
    let mut studio = Studio::new();
    studio.scene.canvas.save_bookmark("Start");
    let saved = studio.scene.canvas.engine.view().save_state();
    studio.scene.set_preset(Preset::Organic);
    studio.step(vec![]);
    assert_eq!(studio.scene.canvas.bookmarks(), saved.bookmarks);
    assert_eq!(saved.bookmarks.len(), 1);
    studio.scene.store = StudyStore::new(studio.scene.store.graph().clone());
    studio.step(vec![]);
    assert!(studio.scene.canvas.bookmarks().is_empty());
}

#[test]
fn all_presets_drive_layout_surface_and_branch_styles() {
    let mut studio = Studio::new();
    assert_eq!(studio.scene.theme, MindmapTheme::structured_study());
    for (preset, theme) in [
        (Preset::Organic, MindmapTheme::organic_underline_light()),
        (Preset::Balanced, MindmapTheme::balanced_rainbow()),
        (Preset::OrgChart, MindmapTheme::org_chart_clean()),
        (Preset::Midnight, MindmapTheme::organic_underline_dark()),
        (Preset::Radial, MindmapTheme::radial_bloom_dark()),
        (Preset::Study, MindmapTheme::structured_study()),
    ] {
        studio.scene.set_preset(preset);
        studio.step(vec![]);
        let scene = &studio.scene;
        let policy = scene.layout_mode.policy();
        assert_eq!(policy.default_layout, theme.skeleton.default_layout);
        assert_eq!(policy.layout_strategy, theme.layout_strategy());
        assert_eq!(
            scene.canvas.engine.view().structural_connectors(),
            theme.structural_connector_mode()
        );
        let surface = theme.palette.surface;
        assert_eq!(scene.dark, surface.dark);
        assert_eq!(
            scene.canvas.appearance.theme.background,
            color(surface.background)
        );
        assert_eq!(
            scene.canvas.appearance.theme.grid,
            color(surface.grid_color)
        );
        assert_eq!(
            scene.canvas.appearance.grid,
            if surface.dark || matches!(preset, Preset::Balanced | Preset::Study) {
                GridStyle::Dots
            } else {
                GridStyle::None
            }
        );
        for (id, index) in [(ROOT, None), (LEFT, Some(0)), (RIGHT, Some(1))] {
            let depth = u16::from(index.is_some());
            assert_eq!(
                styles::node_style(&scene.palette, &scene.theme, &scene.store, id),
                theme.resolve_node_style(depth, index)
            );
        }
        let edge = styles::edge_style(
            &scene.palette,
            &scene.theme,
            &scene.store,
            EdgeStyleTarget::Edge {
                view_edge: jellyflow::ViewEdgeId::Structural(RIGHT),
                source: ROOT,
                target: RIGHT,
                effective_source: ROOT,
                effective_target: RIGHT,
                branch_depth: 1,
                root_branch: Some(RIGHT),
                kind: EdgeKind::Structural,
                proxied: false,
                marked_for_cut: false,
                splice_target: false,
                selected: false,
                hovered: false,
                emphasis: NodeEmphasis::Normal,
            },
        );
        let expected = theme.resolve_edge_style(1, 1);
        assert_eq!(edge.color, Some(color(expected.start_color)));
        assert_eq!(edge.width, Some(expected.start_width_px));
        assert_eq!(
            edge.end_width,
            expected.is_tapered.then_some(expected.end_width_px)
        );
        let route = scene.canvas.engine.view().structural_route(RIGHT).unwrap();
        if preset == Preset::Organic || preset == Preset::Midnight {
            let Some(jellyflow::PathCommand::LineTo(end)) = route.path.commands.last() else {
                panic!("missing underline");
            };
            assert_eq!(end.x - route.endpoints.target.point.x, 140.);
            assert_eq!(end.y, route.endpoints.target.point.y);
        }
    }
}

#[test]
fn summary_shortcut_creates_a_bracket_and_undo_restores_the_range() {
    for count in 1..=2 {
        let mut studio = Studio::new();
        let point = pos2(810., 290.);
        studio.press(point);
        studio.step(vec![button(point, false)]);
        let second = NodeId::from_u64(5);
        let mut card = StudyCard::excerpt(5).with_branch_parent(ROOT, 20);
        card.id = second;
        card.branch_side = BranchSide::Right;
        studio.scene.store.add_node(card).unwrap();
        studio.scene.store.clear_history();
        let before = studio.scene.store.graph().clone();
        let targets = [RIGHT, second][..count].to_vec();
        let mut selection = jellyflow::Selection::default();
        selection.nodes.extend(targets.iter().copied());
        studio
            .scene
            .canvas
            .engine
            .set_selection(&studio.scene.store, selection);
        let mods = if count == 1 {
            Modifiers::SHIFT
        } else {
            Modifiers::COMMAND | Modifiers::SHIFT
        };
        studio.step(vec![key(Key::S, mods)]);
        let scene = &mut studio.scene;
        let engine = &mut scene.canvas.engine;
        let id = *engine.view().selection().nodes.first().unwrap();
        let summary = &scene.store.graph().nodes[&id];
        assert_eq!(summary.data.title, "Summary", "{}", scene.status);
        assert_eq!(summary.branch_summary.as_ref().unwrap().targets, targets);
        let mount = engine.begin_frame(&scene.store, ViewSize::new(1050., 700.));
        let plan = engine.finish_frame(&scene.store, mount, []);
        let [bracket]: &[jellyflow::SummaryBracketPaintItem] =
            plan.edge_plan.summary_brackets.as_slice()
        else {
            panic!("expected one summary bracket");
        };
        assert_eq!((bracket.parent, bracket.summary_node), (ROOT, id));
        let theme = MindmapTheme::organic_underline_dark();
        let stroke = styles::edge_style(
            &scene.palette,
            &theme,
            &scene.store,
            EdgeStyleTarget::SummaryBracket {
                summary_node: id,
                parent: ROOT,
                branch_depth: bracket.branch_depth,
                root_branch: bracket.root_branch,
                selected: false,
                hovered: false,
                emphasis: NodeEmphasis::Normal,
            },
        );
        let expected = theme.resolve_summary_style(1, Some(1));
        assert_eq!(stroke.color, Some(color(expected.stroke_color)));
        assert_eq!(stroke.width, Some(expected.stroke_width_px));
        assert!(
            bracket
                .path
                .commands
                .iter()
                .any(|c| matches!(c, jellyflow::PathCommand::CubicTo { .. }))
        );
        studio.undo_exactly_once(&before);
    }
}

#[test]
fn summary_rejects_gaps_and_mixed_parents_without_history() {
    let mut studio = Studio::new();
    let scene = &mut studio.scene;
    for order in [20, 30] {
        let mut card = StudyCard::excerpt(order).with_branch_parent(ROOT, i64::from(order));
        card.id = NodeId::from_u64(u64::from(order));
        card.branch_side = BranchSide::Right;
        scene.store.add_node(card).unwrap();
    }
    scene.store.clear_history();
    for pair in [[LEFT, RIGHT], [ROOT, RIGHT], [RIGHT, NodeId::from_u64(30)]] {
        let mut selection = jellyflow::Selection::default();
        selection.nodes.extend(pair);
        scene.canvas.engine.set_selection(&scene.store, selection);
        scene.add_summary();
        assert!(!scene.store.can_undo(), "{pair:?}");
    }
}

#[test]
fn connector_shortcut_changes_only_the_selected_subtree_and_undoes_once() {
    let mut studio = Studio::new();
    let point = pos2(810., 290.);
    studio.press(point);
    studio.step(vec![button(point, false)]);
    let child = studio
        .scene
        .store
        .add_node(StudyCard::excerpt(5).with_branch_parent(RIGHT, 0))
        .unwrap();
    studio.scene.set_preset(Preset::Balanced);
    studio.step(vec![]);
    for step in 0..3 {
        studio.scene.store.clear_history();
        let before = studio.scene.store.graph().clone();
        let mut release = key(Key::C, Modifiers::SHIFT);
        if let Event::Key { pressed, .. } = &mut release {
            *pressed = false;
        }
        studio.step(vec![key(Key::C, Modifiers::SHIFT), release]);
        let scene = &studio.scene;
        let nodes = &scene.store.graph().nodes;
        let style = nodes[&RIGHT].branch_connector;
        assert_eq!(nodes[&LEFT].branch_connector, None);
        assert_eq!(nodes[&child].branch_connector, None);
        let view = scene.canvas.engine.view();
        assert_eq!(
            view.structural_route(child)
                .unwrap()
                .trunk_segment
                .is_some(),
            step == 0
        );
        assert!(view.structural_route(LEFT).unwrap().trunk_segment.is_none());
        match step {
            0 => assert_eq!(style.unwrap().route, Some(EdgeRoute::fork_spine())),
            1 => {
                let style = style.unwrap();
                assert_eq!(style.route, Some(EdgeRoute::mindmap_branch()));
                assert_eq!(
                    style.attachment,
                    Some(jellyflow::BranchAttachment::bottom_underline(1))
                );
            }
            _ => assert_eq!(style, None),
        }
        studio.undo_exactly_once(&before);
        assert!(studio.scene.store.redo());
        studio.scene.canvas.engine.sync(&studio.scene.store);
    }
}

#[test]
fn rename_from_overview_zooms_to_full_and_reflows_a_wrapped_title_in_one_undo() {
    let mut studio = Studio::new();
    let mut graph = studio.scene.store.graph().clone();
    graph.nodes.get_mut(&RIGHT).unwrap().sizing = NodeSizing::fixed_width(140.);
    let sibling = graph.add_node(
        StudyCard::excerpt(5)
            .with_branch_parent(ROOT, 20)
            .with_branch_side(BranchSide::Right),
    );
    studio.scene.store = StudyStore::new(graph);
    studio.scene.canvas.reduce_motion = true;
    studio.step(vec![]);
    studio.scene.apply_layout(StudyLayoutMode::Bilateral);
    studio.scene.store.clear_history();
    let initial = studio.scene.store.graph().clone();
    studio.scene.canvas.reduce_motion = false;
    studio.scene.canvas.zoom_by(0.1, None);
    assert_eq!(studio.scene.lod(), NodeLod::Overview);
    studio.scene.start_rename(RIGHT);
    assert!(studio.scene.canvas.engine.needs_tick());
    for _ in 0..12 {
        studio.step(vec![]);
    }
    assert_eq!(studio.scene.lod(), NodeLod::Full);
    assert_eq!(studio.scene.canvas.editing_node(), Some(RIGHT));
    *studio.scene.rename.as_mut().unwrap().edit.draft_mut() =
        "A title that wraps across many lines ".repeat(9);
    studio.step(vec![key(Key::Enter, Modifiers::NONE)]);
    studio.step(vec![]);
    let scene = &studio.scene;
    let view = scene.canvas.engine.view();
    let renamed = view.node_rect(&scene.store, RIGHT).unwrap();
    let other = view.node_rect(&scene.store, sibling).unwrap();
    assert_ne!(
        scene.store.graph().nodes[&sibling].pos,
        initial.nodes[&sibling].pos
    );
    assert!(!renamed.intersects(other), "{renamed:?}, {other:?}");
    studio.undo_exactly_once(&initial);
}

#[test]
fn navigation_pans_to_an_offscreen_branch_without_changing_zoom() {
    let mut studio = Studio::new();
    let p = pos2(470., 290.);
    studio.press(p);
    studio.step(vec![button(p, false)]);
    studio.scene.canvas.engine.command(
        &mut studio.scene.store,
        vec![GraphChange::MoveNodes(vec![(
            RIGHT,
            CanvasPoint::new(3000., 240.),
        )])],
    );
    let zoom = studio.scene.canvas.engine.viewport().zoom;
    studio.step(vec![key(Key::ArrowRight, Modifiers::NONE)]);
    let engine = &studio.scene.canvas.engine;
    assert!(engine.view().selection().nodes.contains(&RIGHT));
    assert!(engine.is_viewport_moving());
    let destination = engine.viewport_destination();
    assert_eq!(destination.zoom, zoom);
    let bounds = engine
        .safe_viewport_rect(studio.scene.viewport_size)
        .to_canvas_rect(destination)
        .unwrap();
    assert!(bounds.contains_rect(engine.view().node_rect(&studio.scene.store, RIGHT).unwrap()));
    studio.step(vec![key(Key::Escape, Modifiers::NONE)]);
    assert_eq!(
        studio.scene.canvas.engine.view().selection().nodes,
        [ROOT].into()
    );
}

#[test]
fn ime_commit_and_enter_keep_the_editor_live_until_the_next_confirm() {
    let mut studio = Studio::new();
    studio.scene.start_rename(ROOT);
    studio.step(vec![]);
    studio.step(vec![Event::Ime(egui::ImeEvent::Preedit {
        text: "go".into(),
        active_range_chars: None,
    })]);
    studio.step(vec![
        Event::Ime(egui::ImeEvent::Commit("語".into())),
        key(Key::Enter, Modifiers::NONE),
    ]);
    studio.step(vec![]);
    assert_eq!(studio.scene.canvas.editing_node(), Some(ROOT));
    assert!(studio.ctx.memory(|memory| memory.focused().is_some()));
    studio.step(vec![Event::Text("!".into())]);
    assert!(
        studio
            .scene
            .rename
            .as_ref()
            .unwrap()
            .edit
            .draft()
            .contains('!')
    );
    studio.step(vec![key(Key::Enter, Modifiers::NONE)]);
    assert_eq!(studio.scene.canvas.editing_node(), None);
    assert!(
        studio.scene.store.graph().nodes[&ROOT]
            .data
            .title
            .contains('!')
    );
    assert_eq!(studio.scene.store.graph().nodes.len(), 4);
}

#[test]
fn flat_overview_paints_an_accent_bar_and_selection() {
    let ctx = Context::default();
    let accent = Color32::from_rgb(24, 160, 94);
    for highlighted in [false, true] {
        let mut output = ctx.run_ui(RawInput::default(), |ui| {
            styles::paint_flat_card(
                ui.painter(),
                Rect::from_min_size(pos2(30., 50.), vec2(40., 10.)),
                NodeLod::Overview,
                accent,
                highlighted,
                None,
            );
        });
        output.textures_delta.clear();
        let shapes: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| {
                if let egui::Shape::Rect(rect) = &shape.shape
                    && rect.rect.left() == 30.
                    && rect.fill != Color32::TRANSPARENT
                {
                    Some(rect)
                } else {
                    None
                }
            })
            .collect();
        assert!(
            shapes
                .iter()
                .any(|shape| shape.rect.width() == 40. && shape.rect.height() > 0.)
        );
        assert_eq!(
            shapes.iter().any(|shape| shape.rect.width() == 2.5),
            highlighted
        );
    }
}

#[test]
fn fork_presets_switch_to_transparent_inherited_underline_on_first_click() {
    for preset in [Preset::Study, Preset::OrgChart] {
        let mut studio = Studio::new();
        let point = pos2(810., 290.);
        studio.press(point);
        studio.step(vec![button(point, false)]);
        let child = studio
            .scene
            .store
            .add_node(StudyCard::excerpt(5).with_branch_parent(RIGHT, 0))
            .unwrap();
        studio.scene.set_preset(preset);
        studio.step(vec![]);
        studio.step(vec![key(Key::B, Modifiers::COMMAND | Modifiers::SHIFT)]);
        let scene = &studio.scene;
        assert_eq!(scene.status, "Curved underline");
        let style = styles::node_style(&scene.palette, &scene.theme, &scene.store, child);
        assert_eq!(style.shape, NodeShape::Underline);
        assert_eq!(style.fill.a, 0);
        assert!(style.underlined);
    }
}

#[test]
fn animated_fold_requests_repaint_and_shoal_clears_tree_overrides() {
    let mut studio = Studio::new();
    studio.scene = StudyScene::new(false);
    for _ in 0..5 {
        studio.step(vec![]);
    }
    let branch = studio
        .scene
        .store
        .graph()
        .nodes
        .values()
        .find(|node| node.data.title == "FlexTree & Semantic LOD")
        .unwrap()
        .id;
    studio.scene.toggle_fold(branch);
    assert!(studio.scene.canvas.engine.needs_tick());
    studio.step(vec![]);
    assert!(studio.ctx.has_requested_repaint());
    studio.scene.apply_layout(StudyLayoutMode::Shoal);
    assert!(
        studio
            .scene
            .canvas
            .engine
            .view()
            .view_layout_overrides()
            .is_empty()
    );
    studio.scene.toggle_fold(branch);
    studio.scene.toggle_fold(branch);
    assert!(
        studio
            .scene
            .canvas
            .engine
            .view()
            .view_layout_overrides()
            .is_empty()
    );
}

#[test]
fn radial_switch_clears_offsets_and_fits_destination_during_animation() {
    let mut studio = Studio::new();
    for preset in [Preset::Radial, Preset::Study] {
        studio.scene.canvas.engine.command(
            &mut studio.scene.store,
            vec![GraphChange::SetBranchOffset {
                node: RIGHT,
                offset: CanvasPoint::new(1100., 800.),
            }],
        );
        studio.scene.set_preset(preset);
        studio.step(vec![]);
        let scene = &studio.scene;
        assert_eq!(
            scene.store.graph().nodes[&RIGHT].branch_offset,
            CanvasPoint::default()
        );
        let bounds = scene
            .canvas
            .engine
            .view()
            .content_bounds(&scene.store, false)
            .unwrap();
        let viewport = scene.canvas.engine.viewport_destination();
        let visible = scene
            .canvas
            .engine
            .safe_viewport_rect(scene.viewport_size)
            .to_canvas_rect(viewport)
            .unwrap();
        assert!(visible.contains_rect(bounds), "{visible:?} {bounds:?}");
    }
}

#[test]
fn external_root_bands_place_notes_outside_existing_cards() {
    for above in [true, false] {
        let mut studio = Studio::new();
        let scene = &mut studio.scene;
        let y = if above { 236. } else { 344. };
        let before = scene.store.graph().clone();
        scene.apply_test_excerpt(DropIntent::InsertSibling {
            side: None,
            parent: None,
            before_node: (!above).then_some(ROOT),
            after_node: above.then_some(ROOT),
            sibling_order: 1,
            indicator_start: CanvasPoint::new(400., y),
            indicator_end: CanvasPoint::new(540., y),
        });
        let note = scene
            .store
            .graph()
            .nodes
            .values()
            .find(|n| !before.nodes.contains_key(&n.id))
            .unwrap();
        assert!(note.hierarchy_parent().is_none());
        assert_eq!(note.pos.x, 400.);
        if above {
            assert!(note.pos.y + scene.note_size().height < 240.);
        } else {
            assert!(note.pos.y > 340.);
        }
        studio.undo_exactly_once(&before);
    }
}

#[test]
fn switching_presets_remeasures_the_study_document_without_overlapping_notes() {
    let mut studio = Studio::new();
    studio.scene = StudyScene::new(false);
    studio.scene.canvas.reduce_motion = true;
    studio.step(vec![]);
    studio.step(vec![]);
    for preset in Preset::ALL.into_iter().chain([Preset::Study]) {
        studio.scene.set_preset(preset);
        studio.step(vec![]);
        studio.step(vec![]);
        let scene = &studio.scene;
        let mut cards = vec![];
        for node in scene
            .store
            .graph()
            .nodes
            .values()
            .filter(|n| !n.data.is_frame)
        {
            let rect = scene
                .canvas
                .engine
                .view()
                .node_rect(&scene.store, node.id)
                .unwrap();
            for &(name, other) in &cards {
                assert!(
                    !rect.intersects(other),
                    "{preset:?}: {name} {other:?} and {} {rect:?}",
                    node.data.title
                );
            }
            cards.push((&node.data.title, rect));
        }
    }
}

#[test]
fn escape_after_initial_fit_deselects_without_rewinding_the_camera() {
    let mut studio = Studio::new();
    studio.scene = StudyScene::new(false);
    let initial = studio.scene.canvas.engine.viewport();
    for _ in 0..3 {
        studio.step(vec![]);
    }
    let fitted = studio.scene.canvas.engine.viewport();
    assert_ne!(initial, fitted);
    assert!(studio.scene.canvas.can_navigate_back());
    let id = studio
        .scene
        .store
        .graph()
        .nodes
        .values()
        .find(|n| !n.is_container)
        .unwrap()
        .id;
    let rect = studio
        .scene
        .canvas
        .engine
        .view()
        .node_rect(&studio.scene.store, id)
        .unwrap();
    let center = fitted
        .screen_point_for_canvas(rect.center().unwrap())
        .unwrap();
    let pos = pos2(center.x, center.y);
    studio.press(pos);
    studio.step(vec![button(pos, false)]);
    assert!(
        studio
            .scene
            .canvas
            .engine
            .view()
            .selection()
            .nodes
            .contains(&id)
    );
    studio.step(vec![key(Key::Escape, Modifiers::NONE)]);
    assert!(
        studio
            .scene
            .canvas
            .engine
            .view()
            .selection()
            .nodes
            .is_empty()
    );
    assert_eq!(studio.scene.canvas.engine.viewport_destination(), fitted);
    assert!(studio.scene.canvas.can_navigate_back());
}

#[test]
fn study_escape_clears_excerpt_then_returns_then_deselects() {
    let mut studio = Studio::new();
    let quote = "Short excerpt";
    studio
        .scene
        .store
        .update_node_data(LEFT, |card| card.excerpt = quote.into())
        .unwrap();
    let start = jellyflow::ViewportTransform::new(CanvasPoint::new(-500., 0.), 1.).unwrap();
    studio.scene.canvas.engine.set_viewport(start);
    studio.scene.reveal_node(LEFT, false);
    for _ in 0..8 {
        studio.step(vec![]);
    }
    studio
        .scene
        .canvas
        .select_node(&studio.scene.store, Some(LEFT));
    let mut out = studio.ctx.run_ui(
        RawInput {
            time: Some(studio.time),
            ..Default::default()
        },
        |ui| studio.scene.ui_canvas(&studio.ctx, ui),
    );
    out.textures_delta.clear();
    studio.time += 0.05;
    let rect = out
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(t) if t.galley.text() == quote => {
                Some(Rect::from_min_size(t.pos, t.galley.size()))
            }
            _ => None,
        })
        .unwrap();
    let a = rect.left_center() + vec2(1., 0.);
    let b = rect.right_center() - vec2(1., 0.);
    studio.step(vec![Event::PointerMoved(a)]);
    studio.press(a);
    studio.step(vec![Event::PointerMoved(b)]);
    studio.step(vec![button(b, false)]);
    assert!(studio.scene.canvas.has_text_selection(&studio.ctx));
    assert!(!studio.scene.reveal_return.is_empty());
    let escape = || key(Key::Escape, Modifiers::NONE);
    studio.step(vec![escape()]);
    assert!(!studio.scene.canvas.has_text_selection(&studio.ctx));
    assert!(!studio.scene.reveal_return.is_empty());
    studio.step(vec![escape()]);
    assert_eq!(studio.scene.canvas.engine.viewport_destination(), start);
    assert!(
        studio
            .scene
            .canvas
            .engine
            .view()
            .selection()
            .nodes
            .contains(&LEFT)
    );
    studio.step(vec![escape()]);
    assert!(
        studio
            .scene
            .canvas
            .engine
            .view()
            .selection()
            .nodes
            .is_empty()
    );
}

#[test]
fn fitting_avoids_the_minimap_from_the_toolbar_and_keyboard() {
    let mut studio = Studio::new();
    studio.step(vec![]);
    studio.scene.fit_layout(48., None);
    let fitted = studio.scene.canvas.engine.viewport();
    let panel = studio.scene.canvas.minimap_bounds().unwrap();
    let bounds = studio
        .scene
        .canvas
        .engine
        .view()
        .content_bounds(&studio.scene.store, false)
        .unwrap();
    assert!(!panel.to_canvas_rect(fitted).unwrap().intersects(bounds));
    studio.scene.canvas.zoom_by(0.5, None);
    let response = studio.step(vec![]);
    response.response.request_focus();
    studio.step(vec![key(Key::Num0, Modifiers::COMMAND | Modifiers::SHIFT)]);
    assert_eq!(studio.scene.canvas.engine.viewport_destination(), fitted);
}

#[test]
fn graph_clipboard_replaces_external_text_in_clusters() {
    for cut in [false, true] {
        let mut studio = Studio::new();
        studio
            .scene
            .canvas
            .select_node(&studio.scene.store, Some(LEFT));
        studio.step(vec![]).response.request_focus();
        let before = studio.scene.store.graph().nodes.clone();
        crate::clipboard_round_trip(cut, |events| studio.frame(events).1);
        let nodes = &studio.scene.store.graph().nodes;
        assert_eq!(nodes.contains_key(&LEFT), !cut);
        assert_eq!(nodes.len(), before.len() + usize::from(!cut));
        assert!(
            nodes
                .values()
                .any(|n| !before.contains_key(&n.id) && n.data == before[&LEFT].data)
        );
    }
}

#[test]
fn switching_presets_suspends_a_dirty_rename_until_resume() {
    let mut studio = Studio::new();
    let original = studio.scene.store.graph().nodes[&ROOT].data.title.clone();
    studio.draft("Keep my draft");
    studio.scene.set_preset(Preset::Organic);
    for _ in 0..3 {
        studio.step(vec![]);
        let edit = &studio.scene.rename.as_ref().unwrap().edit;
        assert_eq!(edit.phase(), EditPhase::Suspended);
        assert_eq!(edit.draft(), "Keep my draft");
        assert_eq!(studio.scene.canvas.editing_node(), None);
        assert_eq!(studio.scene.store.graph().nodes[&ROOT].data.title, original);
    }
    studio.click_label("Resume editing", false);
    for _ in 0..10 {
        studio.step(vec![]);
    }
    assert_eq!(studio.scene.canvas.editing_node(), Some(ROOT));
    studio.step(vec![Event::Text("!".into())]);
    let draft = studio.scene.rename.as_ref().unwrap().edit.draft();
    assert_eq!(draft.replace('!', ""), "Keep my draft");
    assert!(draft.contains('!'));
}

#[test]
fn palette_switch_preserves_the_reveal_return_across_render_passes() {
    let mut studio = Studio::new();
    studio.scene.set_preset(Preset::Organic);
    studio.step(vec![]);
    let start = jellyflow::ViewportTransform::new(CanvasPoint::new(-1500., 0.), 1.).unwrap();
    studio.scene.canvas.engine.set_viewport(start);
    studio.scene.reveal_node(LEFT, false);
    assert!(!studio.scene.reveal_return.is_empty());
    studio.scene.set_preset(Preset::Midnight);
    for _ in 0..8 {
        studio.step(vec![]);
    }
    assert!(!studio.scene.reveal_return.is_empty());
    studio.step(vec![key(Key::Escape, Modifiers::NONE)]);
    assert_eq!(studio.scene.canvas.engine.viewport_destination(), start);
}

#[test]
fn concurrent_rename_keeps_both_titles_until_explicit_overwrite() {
    let mut studio = Studio::new();
    studio.draft("My title");
    studio
        .scene
        .store
        .update_node_data(ROOT, |card| card.title = "Live title".into())
        .unwrap();
    let mut output = studio.ctx.run_ui(RawInput::default(), |ui| {
        studio.scene.commit_rename(true, ui.painter());
    });
    output.textures_delta.clear();
    let edit = &studio.scene.rename.as_ref().unwrap().edit;
    assert_eq!(edit.draft(), "My title");
    assert_eq!(edit.conflict().map(String::as_str), Some("Live title"));
    assert_eq!(
        studio.scene.store.graph().nodes[&ROOT].data.title,
        "Live title"
    );
    studio.click_label("Overwrite live title", false);
    assert!(studio.scene.rename.is_none());
    assert_eq!(
        studio.scene.store.graph().nodes[&ROOT].data.title,
        "My title"
    );
    assert!(studio.scene.store.undo());
    assert_eq!(
        studio.scene.store.graph().nodes[&ROOT].data.title,
        "Live title"
    );
}

#[test]
fn deleted_card_draft_can_be_copied_before_discard() {
    let mut studio = Studio::new();
    studio.draft("  Unsaved words  ");
    studio.scene.store.delete([ROOT], []);
    let output = studio.click_label("Copy draft", false);
    assert!(output.platform_output.commands.iter().any(|cmd| {
        matches!(cmd, egui::OutputCommand::CopyText(text) if text == "  Unsaved words  ")
    }));
    assert_eq!(
        studio.scene.rename.as_ref().unwrap().edit.draft(),
        "  Unsaved words  "
    );
    assert_eq!(studio.scene.canvas.editing_node(), None);
    studio.click_label("Discard draft", false);
    assert!(studio.scene.rename.is_none());
}

#[test]
fn toolbar_undo_and_redo_reconcile_instead_of_committing_on_blur() {
    let mut studio = Studio::new();
    let original = studio.scene.store.graph().nodes[&ROOT].data.title.clone();
    studio
        .scene
        .store
        .update_node_data(ROOT, |card| card.title = "Saved edit".into())
        .unwrap();
    studio.render(vec![], true);
    studio.scene.start_rename(ROOT);
    studio.render(vec![], true);
    studio.render(vec![Event::Text(" draft".into())], true);
    let draft = studio.scene.rename.as_ref().unwrap().edit.draft().clone();
    assert!(draft.contains("draft"));
    studio.click_label("Undo", true);
    let edit = &studio.scene.rename.as_ref().unwrap().edit;
    assert_eq!(edit.phase(), EditPhase::Suspended);
    assert_eq!(edit.draft(), &draft);
    assert_eq!(edit.conflict(), Some(&original));
    assert_eq!(studio.scene.store.graph().nodes[&ROOT].data.title, original);
    studio.click_label("Redo", true);
    let edit = &studio.scene.rename.as_ref().unwrap().edit;
    assert_eq!(edit.draft(), &draft);
    assert_eq!(edit.conflict(), None);
    assert_eq!(
        studio.scene.store.graph().nodes[&ROOT].data.title,
        "Saved edit"
    );
}

#[test]
fn clicking_away_commits_the_original_card_even_if_canvas_blurs_first() {
    for at in [pos2(790., 280.), pos2(200., 500.)] {
        let mut studio = Studio::new();
        let before = studio.scene.store.graph().clone();
        studio.scene.start_rename(ROOT);
        studio.step(vec![]);
        studio.step(vec![Event::Text("edited".into())]);
        studio.press(at);
        studio.step(vec![button(at, false)]);
        assert!(studio.scene.rename.is_none());
        assert!(
            studio.scene.store.graph().nodes[&ROOT]
                .data
                .title
                .contains("edited")
        );
        studio.undo_exactly_once(&before);
    }
}

#[test]
fn escape_cancels_pending_rename_then_filters_then_focus() {
    let mut studio = Studio::new();
    studio
        .scene
        .canvas
        .set_focus_root(&studio.scene.store, Some(ROOT));
    studio.scene.active_tag = Some("test".into());
    studio.scene.canvas.zoom_by(0.1, None);
    studio.scene.start_rename(RIGHT);
    let escape = || key(Key::Escape, Modifiers::NONE);
    studio.step(vec![escape()]);
    assert!(studio.scene.rename.is_none());
    assert!(studio.scene.active_tag.is_some());
    studio.step(vec![escape()]);
    assert!(studio.scene.active_tag.is_none());
    assert_eq!(studio.scene.canvas.engine.view().focus_root(), Some(ROOT));
    studio.step(vec![escape()]);
    assert_eq!(studio.scene.canvas.engine.view().focus_root(), None);
}

#[test]
fn menu_escape_keeps_selection_and_mutation_invalidates_the_popup() {
    let mut studio = Studio::new();
    let at = pos2(465., 285.);
    for escape in [true, false] {
        studio
            .scene
            .canvas
            .select_node(&studio.scene.store, Some(ROOT));
        studio.step(vec![]).response.request_focus();
        studio.step(vec![Event::PointerMoved(at)]);
        for pressed in [true, false] {
            studio.step(vec![Event::PointerButton {
                pos: at,
                button: PointerButton::Secondary,
                pressed,
                modifiers: Modifiers::NONE,
            }]);
        }
        assert!(studio.scene.context_menu.is_some());
        if escape {
            studio.step(vec![key(Key::Escape, Modifiers::NONE)]);
        } else {
            studio
                .scene
                .store
                .update_node_data(OTHER, |card| card.title.push('!'))
                .unwrap();
            studio.step(vec![]);
            assert!(studio.scene.context_menu.is_some());
            studio
                .scene
                .store
                .update_node_data(ROOT, |card| card.title.push('!'))
                .unwrap();
            studio.step(vec![]);
        }
        assert!(studio.scene.context_menu.is_none());
        assert!(
            studio
                .scene
                .canvas
                .engine
                .view()
                .selection()
                .nodes
                .contains(&ROOT)
        );
    }
}
