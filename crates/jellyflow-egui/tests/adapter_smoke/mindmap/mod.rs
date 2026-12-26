use egui::{Color32, Event, Key, Modifiers, PointerButton, Pos2, Rect, Shape, pos2, vec2};
use jellyflow::{
    ApplyOutcome, CanvasEvent, CanvasPoint, CanvasSize, Edge, EdgeAnchor, EdgeKind, EdgeRoute,
    EmphasisMode, Graph, GraphStore, HitTarget, Node, Port, PortDirection, Selection,
    SelectionMode, ViewportTransform,
};
use jellyflow_egui::{EdgeStyle, FlowCanvasCallbacks, FlowCanvasState, NodeRenderContext};

use super::support::{assert_point, button, card, hit, key, raw_frame, run_frame, step_canvas};

mod painting;

use jellyflow::{
    BranchLayoutMode, CanvasProfile, CommitError, DropCommitOutcome, DropIntent, GraphChange,
    NodeId, ViewEdgeId,
};
use jellyflow_egui::{EdgeStyleTarget, ExternalDragPayload};

fn topic(x: f32, y: f32) -> Node {
    Node::new("topic", CanvasPoint::new(x, y), ()).with_fixed_size(CanvasSize::new(80.0, 40.0))
}

#[test]
fn external_release_has_only_one_commit_path() {
    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Case {
        Commit,
        Partial,
        Unhandled,
        Noop,
        Reject,
        Stale,
    }
    use Case::*;
    for case in [Commit, Partial, Unhandled, Noop, Reject, Stale] {
        let ctx = egui::Context::default();
        let mut graph: Graph = Graph::new();
        let node = graph.add_node(topic(40., 60.));
        let mut store = GraphStore::new(graph.clone());
        let mut canvas = FlowCanvasState::new(CanvasProfile::mindmap());
        let point = pos2(350., 220.);
        step_canvas(&ctx, &mut canvas, &mut store, 0., vec![]);
        canvas.begin_external_drag(ExternalDragPayload::new("clip", "Excerpt"));
        step_canvas(
            &ctx,
            &mut canvas,
            &mut store,
            0.05,
            vec![button(point, true)],
        );
        if case == Stale {
            canvas.engine.command(
                &mut store,
                vec![GraphChange::MoveNodes(vec![(
                    node,
                    CanvasPoint::new(90., 90.),
                )])],
            );
        }
        let mut calls = 0;
        let mut response = None;
        run_frame(&ctx, raw_frame(0.1, vec![button(point, false)]), |ui| {
            let mut handler = |store: &mut GraphStore,
                               _: &jellyflow::CanvasView,
                               request: jellyflow::DropRequest| {
                calls += 1;
                assert_eq!(request.external_payload_id.as_deref(), Some("clip"));
                match case {
                    Commit | Partial => {
                        let mut batch = request.default_batch;
                        batch.changes.push(GraphChange::MoveNodes(vec![(
                            node,
                            CanvasPoint::new(point.x, point.y),
                        )]));
                        let ApplyOutcome::Applied(receipt) = store.apply_change_batch(&batch)
                        else {
                            panic!("expected a single edit")
                        };
                        DropCommitOutcome::Committed {
                            receipt,
                            semantic_completed: case == Commit,
                        }
                    }
                    Unhandled => DropCommitOutcome::Unhandled,
                    Noop => DropCommitOutcome::Noop,
                    Reject => DropCommitOutcome::Rejected(CommitError::ReadOnly),
                    Stale => panic!("invalid release reached handler"),
                }
            };
            response = Some(canvas.show(
                ui,
                &mut store,
                FlowCanvasCallbacks::new(&mut card).on_drop_handler(&mut handler),
            ));
        });
        let response = response.unwrap();
        assert_eq!(calls, usize::from(case != Stale), "{case:?}");
        assert_eq!(response.drop_handled(), case != Unhandled);
        assert_eq!(response.drop_committed(), case == Commit);
        assert_eq!(response.changed, matches!(case, Commit | Partial));
        assert_eq!(
            response.external_drop().map(|drop| drop.payload.id),
            (case == Unhandled).then(|| "clip".to_owned())
        );
        assert_eq!(
            response
                .events
                .iter()
                .filter(|event| matches!(event, CanvasEvent::MutationRejected(_)))
                .count(),
            usize::from(matches!(case, Reject | Stale))
        );
        assert!(canvas.active_external_drag().is_none());
        let next = step_canvas(&ctx, &mut canvas, &mut store, 0.15, vec![]);
        assert!(!next.drop_handled() && !next.drop_committed() && next.external_drop().is_none());
        if matches!(case, Commit | Partial | Stale) {
            assert!(store.undo());
        }
        assert_eq!(store.graph(), &graph);
        assert!(!store.undo());
    }
}

