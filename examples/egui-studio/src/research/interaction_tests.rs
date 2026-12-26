use super::*;
use ResearchArchetype::*;
use egui::{Event, Key, Modifiers, Pos2, pos2};
use jellyflow::HitTarget;

struct Fixture {
    ctx: egui::Context,
    scene: ResearchScene,
    time: f64,
}

impl Fixture {
    fn new(view: ResearchArchetype) -> Self {
        let mut fixture = Self {
            ctx: egui::Context::default(),
            scene: ResearchScene::new(&format!("#research/{}", view.slug())),
            time: 0.,
        };
        fixture.scene.review.open = false;
        fixture.step(vec![]);
        fixture.step(vec![]);
        fixture
    }
    fn diagram(&self) -> &Diagram {
        &self.scene.diagrams[self.scene.active as usize]
    }
    fn step(&mut self, events: Vec<Event>) -> egui::FullOutput {
        self.time += 0.1;
        let mut output = self.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440., 900.))),
                time: Some(self.time),
                events,
                ..Default::default()
            },
            |ui| self.scene.ui_canvas(ui),
        );
        output.textures_delta.clear();
        output
    }
    fn pick(&self, point: ViewPoint) -> HitTarget {
        let d = self.diagram();
        d.canvas
            .engine
            .hit_plan()
            .unwrap()
            .pick(d.canvas.engine.view(), &d.store, point)
    }
    fn drag(&mut self, start: Pos2, end: Pos2) {
        self.step(vec![Event::PointerMoved(start)]);
        self.step(vec![button(start, true)]);
        self.step(vec![Event::PointerMoved(end)]);
        self.step(vec![button(end, false)]);
    }
    fn click(&mut self, pos: Pos2) {
        self.step(vec![Event::PointerMoved(pos)]);
        self.step(vec![button(pos, true)]);
        self.step(vec![button(pos, false)]);
    }
}

fn button(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    }
}
fn key(key: Key) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    }
}

#[test]
fn all_research_diagrams_disable_edge_drops() {
    for diagram in ResearchScene::new("").diagrams {
        assert_eq!(
            diagram.canvas.engine.profile().drop.edge_drop_mode,
            jellyflow::EdgeDropMode::Disabled
        );
    }
}

#[test]
fn live_cluster_bevel_rejects_corner_and_parallel_arcs_separate() {
    let f = Fixture::new(KnowledgeGraph);
    let d = f.diagram();
    let graph = d.store.graph();
    let view = d.canvas.engine.view();
    let groups: Vec<_> = graph.nodes.values().filter(|n| n.is_container).collect();
    assert_eq!(groups.len(), 4);
    for group in &groups {
        assert_eq!(
            graph
                .nodes
                .values()
                .filter(|n| n.container == Some(group.id))
                .count(),
            5
        );
    }
    let c = groups.iter().find(|n| n.data.accent == VIOLET).unwrap();
    let hull = view.container_hull(c.id).unwrap();
    assert!(hull.vertices().len() > 4);
    let corner = CanvasPoint::new(hull.bounds().left() + 20., hull.bounds().top() + 22.);
    assert!(bounds(c).contains_point(corner) && !hull.contains_point(corner));
    assert_eq!(
        f.pick(
            d.canvas
                .engine
                .viewport()
                .screen_point_for_canvas(corner)
                .unwrap()
        ),
        HitTarget::Background
    );
    let [a, b] = ["supports", "contradicts"].map(|text| {
        let e = graph
            .edges
            .values()
            .find(|e| e.label.as_deref() == Some(text))
            .unwrap();
        assert!(matches!(e.route, EdgeRoute::Arc { .. }));
        view.edge_route(e.id).unwrap().geometry_midpoint
    });
    assert!(a.distance_to(b) >= 46.);
}