#[test]
fn ghost_slot_animates_the_mounted_card_without_moving_the_probe() {
    let ctx = egui::Context::default();
    let mut graph: Graph = Graph::new();
    let moving = graph.add_node(topic(100., 100.));
    let target = graph.add_node(topic(350., 200.));
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::new(CanvasProfile::mindmap());
    let rest = CanvasPoint::new(400., 200.);
    let ghost = CanvasPoint::new(400., 320.);
    canvas.engine.sync(&store);
    canvas
        .engine
        .set_view_layout_overrides(target, [(target, rest)], false);
    step_canvas(&ctx, &mut canvas, &mut store, 0., vec![]);
    let start = pos2(140., 120.);
    let point = pos2(440., 202.);
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.05,
        vec![Event::PointerMoved(start), button(start, true)],
    );
    let mut calls = 0;
    for i in 0..40 {
        let mut mounted = None;
        run_frame(
            &ctx,
            raw_frame(0.1 + i as f64 * 0.05, vec![Event::PointerMoved(point)]),
            |ui| {
                let mut render =
                    |ui: &mut egui::Ui, store: &GraphStore, node: &mut NodeRenderContext<'_>| {
                        if node.id() == target {
                            mounted = Some(node.rect.min);
                        }
                        card(ui, store, node);
                    };
                let mut callbacks = FlowCanvasCallbacks::new(&mut render);
                let mut preview = |_: &GraphStore,
                                   view: &jellyflow::CanvasView,
                                   drop: &jellyflow::DropPreview,
                                   roots: &[NodeId]| {
                    calls += 1;
                    assert_eq!(roots, [moving]);
                    assert_eq!(drop.target_node, Some(target));
                    assert_eq!(view.view_resting_pos(target), Some(rest));
                    Some([(target, ghost)].into_iter().collect())
                };
                canvas.show(ui, &mut store, callbacks.on_drag_preview(&mut preview));
            },
        );
        assert_eq!(calls, 1);
        assert_eq!(canvas.engine.drop_probe_pos(target), Some(rest));
        let pos = canvas.engine.presented_pos(target).unwrap();
        if i == 0 {
            assert_eq!(pos, rest);
            assert!(canvas.engine.needs_tick());
        } else {
            assert!(pos.y > rest.y);
        }
        assert_point(mounted.unwrap(), pos2(pos.x, pos.y));
        assert!(matches!(
            canvas
                .engine
                .presentation(&store)
                .drop_preview
                .unwrap()
                .intent,
            DropIntent::InsertSibling { .. }
        ));
    }
    assert_eq!(canvas.engine.presented_pos(target), Some(ghost));
    assert!(!canvas.engine.needs_tick());
    step_canvas(&ctx, &mut canvas, &mut store, 2.2, vec![Event::PointerGone]);
    assert!(canvas.engine.needs_tick());
    assert_eq!(canvas.engine.presented_pos(target), Some(ghost));
    step_canvas(&ctx, &mut canvas, &mut store, 2.22, vec![]);
    let y = canvas.engine.presented_pos(target).unwrap().y;
    assert!(rest.y < y && y < ghost.y);
    for i in 1..=30 {
        step_canvas(&ctx, &mut canvas, &mut store, 2.2 + i as f64 * 0.05, vec![]);
    }
    assert!(!canvas.engine.needs_tick());
    assert_eq!(canvas.engine.presented_pos(target), Some(rest));
    assert!(canvas.engine.view().drag_preview_overrides().is_empty());
}

#[test]
fn derived_fork_paints_one_stem_and_preserves_interactive_child_identity() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut graph: Graph = Graph::new();
    let parent = graph.add_node(topic(100., 180.));
    let child = graph.add_node(topic(400., 180.).with_branch_parent(parent, 0));
    let sibling = graph.add_node(topic(400., 300.).with_branch_parent(parent, 1));
    let mut store = GraphStore::new(graph);
    let profile =
        CanvasProfile::mindmap().with_derived_structural_connectors(EdgeRoute::fork_spine());
    let mut canvas = FlowCanvasState::new(profile).with_context_menu(true);
    let mid = pos2(300., 200.);
    let mut seen = Vec::new();
    let draw = |canvas: &mut FlowCanvasState,
                store: &mut GraphStore,
                raw,
                seen: &mut Vec<jellyflow::EdgePaintItem>| {
        let mut response = None;
        let out = run_frame(&ctx, raw, |ui| {
            let mut render = card;
            let mut callbacks = FlowCanvasCallbacks::new(&mut render);
            let mut style = |s: &GraphStore, edge: EdgeStyleTarget| {
                assert!(s.graph().edges.is_empty());
                if let EdgeStyleTarget::SharedTrunk { item, .. } = edge {
                    assert_eq!(item.member_count, 2);
                    return EdgeStyle::default();
                }
                assert!(edge.is_derived_structural());
                assert_eq!(edge.authored_edge(), None);
                let EdgeStyleTarget::Edge { item, .. } = edge else {
                    panic!()
                };
                seen.push(*item);
                EdgeStyle::default().with_color(Color32::GOLD)
            };
            callbacks.edge_style = Some(&mut style);
            response = Some(canvas.show(ui, store, &mut callbacks));
        });
        (response.unwrap(), out)
    };
    let (_, out) = draw(&mut canvas, &mut store, raw_frame(0., vec![]), &mut seen);
    assert_eq!(seen.len(), 2);
    let mut targets = Vec::new();
    for edge in &seen {
        let &jellyflow::EdgePaintItem {
            view_edge,
            source,
            target,
            effective_source,
            effective_target,
            branch_depth,
            root_branch,
            kind,
            ..
        } = edge;
        assert_eq!(kind, EdgeKind::Structural);
        assert_eq!(view_edge, ViewEdgeId::Structural(target));
        assert_eq!(
            (source, effective_source, effective_target),
            (parent, parent, target)
        );
        assert_eq!((branch_depth, root_branch), (1, Some(target)));
        targets.push(target);
    }
    assert!(targets.contains(&child) && targets.contains(&sibling));
    let shapes = out
        .shapes
        .iter()
        .find_map(|entry| match &entry.shape {
            Shape::Vec(shapes) if !shapes.is_empty() => Some(shapes),
            _ => None,
        })
        .unwrap();
    let [Shape::Mesh(batch)] = shapes.as_slice() else {
        panic!()
    };
    let shapes: Vec<_> = crate::support::mesh_runs(batch)
        .into_iter()
        .map(Shape::mesh)
        .collect();
    let has_core = |mesh: &egui::Mesh, color: Color32, p: Pos2| {
        mesh.vertices
            .iter()
            .any(|v| v.color == color && v.pos.distance(p) < 0.01)
    };
    let stem = |s: &Shape| {
        matches!(s, Shape::Mesh(mesh) if {
            let radius = jellyflow::resolve_edge_visual_spec(jellyflow::EdgeVisualOptions::new(EdgeKind::Structural, 1., canvas.appearance.edge_width)).unwrap().resting_width_px * 0.5;
            has_core(mesh, Color32::GOLD, pos2(180., 200.))
                && has_core(mesh, Color32::GOLD, pos2(208., 200.))
                && has_core(mesh, Color32::GOLD, pos2(180., 200. - radius))
                && has_core(mesh, Color32::GOLD, pos2(208., 200. + radius))
        })
    };
    assert!(stem(&shapes[0]));
    assert_eq!(shapes.iter().filter(|s| stem(s)).count(), 1);
    assert!(shapes.iter().skip(1).any(|s| {
        matches!(s, Shape::Mesh(mesh) if mesh.vertices.iter().any(|v| v.color == Color32::GOLD))
    }));
    assert_eq!(
        hit(&canvas, &store, mid),
        HitTarget::StructuralBranch(child)
    );
    assert!(!matches!(
        hit(&canvas, &store, pos2(194., 200.)),
        HitTarget::StructuralBranch(_)
    ));
    seen.clear();
    draw(
        &mut canvas,
        &mut store,
        raw_frame(0.05, vec![Event::PointerMoved(mid)]),
        &mut seen,
    );
    assert!(seen.iter().any(|e| e.target == child && e.hovered));
    seen.clear();
    let (_, out) = draw(
        &mut canvas,
        &mut store,
        raw_frame(0.1, vec![button(mid, true), button(mid, false)]),
        &mut seen,
    );
    assert!(seen.iter().any(|e| e.target == child && e.selected));
    let selection = canvas.engine.view().selection();
    assert!(selection.structural_branches.contains(&child) && selection.edges.is_empty());
    let label = format!("Branch from Node {parent} to Node {child}, selected");
    let nodes = out.platform_output.accesskit_update.unwrap().nodes;
    assert!(
        nodes
            .iter()
            .any(|(_, n)| n.label() == Some(label.as_str()) && n.is_selected() == Some(true))
    );
    assert!(
        nodes
            .iter()
            .any(|(_, n)| n.description() == Some("1 edge selected"))
    );
    assert!(
        !nodes
            .iter()
            .any(|(_, n)| n.description() == Some("Selection cleared"))
    );
    let right = |pressed| Event::PointerButton {
        pos: mid,
        button: PointerButton::Secondary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    let menu = step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.2,
        vec![right(true), right(false)],
    );
    assert_eq!(
        menu.context_menu().unwrap().target,
        HitTarget::StructuralBranch(child)
    );
}