#[test]
fn argument_order_and_matrix_cells() {
    let f = Fixture::new(ArgumentFlow);
    let d = f.diagram();
    let [support, risk] = [GREEN, ROSE].map(|c| {
        bounds(
            d.store
                .graph()
                .nodes
                .values()
                .find(|n| n.is_container && n.data.accent == c)
                .unwrap(),
        )
    });
    assert!(support.bottom() < risk.top());
    assert_eq!(
        f.pick(d.canvas.occluders()[0].center().unwrap()),
        HitTarget::Occluder
    );
    let f = Fixture::new(SynthesisMatrix);
    let g = f.diagram().store.graph();
    let mut columns = ["theme", "comparison"].map(|kind| {
        g.nodes
            .values()
            .filter(|n| n.kind == kind)
            .map(bounds)
            .collect::<Vec<_>>()
    });
    for column in &mut columns {
        assert_eq!(column.len(), 3);
        column.sort_by(|a, b| a.top().total_cmp(&b.top()));
        assert!(
            column
                .windows(2)
                .all(|r| r[0].bottom() < r[1].top() && r[0].left() == r[1].left())
        );
    }
    for (a, b) in columns[0].iter().zip(&columns[1]) {
        assert!(a.right() < b.left() && a.top() == b.top());
    }
    assert_eq!(
        g.edges
            .values()
            .filter(|e| g.nodes[&e.source].kind == "comparison"
                && g.nodes[&e.target].kind == "comparison"
                && e.target_marker == EdgeMarkerKind::Circle)
            .count(),
        2
    );
}

#[test]
fn fold_control_is_painted_only_at_full_lod() {
    use jellyflow::NodeLod;
    let mut f = Fixture::new(ExtractionTree);
    let d = f.diagram();
    let root = d
        .store
        .graph()
        .nodes
        .values()
        .find(|n| n.kind == "chapter")
        .unwrap();
    let id = root.id;
    let rect = bounds(root);
    let pt = d
        .canvas
        .engine
        .viewport()
        .screen_point_for_canvas(CanvasPoint::new(rect.right(), rect.center().unwrap().y))
        .unwrap();
    let center = pos2(pt.x, pt.y);
    fn has_button(shape: &Shape, center: Pos2) -> bool {
        match shape {
            Shape::Vec(shapes) => shapes.iter().any(|s| has_button(s, center)),
            Shape::Circle(c) => c.fill == WHITE && c.center.distance(center) < 1.,
            _ => false,
        }
    }
    for lod in [NodeLod::Compact, NodeLod::Overview, NodeLod::Full] {
        f.scene.diagrams[ExtractionTree as usize]
            .canvas
            .set_node_lod_override(id, Some(lod));
        let output = f.step(vec![]);
        let painted = output.shapes.iter().any(|s| has_button(&s.shape, center));
        assert_eq!(painted, lod == NodeLod::Full, "{lod:?}");
        assert_eq!(
            f.pick(pt) == HitTarget::NodeAdornment(id, tree::FOLD),
            painted
        );
    }
}

#[test]
fn fold_hit_straddles_border_without_moving_or_resizing_parent() {
    let mut f = Fixture::new(ExtractionTree);
    let d = f.diagram();
    let root = d
        .store
        .graph()
        .nodes
        .values()
        .find(|n| n.kind == "chapter")
        .unwrap();
    let (id, rect) = (root.id, bounds(root));
    let pt = d
        .canvas
        .engine
        .viewport()
        .screen_point_for_canvas(CanvasPoint::new(rect.right(), rect.center().unwrap().y))
        .unwrap();
    for dx in [-5., 5.] {
        assert_eq!(
            f.pick(ViewPoint::new(pt.x + dx, pt.y)),
            HitTarget::NodeAdornment(id, tree::FOLD)
        );
    }
    let p = pos2(pt.x + 4., pt.y);
    f.step(vec![Event::PointerMoved(p)]);
    f.step(vec![button(p, true)]);
    f.step(vec![button(p, false)]);
    let d = f.diagram();
    assert!(d.canvas.engine.view().is_collapsed(id));
    assert!(!d.store.can_undo());
    assert_eq!(d.canvas.engine.view().node_rect(&d.store, id), Some(rect));
    assert!(!d.canvas.engine.has_active_gesture());
}