#[test]
fn ime_preedit_owns_shortcuts_until_composition_ends() {
    let ctx = egui::Context::default();
    let mut graph: Graph = Graph::new();
    let node = graph.add_node(topic(100., 100.));
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::new(CanvasProfile::mindmap());
    canvas.select_node(&store, Some(node));
    let mut step = |time, events| step_canvas(&ctx, &mut canvas, &mut store, time, events);
    step(0., vec![]).response.request_focus();
    let preedit = Event::Ime(egui::ImeEvent::Preedit {
        text: "ni".into(),
        active_range_chars: None,
    });
    for (time, key_code, ime) in [
        (0.05, Key::Enter, Some(preedit)),
        (0.10, Key::Escape, None),
        (0.15, Key::Delete, None),
        (
            0.20,
            Key::Enter,
            Some(Event::Ime(egui::ImeEvent::Commit("你".into()))),
        ),
    ] {
        let down = key(key_code, Modifiers::NONE, true);
        let mut events: Vec<_> = ime.into_iter().collect();
        events.extend([down.clone(), key(key_code, Modifiers::NONE, false)]);
        let response = step(time, events);
        assert!(response.response.has_focus());
        assert!(ctx.input(|i| i.events.contains(&down)));
        assert!(!response.changed);
    }
    assert_eq!(canvas.engine.view().focus_root(), None);
    assert!(canvas.engine.view().selection().nodes.contains(&node));
    let response = step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.25,
        vec![key(Key::Delete, Modifiers::NONE, true)],
    );
    assert!(response.changed && store.graph().nodes.is_empty());
}