#[test]
fn forty_scrubber_moves_preserve_the_previous_navigation_step() {
    let mut f = Fixture::new(GenealogyTimeline);
    let center = f.diagram().canvas.occluders()[0].center().unwrap();
    let start = pos2(center.x, center.y);
    let engine = &mut f.scene.diagrams[GenealogyTimeline as usize].canvas.engine;
    let earlier = engine.viewport();
    let mut before = earlier;
    before.pan.x += 120.;
    engine.navigate_to(before, None);
    f.step(vec![Event::PointerMoved(start)]);
    f.step(vec![button(start, true)]);
    for i in 1..=40 {
        f.step(vec![Event::PointerMoved(start + vec2(i as f32 * 5., 0.))]);
    }
    let end = f.diagram().canvas.engine.viewport();
    assert_ne!(end, before);
    f.step(vec![button(start + vec2(200., 0.), false)]);
    let engine = &mut f.scene.diagrams[GenealogyTimeline as usize].canvas.engine;
    assert_eq!(engine.viewport(), end);
    engine.navigate_back(None);
    assert_eq!(engine.viewport(), before);
    engine.navigate_back(None);
    assert_eq!(engine.viewport(), earlier);
}

#[test]
fn escape_cancels_scrubbing_through_release_without_consuming_history() {
    let mut f = Fixture::new(GenealogyTimeline);
    let center = f.diagram().canvas.occluders()[0].center().unwrap();
    let start = pos2(center.x, center.y);
    let end = start + vec2(120., 0.);
    let d = &mut f.scene.diagrams[GenealogyTimeline as usize];
    d.set_filter(1);
    let earlier = d.canvas.engine.viewport();
    let mut before = earlier;
    before.pan.x += 120.;
    d.canvas.navigate_to(before, None);
    f.step(vec![Event::PointerMoved(start)]);
    f.step(vec![button(start, true)]);
    f.step(vec![Event::PointerMoved(end)]);
    assert!(f.diagram().canvas.is_camera_preview_active());
    f.step(vec![key(Key::Escape)]);
    f.step(vec![button(end, false)]);
    let d = &mut f.scene.diagrams[GenealogyTimeline as usize];
    assert_eq!(d.filter, 1);
    assert!(!d.canvas.is_camera_preview_active());
    assert_eq!(d.canvas.engine.viewport(), before);
    assert!(d.canvas.navigate_back(None));
    assert_eq!(d.canvas.engine.viewport(), earlier);
}

#[test]
fn timeline_scrubs_with_drag_and_keys_then_rests() {
    let mut f = Fixture::new(GenealogyTimeline);
    let center = f.diagram().canvas.occluders()[0].center().unwrap();
    assert_eq!(f.pick(center), HitTarget::Occluder);
    let start = pos2(center.x, center.y);
    let before = f.diagram().canvas.engine.viewport();
    f.drag(start, start + vec2(112., 0.));
    let dragged = f.diagram().canvas.engine.viewport();
    assert_ne!(before.pan.x, dragged.pan.x);
    assert_eq!(before.zoom, dragged.zoom);
    f.step(vec![key(Key::ArrowLeft)]);
    let left = f.diagram().canvas.engine.viewport_destination();
    assert!(left.pan.x > dragged.pan.x);
    f.step(vec![key(Key::ArrowRight)]);
    let right = f.diagram().canvas.engine.viewport_destination();
    assert!(right.pan.x < left.pan.x);
    for _ in 0..30 {
        f.step(vec![]);
        if !f.diagram().canvas.engine.wake_demand().needs_tick() {
            break;
        }
    }
    assert!(!f.diagram().canvas.engine.wake_demand().needs_tick());
    assert_eq!(f.diagram().canvas.engine.viewport(), right);
    assert!(
        f.step(vec![]).viewport_output[&egui::ViewportId::ROOT]
            .repaint_delay
            .as_secs_f32()
            > 1.
    );
}

#[test]
fn selected_cards_copy_real_text_without_dragging() {
    for (view, title) in [
        (ExtractionTree, "Chunks reduce load"),
        (KnowledgeGraph, "Feature binding"),
        (ArgumentFlow, "Risk of error"),
        (SynthesisMatrix, "Self-attention"),
        (GenealogyTimeline, "Transformer"),
    ] {
        let mut f = Fixture::new(view);
        let d = &mut f.scene.diagrams[view as usize];
        let node = d
            .store
            .graph()
            .nodes
            .values()
            .find(|n| n.data.title == title)
            .unwrap();
        let (id, pos) = (node.id, node.pos);
        if view == ExtractionTree {
            f.scene.review.reveal(d, id);
        } else {
            d.canvas.select_node(&d.store, Some(id));
        }
        let output = f.step(vec![]);
        let r = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                Shape::Text(t) if t.galley.text() == title => {
                    Some(Rect::from_min_size(t.pos, t.galley.size()))
                }
                _ => None,
            })
            .unwrap();
        f.drag(
            r.left_center() + vec2(2., 0.),
            r.right_center() - vec2(2., 0.),
        );
        assert_eq!(f.diagram().store.graph().nodes[&id].pos, pos);
        assert!(f.diagram().canvas.has_text_selection(&f.ctx), "{view:?}");
        let copy = f.step(vec![Event::Copy]);
        let copied=copy.platform_output.commands.iter().any(|cmd| {
            matches!(cmd, egui::OutputCommand::CopyText(text) if text.len() > 3 && title.contains(text))
        });
        assert!(copied, "{view:?}");
        f.step(vec![key(Key::Escape)]);
        assert!(!f.diagram().canvas.has_text_selection(&f.ctx));
        assert!(
            f.diagram()
                .canvas
                .engine
                .view()
                .selection()
                .nodes
                .contains(&id)
        );
    }
}

#[test]
fn edit_duplicate_report_preserves_the_original_and_measures_the_copy() {
    let mut f = Fixture::new(ExtractionTree);
    let d = &mut f.scene.diagrams[ExtractionTree as usize];
    let original = d
        .store
        .graph()
        .nodes
        .values()
        .find(|n| n.kind == "report")
        .unwrap()
        .clone();
    let (copies, _) = d
        .store
        .duplicate_nodes([original.id], CanvasPoint::new(450., 0.))
        .unwrap();
    let id = copies[0];
    let initial = "A separate report";
    d.store
        .update_node_data(id, |card| card.detail = initial.into())
        .unwrap();
    let pos = d.store.graph().nodes[&id].pos;
    d.canvas.center_on(pos, 1., None);
    f.step(vec![]);
    let d = f.diagram();
    let rect = d.canvas.engine.view().node_rect(&d.store, id).unwrap();
    let edit = d
        .canvas
        .engine
        .viewport()
        .screen_point_for_canvas(CanvasPoint::new(rect.right() - 37., rect.top() + 18.))
        .unwrap();
    f.click(pos2(edit.x, edit.y));
    let output = f.step(vec![]);
    f.click(text_center(&output, initial));
    let extra = "More evidence. ".repeat(30);
    f.step(vec![Event::Text(extra.clone())]);
    let output = f.step(vec![]);
    f.click(text_center(&output, "Save excerpt"));
    for _ in 0..4 {
        f.step(vec![]);
    }
    let d = f.diagram();
    assert_eq!(d.store.graph().nodes[&original.id], original);
    let edited = &d.store.graph().nodes[&id].data.detail;
    assert!(edited.contains(&extra));
    assert_eq!(edited.replace(&extra, ""), initial);
    let height = d.canvas.engine.view().node_size(id).unwrap().height;
    assert!(height > rect.size.height);
    for zoom in [0.77, 1.0, 1.23] {
        let d = &mut f.scene.diagrams[ExtractionTree as usize];
        d.canvas.center_on(pos, zoom, None);
        f.step(vec![]);
        let measured = f.diagram().canvas.engine.view().node_size(id).unwrap();
        assert!(
            (measured.height - height).abs() < 1.,
            "{zoom}: {measured:?}"
        );
    }
}