#[test]
fn vertical_layout_and_detach_use_the_projected_preview_geometry() {
    for mode in [BranchLayoutMode::TopDown, BranchLayoutMode::BottomUp] {
        let ctx = egui::Context::default();
        let mut graph: Graph = Graph::new();
        let root = graph.add_node(topic(200., 80.).with_branch_layout(mode));
        graph.add_node(topic(200., 200.).with_branch_parent(root, 0));
        graph.add_node(topic(400., 200.).with_branch_parent(root, 1));
        let mut profile = CanvasProfile::mindmap();
        profile.scene.minimap.placement = jellyflow::MiniMapPlacement::Hidden;
        profile.drop.enable_detach_zone = true;
        let mut canvas = FlowCanvasState::new(profile);
        let mut store = GraphStore::new(graph);
        step_canvas(&ctx, &mut canvas, &mut store, 0., vec![]);
        let start = pos2(440., 220.);
        step_canvas(
            &ctx,
            &mut canvas,
            &mut store,
            0.05,
            vec![Event::PointerMoved(start), button(start, true)],
        );
        let mut move_to = |time, pos| {
            let out = run_frame(
                &ctx,
                raw_frame(time, vec![Event::PointerMoved(pos)]),
                |ui| {
                    canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut card));
                },
            );
            (
                out,
                canvas
                    .engine
                    .presentation(&store)
                    .drop_preview
                    .unwrap()
                    .intent,
            )
        };
        // The preview starts transparent, then paints on the next visual frame.
        move_to(0.10, pos2(201., 220.));
        let (out, intent) = move_to(0.12, pos2(201., 220.));
        let DropIntent::InsertSibling {
            indicator_start: a,
            indicator_end: b,
            ..
        } = intent
        else {
            panic!("{intent:?}")
        };
        assert_eq!(a.x, b.x);
        assert!(out.shapes.iter().any(|entry| {
            matches!(&entry.shape, Shape::LineSegment { points, stroke }
                if points == &[pos2(a.x, a.y), pos2(b.x, b.y)] && stroke.width == 3.)
        }));
        let (out, intent) = move_to(0.15, pos2(520., 360.));
        let DropIntent::DetachBranch { pos } = intent else {
            panic!("{intent:?}")
        };
        assert!(out.shapes.iter().any(|entry| {
            matches!(&entry.shape, Shape::Circle(c) if c.center == pos2(pos.x, pos.y) && c.radius == 8.)
        }));
    }
}

#[test]
fn external_handler_commits_press_and_release_in_one_frame() {
    let ctx = egui::Context::default();
    let mut graph: Graph = Graph::new();
    let node = graph.add_node(topic(40., 60.));
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::new(CanvasProfile::mindmap());
    let point = pos2(260., 180.);
    step_canvas(&ctx, &mut canvas, &mut store, 0., vec![]);
    canvas.begin_external_drag(ExternalDragPayload::new("clip", "Excerpt"));
    let mut calls = 0;
    run_frame(
        &ctx,
        raw_frame(0.05, vec![button(point, true), button(point, false)]),
        |ui| {
            let mut handler = |target: &mut GraphStore,
                               _: &jellyflow::CanvasView,
                               request: jellyflow::DropRequest| {
                assert_eq!(request.external_payload_id.as_deref(), Some("clip"));
                let mut batch = request.default_batch;
                calls += 1;
                batch.changes.push(GraphChange::MoveNodes(vec![(
                    node,
                    CanvasPoint::new(260., 180.),
                )]));
                DropCommitOutcome::from_apply(target.apply_change_batch(&batch), true)
            };
            let response = canvas.show(
                ui,
                &mut store,
                FlowCanvasCallbacks::new(&mut card).on_drop_handler(&mut handler),
            );
            assert!(response.drop_handled() && response.drop_committed());
            assert!(response.external_drop().is_none());
        },
    );
    assert_eq!(calls, 1);
    assert!(store.undo());
    assert!(!store.undo());
}