#[test]
fn edited_report_expands_and_reflows_the_next_branch() {
    let mut f = Fixture::new(ExtractionTree);
    let d = &mut f.scene.diagrams[ExtractionTree as usize];
    let report = d
        .store
        .graph()
        .nodes
        .values()
        .find(|n| n.kind == "report")
        .unwrap()
        .id;
    let next = d
        .store
        .graph()
        .nodes
        .values()
        .find(|n| n.data.title.starts_with("p. 115"))
        .unwrap()
        .id;
    let rect = |d: &Diagram, id| d.canvas.engine.view().node_rect(&d.store, id).unwrap();
    let old = rect(d, report);
    let first_gap = rect(d, next).top() - old.bottom();
    let before = d.store.graph().clone();
    let output = f.step(vec![]);
    f.click(text_center(&output, "Edit"));
    f.step(vec![]);
    let extra = "The cue followed the flash. ".repeat(15);
    f.step(vec![Event::Text(extra.clone())]);
    let output = f.step(vec![]);
    f.click(text_center(&output, "Save excerpt"));
    for _ in 0..8 {
        f.step(vec![]);
    }
    let d = f.diagram();
    let expanded = rect(d, report);
    assert_eq!(expanded.size.width, old.size.width);
    assert!(expanded.size.height > old.size.height + 60.);
    assert!(rect(d, next).top() - expanded.bottom() >= first_gap - 2.);
    assert!(d.fit.is_none() && !d.canvas.engine.wake_demand().needs_tick());
    assert!(!f.ctx.has_requested_repaint());
    assert!(d.store.graph().nodes[&report].data.detail.contains(&extra));
    f.step(vec![shortcut(Key::Z, Modifiers::COMMAND)]);
    for _ in 0..8 {
        f.step(vec![]);
    }
    let d = f.diagram();
    assert_eq!(
        d.store.graph().nodes[&report].data.detail,
        before.nodes[&report].data.detail
    );
    assert_eq!(d.store.graph(), &before);
    assert!(d.store.can_redo() && !d.store.can_undo());
    assert!((rect(d, report).size.height - old.size.height).abs() < 2.);
    assert!(rect(d, next).top() - rect(d, report).bottom() >= first_gap - 2.);
    f.step(vec![shortcut(
        Key::Z,
        Modifiers::COMMAND | Modifiers::SHIFT,
    )]);
    for _ in 0..8 {
        f.step(vec![]);
    }
    let d = f.diagram();
    assert!(d.store.graph().nodes[&report].data.detail.contains(&extra));
    assert!((rect(d, report).size.height - expanded.size.height).abs() < 2.);
    assert!(rect(d, next).top() - rect(d, report).bottom() >= first_gap - 2.);
    assert!(!d.canvas.engine.wake_demand().needs_tick() && !f.ctx.has_requested_repaint());

    let d = &mut f.scene.diagrams[ExtractionTree as usize];
    d.canvas.select_node(&d.store, Some(next));
    f.step(vec![shortcut(Key::D, Modifiers::COMMAND)]);
    assert!(f.diagram().store.graph().nodes.len() > before.nodes.len());
    f.step(vec![shortcut(Key::Z, Modifiers::COMMAND)]);
    f.step(vec![]);
    let d = f.diagram();
    assert_eq!(d.store.graph().nodes.len(), before.nodes.len());
    assert!(rect(d, next).top() - rect(d, report).bottom() >= first_gap - 2.);
    let parent = d.store.graph().nodes[&report].branch_parent.unwrap();
    let d = &mut f.scene.diagrams[ExtractionTree as usize];
    f.scene.review.fold(d, parent);
    assert!(!d.canvas.engine.view().is_node_effectively_visible(report));
    f.scene.review.reveal(d, report);
    assert!(d.canvas.engine.view().is_node_effectively_visible(report));
    assert!(rect(d, next).top() - rect(d, report).bottom() >= first_gap - 2.);
}

#[test]
fn extra_labels_have_their_own_projected_width() {
    let mut f = Fixture::new(KnowledgeGraph);
    let d = &mut f.scene.diagrams[KnowledgeGraph as usize];
    let mut graph = d.store.graph().clone();
    let edge = graph
        .edges
        .values_mut()
        .find(|e| e.label.as_deref() == Some("challenges pure connectionism"))
        .unwrap();
    let id = edge.id;
    edge.extra_labels.push(
        jellyflow::EdgeLabel::new("vs")
            .with_placement(jellyflow::EdgeLabelPlacement::along_path(0.12)),
    );
    d.store = Store::new(graph);
    for zoom in [0.65, 1.2] {
        let d = &mut f.scene.diagrams[KnowledgeGraph as usize];
        d.canvas.center_on(CanvasPoint::new(720., 696.), zoom, None);
        f.step(vec![]);
        let hit = f.diagram().canvas.engine.hit_plan().unwrap();
        let primary = hit.edge_label_bounds_at(id, 0).unwrap();
        let extra = hit.edge_label_bounds_at(id, 1).unwrap();
        // Hit bounds include the logical minimum even when the glyphs are narrower.
        let min = f.diagram().canvas.appearance.min_hit_sizes.edge_label.width;
        assert!(extra.size.width <= (primary.size.width * 0.2).max(min + 0.01));
        assert!(extra.size.width >= min - 0.01);
        assert!(!primary.intersects(extra));
        assert_eq!(f.pick(extra.center().unwrap()), HitTarget::Edge(id));
    }
}
fn text_center(output: &egui::FullOutput, label: &str) -> Pos2 {
    output
        .shapes
        .iter()
        .rev()
        .find_map(|shape| match &shape.shape {
            Shape::Text(t) if t.galley.text() == label => Some(t.pos + t.galley.size() * 0.5),
            _ => None,
        })
        .unwrap_or_else(|| panic!("missing {label}"))
}

fn shortcut(key: Key, modifiers: Modifiers) -> Event {
    Event::Key {
        key,
        modifiers,
        physical_key: None,
        repeat: false,
        pressed: true,
    }
}

#[test]
fn graph_clipboard_preserves_external_text_in_research() {
    for cut in [false, true] {
        let mut f = Fixture::new(ExtractionTree);
        let d = &mut f.scene.diagrams[ExtractionTree as usize];
        let mut node = d
            .store
            .graph()
            .nodes
            .values()
            .find(|n| n.kind == "report")
            .unwrap()
            .clone();
        if cut {
            // Seed cards are protected. Exercise Cut on an editable report.
            node.id = NodeId::new();
            node.branch_parent = None;
            node.deletable = Some(true);
            node.pos = CanvasPoint::new(1800., 50.);
            d.store.add_node(node.clone()).unwrap();
        }
        let before = d.store.graph().nodes.clone();
        d.canvas
            .center_on(node.pos + CanvasPoint::new(6., 60.), 1., None);
        f.step(vec![]);
        f.click(pos2(720., 450.));
        assert!(
            f.diagram()
                .canvas
                .engine
                .view()
                .selection()
                .nodes
                .contains(&node.id)
        );
        crate::clipboard_round_trip(cut, |events| f.step(events));
        let nodes = &f.diagram().store.graph().nodes;
        assert_eq!(nodes.contains_key(&node.id), !cut);
        assert_eq!(nodes.len(), before.len() + usize::from(!cut));
        assert!(
            nodes
                .values()
                .any(|n| !before.contains_key(&n.id) && n.data == node.data)
        );
    }
}

#[test]
fn report_editor_owns_shortcuts_and_escape_only_dismisses_the_modal() {
    let mut f = Fixture::new(ExtractionTree);
    let output = f.step(vec![]);
    f.click(text_center(&output, "Edit"));
    f.step(vec![]);
    let target = f.diagram().canvas.editing_node().unwrap();
    let rev = f.diagram().store.revisions();
    f.step(vec![
        shortcut(Key::D, Modifiers::COMMAND),
        shortcut(Key::Z, Modifiers::COMMAND),
        key(Key::F),
    ]);
    assert_eq!(f.diagram().store.revisions(), rev);
    assert_eq!(f.diagram().canvas.editing_node(), Some(target));
    f.step(vec![key(Key::Escape)]);
    let d = f.diagram();
    assert_eq!(d.canvas.editing_node(), None);
    assert!(d.canvas.engine.view().selection().nodes.contains(&target));
}