#[test]
fn fork_strokes_cover_both_arms_and_stems_on_mixed_and_uniform_wings() {
    let ctx = egui::Context::default();
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(topic(20., 220.));
    let upper = graph.add_node(topic(220., 120.).with_branch_parent(root, 0));
    graph.add_node(topic(220., 320.).with_branch_parent(root, 1));
    graph.add_node(topic(420., 60.).with_branch_parent(upper, 0));
    graph.add_node(topic(420., 180.).with_branch_parent(upper, 1));
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::new(
        CanvasProfile::mindmap().with_derived_structural_connectors(EdgeRoute::fork_spine()),
    );
    let mut calls = 0;
    let out = run_frame(&ctx, raw_frame(0., vec![]), |ui| {
        let mut render = card;
        let mut callbacks = FlowCanvasCallbacks::new(&mut render);
        let mut style = |_: &GraphStore, edge: EdgeStyleTarget| {
            if matches!(edge, EdgeStyleTarget::SharedTrunk { .. }) {
                return EdgeStyle::default();
            }
            calls += 1;
            let EdgeStyleTarget::Edge { item, .. } = edge else {
                panic!()
            };
            let color = if item.root_branch == Some(upper) {
                Color32::GREEN
            } else {
                Color32::RED
            };
            EdgeStyle::default().with_color(color).with_width(3.)
        };
        callbacks.edge_style = Some(&mut style);
        canvas.show(ui, &mut store, &mut callbacks);
    });
    assert_eq!(calls, 4);
    let shapes = out
        .shapes
        .iter()
        .find_map(|entry| match &entry.shape {
            Shape::Vec(shapes) if !shapes.is_empty() => Some(shapes),
            _ => None,
        })
        .unwrap();
    let [Shape::Mesh(batch)] = shapes.as_slice() else {
        panic!()
    };
    let parts: Vec<_> = crate::support::mesh_runs(batch)
        .into_iter()
        .map(Shape::mesh)
        .collect();
    let shapes = &parts;
    for (x, y, color, width) in [
        (100., 240., canvas.appearance.theme.edges.structural, 3.),
        (300., 140., Color32::GREEN, 3.),
    ] {
        let width = jellyflow::resolve_edge_visual_spec(jellyflow::EdgeVisualOptions::new(
            EdgeKind::Structural,
            1.,
            width,
        ))
        .unwrap()
        .resting_width_px;
        let junction = pos2(x + 28., y);
        let mut arms = [false; 3];
        for shape in shapes {
            if let Shape::Mesh(mesh) = shape {
                let mut rect = Rect::NOTHING;
                let mut matched_color = true;
                for vertex in &mesh.vertices {
                    if vertex.color != Color32::TRANSPARENT {
                        if vertex.color != color {
                            matched_color = false;
                            break;
                        }
                        rect.extend_with(vertex.pos);
                    }
                }
                if !matched_color || !rect.is_positive() {
                    continue;
                }
                let radius = width * 0.5;
                let has_point = |p: Pos2| {
                    mesh.vertices
                        .iter()
                        .any(|v| v.color == color && v.pos.distance(p) < 0.01)
                };
                let is_horizontal_stem = has_point(pos2(x, y))
                    && has_point(junction)
                    && has_point(pos2(x, y - radius))
                    && has_point(pos2(x, y + radius))
                    && (rect.height() - width).abs() < 0.01;
                let is_vertical_spine = has_point(junction)
                    && has_point(pos2(junction.x - radius, y))
                    && has_point(pos2(junction.x + radius, y))
                    && (rect.width() - width).abs() < 0.01
                    && rect.height() > width;
                if is_horizontal_stem {
                    arms[0] = true;
                } else if is_vertical_spine && rect.top() < y - width {
                    arms[1] = true;
                } else if is_vertical_spine && rect.bottom() > y + width {
                    arms[2] = true;
                }
            }
        }
        assert_eq!(arms, [true; 3]);
    }
}

#[test]
fn edge_splice_composes_with_drag_preview_and_undo() {
    exercise_splice(false, true);
}

#[test]
fn typed_edge_splice_uses_the_resolved_ports_in_one_atomic_commit() {
    exercise_splice(true, true);
    exercise_splice(true, false);
}