#[test]
fn compact_report_hides_edit_and_keeps_canonical_size() {
    let mut f = Fixture::new(ExtractionTree);
    let d = f.diagram();
    let id = d
        .store
        .graph()
        .nodes
        .values()
        .find(|n| n.kind == "report")
        .unwrap()
        .id;
    let size = d.canvas.engine.view().node_size(id).unwrap();
    for lod in [jellyflow::NodeLod::Compact, jellyflow::NodeLod::Overview] {
        f.scene.diagrams[ExtractionTree as usize]
            .canvas
            .set_node_lod_override(id, Some(lod));
        let out = f.step(vec![]);
        assert!(
            !out.shapes
                .iter()
                .any(|s| matches!(&s.shape, Shape::Text(t) if t.galley.text()=="Edit"))
        );
        assert_eq!(f.diagram().canvas.engine.view().node_size(id), Some(size));
    }
}

#[test]
fn review_hover_escape_and_enter_transfer_the_original_selection() {
    let mut f = Fixture::new(ExtractionTree);
    f.scene.review.open = true;
    f.scene.diagrams[ExtractionTree as usize]
        .canvas
        .reduce_motion = true;
    f.step(vec![]);
    let output = f.step(vec![]);
    let d = f.diagram();
    let start = d.canvas.engine.viewport();
    let selected = d.canvas.engine.view().selection().clone();
    let pos = text_center(&output, "1. Sensory Memory");
    let at = pos2(1350., pos.y);
    f.step(vec![Event::PointerMoved(at)]);
    assert!(f.diagram().canvas.is_peek_reveal_active());
    f.step(vec![Event::PointerMoved(pos2(1350., 60.))]);
    assert!(!f.diagram().canvas.is_peek_reveal_active());
    assert_eq!(f.diagram().canvas.engine.viewport(), start);
    f.step(vec![Event::PointerMoved(at)]);
    assert!(f.diagram().canvas.is_peek_reveal_active());
    f.step(vec![key(Key::Escape)]);
    f.step(vec![]);
    assert!(!f.diagram().canvas.is_peek_reveal_active());
    assert_eq!(f.diagram().canvas.engine.viewport(), start);
    assert_eq!(f.diagram().canvas.engine.view().selection(), &selected);
    f.step(vec![Event::PointerMoved(pos2(1350., 60.))]);
    f.step(vec![Event::PointerMoved(at)]);
    f.step(vec![key(Key::Enter)]);
    assert!(!f.diagram().canvas.is_peek_reveal_active());
    assert_ne!(f.diagram().canvas.engine.view().selection(), &selected);
    f.step(vec![key(Key::Escape)]);
    assert_eq!(f.diagram().canvas.engine.view().selection(), &selected);
    assert!(!f.diagram().store.can_undo());
}

#[test]
fn ime_escape_does_not_close_report() {
    let mut f = Fixture::new(ExtractionTree);
    let output = f.step(vec![]);
    f.click(text_center(&output, "Edit"));
    f.step(vec![
        Event::Ime(egui::ImeEvent::Preedit {
            text: "go".into(),
            active_range_chars: None,
        }),
        key(Key::Escape),
    ]);
    assert!(f.diagram().canvas.editing_node().is_some());
}

#[test]
fn dragging_rapid_feedback_drops_derived_wall_pin_route_without_kink() {
    let mut f = Fixture::new(ArgumentFlow);
    let rapid = f.scene.test_node_by_title("Rapid feedback");
    let outgoing: Vec<_> = f
        .diagram()
        .store
        .graph()
        .edges
        .values()
        .filter(|e| e.source == rapid)
        .map(|e| e.id)
        .collect();
    assert_eq!(outgoing.len(), 2);
    for &edge in &outgoing {
        assert!(f.diagram().canvas.engine.has_active_derived_route(edge));
    }
    let start_view = f.scene.test_node_center_view(rapid).unwrap();
    let start = pos2(start_view.x, start_view.y);
    let end = start + vec2(0., 90.);
    f.drag(start, end);
    let d = f.diagram();
    let rect = d.canvas.engine.view().node_rect(&d.store, rapid).unwrap();
    for &edge in &outgoing {
        assert!(
            !d.canvas.engine.has_active_derived_route(edge),
            "dragging Rapid feedback must drop its stale derived corridor"
        );
        let route = d.canvas.engine.view().edge_route(edge).unwrap();
        let src = route.endpoints.source.point;
        assert!((src.x - rect.right()).abs() < 1.5);
        assert!(src.y >= rect.top() && src.y <= rect.bottom());
    }
}