fn exercise_splice(typed: bool, compatible: bool) {
    let ctx = egui::Context::default();
    let mut graph: Graph = Graph::new();
    let left = graph.add_node(topic(40., 200.));
    let right = graph.add_node(topic(480., 200.));
    let moving = graph.add_node(topic(260., 60.));
    let (edge, anchors) = if typed {
        let from = graph.add_port(Port::new(left, "out", PortDirection::Out));
        let to = graph.add_port(Port::new(right, "in", PortDirection::In));
        graph.add_port(Port::new(moving, "other input", PortDirection::In));
        let input = graph.add_port(Port::new(moving, "chosen input", PortDirection::In));
        let output = graph.add_port(Port::new(moving, "chosen output", PortDirection::Out));
        let input = if compatible { input } else { output };
        (
            graph.add_edge(Edge::between_ports(left, from, right, to)),
            (EdgeAnchor::port(input), EdgeAnchor::port(output)),
        )
    } else {
        (
            graph.add_edge(Edge::between_nodes(left, right)),
            (EdgeAnchor::default(), EdgeAnchor::default()),
        )
    };
    let mut store = GraphStore::new(graph.clone());
    let mut canvas = FlowCanvasState::new(CanvasProfile::shader_graph());
    let drop = pos2(300., 220.);
    step_canvas(&ctx, &mut canvas, &mut store, 0., vec![]);
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.05,
        vec![button(pos2(300., 80.), true)],
    );
    let mut previews = 0;
    let mut commits = 0;
    for (time, event) in [
        (0.1, Event::PointerMoved(drop)),
        (0.15, button(drop, false)),
    ] {
        run_frame(&ctx, raw_frame(time, vec![event]), |ui| {
            let mut render = card;
            let mut callbacks = FlowCanvasCallbacks::new(&mut render);
            let mut preview = |_: &GraphStore,
                               _: &jellyflow::CanvasView,
                               slot: &jellyflow::DropPreview,
                               roots: &[NodeId]| {
                assert_eq!(roots, [moving]);
                assert_eq!(slot.target_edge, Some(edge));
                previews += 1;
                None
            };
            let mut splice = |_: &GraphStore, id, node| {
                assert_eq!((id, node), (edge, moving));
                commits += 1;
                Some(anchors)
            };
            let mut fallback = |_: &mut GraphStore, _: &jellyflow::CanvasView, _| {
                jellyflow::DropCommitOutcome::Unhandled
            };
            callbacks.on_drop_handler = Some(&mut fallback);
            callbacks.edge_splice = Some(&mut splice);
            let response = canvas.show(ui, &mut store, callbacks.on_drag_preview(&mut preview));
            if time == 0.15 {
                assert_eq!(response.drop_committed(), compatible);
                assert!(response.drop_handled());
            }
        });
    }
    assert_eq!((previews, commits), (1, 1));
    if compatible {
        assert_eq!(store.graph().edges.len(), 2);
        assert!(
            store
                .graph()
                .edges
                .values()
                .any(|edge| edge.target == moving && edge.target_anchor == anchors.0)
        );
        assert!(
            store
                .graph()
                .edges
                .values()
                .any(|edge| edge.source == moving && edge.source_anchor == anchors.1)
        );
        assert!(store.undo());
    }
    assert_eq!(store.graph(), &graph);
    assert!(!store.can_undo());
}

#[test]
fn a_partial_node_splice_does_not_emit_drop_committed() {
    use jellyflow::{ApplyOutcome, ChangeBatch, GraphChange};
    struct Partial(GraphStore);
    jellyflow::delegate_graph_source!(impl for Partial => |this| &this.0;);
    jellyflow::delegate_graph_command_target!(impl for Partial => |this| &mut this.0;
        overrides {
            fn apply_change_batch(&mut self, batch: &ChangeBatch) -> ApplyOutcome {
                let mut partial = batch.clone();
                for change in &mut partial.changes {
                    if let GraphChange::SpliceNodeOntoEdge { edge, .. } = change {
                        *change = GraphChange::Delete { nodes: vec![], edges: vec![*edge] };
                    }
                }
                self.0.apply_change_batch(&partial)
            }
        }
    );
    let ctx = egui::Context::default();
    let mut graph: Graph = Graph::new();
    let left = graph.add_node(topic(40., 200.));
    let right = graph.add_node(topic(480., 200.));
    graph.add_node(topic(260., 60.));
    graph.add_edge(Edge::between_nodes(left, right));
    let mut target = Partial(GraphStore::new(graph));
    let mut canvas = FlowCanvasState::new(CanvasProfile::shader_graph());
    let drop = pos2(300., 220.);
    for (time, events) in [
        (0., vec![]),
        (0.05, vec![button(pos2(300., 80.), true)]),
        (0.1, vec![Event::PointerMoved(drop)]),
        (0.15, vec![button(drop, false)]),
    ] {
        run_frame(&ctx, raw_frame(time, events), |ui| {
            let mut draw =
                |ui: &mut egui::Ui,
                 source: &Partial,
                 n: &mut jellyflow_egui::NodeRenderContext<'_>| {
                    card(ui, &source.0, n)
                };
            let mut splice =
                |_: &Partial, _, _| Some((EdgeAnchor::default(), EdgeAnchor::default()));
            let mut callbacks = FlowCanvasCallbacks::new(&mut draw);
            callbacks.edge_splice = Some(&mut splice);
            let response = canvas.show(ui, &mut target, &mut callbacks);
            if time == 0.15 {
                assert!(response.changed && response.drop_handled());
                assert!(!response.drop_committed());
                assert_eq!(response.committed_receipts.len(), 1);
            }
        });
    }
    assert!(target.0.graph().edges.is_empty());
}
