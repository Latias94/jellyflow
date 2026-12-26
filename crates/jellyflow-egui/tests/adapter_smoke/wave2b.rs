use super::support::{button, card, key, mesh_runs, raw_frame, run_frame, step_canvas};
use egui::{Color32, Event, Key, Modifiers, Shape, pos2, vec2};
use jellyflow::{
    ApplyOutcome, CanvasPoint, CanvasProfile, CanvasSize, ChangeReceipt, DebugOverlayOptions, Edge,
    EdgeCrossingPolicy, EdgeId, EdgeMarkerKind, EdgeRoute, Graph, GraphChange, GraphStore,
    MotionProfile, Node, OffscreenIndicatorPolicy, StrokeCap,
};
use jellyflow_egui::{
    CanvasTheme, EdgeHalo, EdgeStyle, FlowCanvasCallbacks, FlowCanvasState, NodeRenderContext,
};

fn node(x: f32, y: f32) -> Node {
    Node::new("step", CanvasPoint::new(x, y), ()).with_fixed_size(CanvasSize::new(100., 60.))
}

fn remote(store: &mut GraphStore, change: GraphChange) -> ChangeReceipt {
    let ApplyOutcome::Applied(receipt) = store.apply_remote_changes(&[change]).unwrap() else {
        panic!("expected remote change")
    };
    receipt
}

#[test]
fn deleted_card_and_edge_exit_with_retained_facts_then_stop_repainting() {
    let mut graph = Graph::new();
    let id = graph.add_node(node(60., 120.));
    let other = graph.add_node(node(380., 120.));
    graph.add_edge(Edge::between_nodes(id, other));
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default();
    let ctx = egui::Context::default();
    step_canvas(&ctx, &mut canvas, &mut store, 0., vec![]);
    remote(
        &mut store,
        GraphChange::Delete {
            nodes: vec![id],
            edges: vec![],
        },
    );
    let mut last = (101., 255);
    for i in 1..=22 {
        let mut exits = 0;
        let out = run_frame(&ctx, raw_frame(i as f64 * 0.02, vec![]), |ui| {
            let mut render =
                |ui: &mut egui::Ui, source: &GraphStore, n: &mut NodeRenderContext<'_>| {
                    assert_ne!(n.id(), id, "a ghost cannot access deleted payloads");
                    card(ui, source, n);
                };
            let mut style = |_: &GraphStore, target: jellyflow::EdgeStyleTarget| {
                assert!(matches!(
                    target,
                    jellyflow::EdgeStyleTarget::ExitingEdge { .. }
                ));
                exits += 1;
                EdgeStyle::default().with_color(Color32::RED)
            };
            canvas.show(
                ui,
                &mut store,
                &mut FlowCanvasCallbacks::new(&mut render).with_edge_style_resolver(&mut style),
            );
        });
        let ghost = out.shapes.iter().find_map(|s| match &s.shape {
            Shape::Vec(v) => match v.as_slice() {
                [
                    Shape::Mesh(edge),
                    Shape::Mesh(arrow),
                    Shape::Rect(body),
                    Shape::Rect(border),
                ] => Some((edge, arrow, body, border)),
                _ => None,
            },
            _ => None,
        });
        let delay = out.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
        assert!(!canvas.engine.needs_tick());
        if i <= 5 {
            let (edge, arrow, body, border) = ghost.expect("visible vector snapshot");
            assert!(
                arrow
                    .vertices
                    .iter()
                    .any(|v| v.color.r() > 0 && v.color.g() == 0)
            );
            assert_eq!(exits, 1);
            assert!(
                edge.vertices
                    .iter()
                    .any(|v| v.color.r() > 0 && v.color.g() == 0)
                    && border.stroke.color.a() > 0
            );
            assert_eq!(body.rect.center(), pos2(110., 150.));
            assert!(body.rect.width() < last.0 && body.fill.a() < last.1);
            last = (body.rect.width(), body.fill.a());
            assert!(canvas.engine.needs_visual_frame() && canvas.request_repaint_if_needed(&ctx));
            assert!(delay.is_zero());
        } else if i >= 15 {
            assert_eq!(exits, 0);
            assert!(ghost.is_none());
            assert!(!canvas.engine.needs_visual_frame() && !canvas.request_repaint_if_needed(&ctx));
            assert!(delay.as_secs_f32() > 1.);
        }
    }
}

fn settle_selection(ctx: &egui::Context, canvas: &mut FlowCanvasState, store: &mut GraphStore) {
    for i in 0..=10 {
        step_canvas(ctx, canvas, store, i as f64 * 0.05, vec![]);
    }
    assert!(!canvas.engine.needs_visual_frame());
}

#[test]
fn remote_receipts_reconcile_selection_and_animate_only_requested_moves() {
    let mut graph = Graph::new();
    let id = graph.add_node(node(30., 100.));
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default();
    canvas.set_motion_profile(MotionProfile::fluid());
    assert_eq!(canvas.engine.profile().motion, MotionProfile::fluid());
    canvas.select_node(&store, Some(id));
    let ctx = egui::Context::default();
    settle_selection(&ctx, &mut canvas, &mut store);
    let start = CanvasPoint::new(160., 100.);
    let end = CanvasPoint::new(420., 110.);
    let receipt = remote(&mut store, GraphChange::MoveNodes(vec![(id, start)]));
    assert!(canvas.sync_remote_receipt(&store, &receipt).redraw);
    assert_eq!(canvas.engine.presented_pos(id), Some(start));
    let receipt = remote(&mut store, GraphChange::MoveNodes(vec![(id, end)]));
    assert!(
        canvas
            .sync_remote_receipt_animated(&store, &receipt)
            .needs_tick
    );
    assert_eq!(canvas.engine.presented_pos(id), Some(start));
    step_canvas(&ctx, &mut canvas, &mut store, 1.0, vec![]);
    assert_eq!(canvas.engine.presented_pos(id), Some(start));
    step_canvas(&ctx, &mut canvas, &mut store, 1.01, vec![]);
    let x = canvas.engine.presented_pos(id).unwrap().x;
    assert!(start.x < x && x < end.x);
    for i in 1..40 {
        step_canvas(&ctx, &mut canvas, &mut store, 1.0 + i as f64 * 0.05, vec![]);
    }
    assert_eq!(canvas.engine.presented_pos(id), Some(end));
    assert_eq!(canvas.diagnostics().selected_nodes, 1);
    let receipt = remote(
        &mut store,
        GraphChange::Delete {
            nodes: vec![id],
            edges: vec![],
        },
    );
    let effects = canvas.sync_remote_receipt(&store, &receipt);
    assert!(effects.redraw && effects.needs_visual_frame);
    assert_eq!(canvas.diagnostics().selected_nodes, 0);
    assert_eq!(canvas.diagnostics().total_nodes, 0);
}

fn crossing_graph() -> GraphStore {
    let mut graph = Graph::new();
    let [a, b, c, d] = [(20., 200.), (520., 200.), (270., 100.), (270., 330.)]
        .map(|(x, y)| graph.add_node(node(x, y)));
    for (id, from, to) in [(1, a, b), (2, c, d)] {
        graph.add_edge(
            Edge::between_nodes(from, to)
                .with_id(EdgeId::from_u64(id))
                .with_route(EdgeRoute::Straight),
        );
    }
    GraphStore::new(graph)
}

#[test]
fn crossing_breaks_only_the_lower_shaft_at_its_arc_distances() {
    let ctx = egui::Context::default();
    for policy in [
        EdgeCrossingPolicy::Off,
        EdgeCrossingPolicy::subtle(),
        EdgeCrossingPolicy::Bridge {
            width_px: 16.,
            max_crossings: 12,
        },
        EdgeCrossingPolicy::Halo {
            width_px: 16.,
            max_crossings: 12,
        },
    ] {
        let mut profile = CanvasProfile::default();
        profile.scene.edge_crossings = policy;
        let enabled = matches!(
            policy,
            EdgeCrossingPolicy::Gap { .. } | EdgeCrossingPolicy::Halo { .. }
        );
        let mut canvas = FlowCanvasState::new(profile);
        let mut store = crossing_graph();
        let out = run_frame(&ctx, raw_frame(0., vec![]), |ui| {
            let mut style = |_: &GraphStore, _: jellyflow::EdgeStyleTarget| {
                EdgeStyle::default()
                    .with_solid()
                    .with_cap(StrokeCap::Butt)
                    .with_target_marker(EdgeMarkerKind::None)
            };
            let mut draw = card;
            let mut callbacks = FlowCanvasCallbacks::new(&mut draw);
            callbacks.edge_style = Some(&mut style);
            canvas.show(ui, &mut store, &mut callbacks);
        });
        let mesh = out
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Vec(v) => match v.as_slice() {
                    [Shape::Mesh(m)] => Some(m),
                    _ => None,
                },
                _ => None,
            })
            .unwrap();
        let runs = mesh_runs(mesh);
        assert_eq!(runs.len(), if enabled { 3 } else { 2 });
        let extents: Vec<_> = runs
            .iter()
            .map(|m| super::support::color_bounds(m, canvas.appearance.theme.edges.flow))
            .collect();
        if matches!(policy, EdgeCrossingPolicy::Bridge { .. }) {
            assert!(extents[0].top() < 224.);
        } else if matches!(policy, EdgeCrossingPolicy::Halo { .. }) {
            assert!((extents[0].right() - 312.).abs() < 0.01);
            assert!(
                runs[0]
                    .vertices
                    .iter()
                    .filter(|v| v.pos.x > 315.)
                    .all(|v| v.color.a() < 2)
            );
        } else if enabled {
            assert_eq!(extents[0].right(), 315.);
            assert_eq!(extents[1].left(), 325.);
        }
        assert!(extents.last().unwrap().contains(pos2(320., 230.)));
    }
}

#[test]
fn overlay_is_click_through_even_directly_under_the_hud() {
    for options in [DebugOverlayOptions::Off, DebugOverlayOptions::all()] {
        let ctx = egui::Context::default();
        let mut graph = Graph::new();
        let id = graph.add_node(node(18., 18.));
        let mut store = GraphStore::new(graph);
        let mut canvas = FlowCanvasState::default();
        assert_eq!(canvas.debug_overlay(), DebugOverlayOptions::Off);
        canvas.set_debug_overlay(options);
        assert_eq!(canvas.debug_overlay(), options);
        let mut count = 0;
        let host = egui::Rect::from_min_size(pos2(300., 160.), vec2(40., 24.));
        let out = run_frame(&ctx, raw_frame(0., vec![]), |ui| {
            let mut paint =
                |_: &egui::Painter, _: &GraphStore, c: &jellyflow_egui::CanvasPaintContext| {
                    if c.layer() == jellyflow::CanvasPaintLayer::AboveForeground {
                        c.register_host_part(jellyflow::HostPartId(42), host);
                    }
                };
            let mut draw = card;
            let mut callbacks = FlowCanvasCallbacks::new(&mut draw);
            callbacks.on_paint_layer(&mut paint);
            canvas.show(ui, &mut store, &mut callbacks);
        });
        let bounds = egui::Rect::from_min_size(pos2(18., 18.), vec2(100., 60.)).expand(2.);
        let spatial = out.shapes.iter().any(
            |s| matches!(&s.shape, Shape::Rect(r) if r.rect == bounds && r.stroke.width == 1.),
        );
        let hit = out.shapes.iter().any(
            |s| matches!(&s.shape, Shape::Path(p) if p.points == [host.min,host.min+vec2(4.,0.)]),
        );
        assert_eq!((spatial, hit), (options.is_active(), options.is_active()));
        for s in &out.shapes {
            if let Shape::Text(text) = &s.shape {
                let label = text.galley.text();
                if label.contains("1 mounted") && label.contains("Visual") || label == "FULL" {
                    count += 1;
                }
            }
        }
        assert_eq!(count, if options.is_active() { 2 } else { 0 });
        let pos = pos2(42., 40.);
        step_canvas(
            &ctx,
            &mut canvas,
            &mut store,
            0.05,
            vec![
                Event::PointerMoved(pos),
                button(pos, true),
                button(pos, false),
            ],
        );
        assert!(canvas.engine.view().selection().nodes.contains(&id));
    }
}

#[test]
fn batches_keep_per_edge_layers_and_restart_after_a_marker() {
    let mut graph = Graph::new();
    for i in 0..4 {
        let a = graph.add_node(node(40., 40. + 90. * i as f32));
        let b = graph.add_node(node(460., 40. + 90. * i as f32));
        graph.add_edge(
            Edge::between_nodes(a, b)
                .with_id(EdgeId::from_u64(i + 1))
                .with_route(EdgeRoute::Straight),
        );
    }
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default();
    let ctx = egui::Context::default();
    let colors = [Color32::RED, Color32::GREEN, Color32::BLUE, Color32::YELLOW];
    let out = run_frame(&ctx, raw_frame(0., vec![]), |ui| {
        let mut i = 0;
        let mut style = |_: &GraphStore, _: jellyflow::EdgeStyleTarget| {
            let color = colors[i];
            i += 1;
            EdgeStyle::default()
                .with_color(color)
                .with_halo(EdgeHalo::new(color.gamma_multiply(0.5)).with_width(3.))
                .with_target_marker(if i == 2 {
                    EdgeMarkerKind::Circle
                } else {
                    EdgeMarkerKind::None
                })
        };
        let mut draw = card;
        let mut cb = FlowCanvasCallbacks::new(&mut draw);
        cb.edge_style = Some(&mut style);
        canvas.show(ui, &mut store, &mut cb);
    });
    let (first, marker, second) = out
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            Shape::Vec(v) => match v.as_slice() {
                [Shape::Mesh(a), Shape::Circle(marker), Shape::Mesh(b)] => Some((a, marker, b)),
                _ => None,
            },
            _ => None,
        })
        .expect("one mesh on each side of the marker");
    assert_eq!(marker.fill, colors[1]);
    for (mesh, pair) in [(first, &colors[..2]), (second, &colors[2..])] {
        let runs = mesh_runs(mesh);
        let inks: Vec<_> = runs.iter().map(|m| m.vertices[0].color).collect();
        assert_eq!(
            inks,
            [
                pair[0].gamma_multiply(0.5),
                pair[0],
                pair[1].gamma_multiply(0.5),
                pair[1]
            ]
        );
    }
}

#[test]
fn wheel_deadline_follows_generation_and_document_without_idle_ticks() {
    let ctx = egui::Context::default();
    let mut store = crossing_graph();
    let mut canvas =
        FlowCanvasState::default().with_viewport_settle_delay(std::time::Duration::from_millis(80));
    let wheel = || {
        vec![
            Event::PointerMoved(pos2(175., 70.)),
            Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(0., -5.),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
                modifiers: Modifiers::NONE,
            },
        ]
    };
    step_canvas(&ctx, &mut canvas, &mut store, 0., vec![]);
    step_canvas(&ctx, &mut canvas, &mut store, 0.1, wheel());
    let first = canvas.engine.pending_viewport_settle_wake().unwrap();
    assert!(!canvas.engine.needs_tick());
    step_canvas(&ctx, &mut canvas, &mut store, 0.14, wheel());
    let next = canvas.engine.pending_viewport_settle_wake().unwrap();
    assert_ne!(first.generation, next.generation);
    assert_eq!(first.document, next.document);
    assert_eq!(
        step_canvas(&ctx, &mut canvas, &mut store, 0.19, vec![]).viewport_settled(),
        None
    );
    assert_eq!(canvas.engine.pending_viewport_settle_wake(), Some(next));
    let snapshot = step_canvas(&ctx, &mut canvas, &mut store, 0.22, vec![])
        .viewport_settled()
        .unwrap();
    assert_eq!(snapshot.viewport, canvas.engine.viewport());
    assert!(canvas.engine.pending_viewport_settle_wake().is_none());
    step_canvas(&ctx, &mut canvas, &mut store, 0.3, wheel());
    assert!(canvas.engine.pending_viewport_settle_wake().is_some());
    let mut other = crossing_graph();
    for t in [0.32, 0.39, 0.50] {
        assert_eq!(
            step_canvas(&ctx, &mut canvas, &mut other, t, vec![]).viewport_settled(),
            None
        );
        assert!(canvas.engine.pending_viewport_settle_wake().is_none());
    }
}

#[test]
fn selected_cards_have_dual_keyboard_rings_and_clustered_offscreen_counts() {
    for theme in [
        CanvasTheme::light(),
        CanvasTheme::dark(),
        CanvasTheme::high_contrast_light(),
        CanvasTheme::high_contrast_dark(),
    ] {
        let mut graph = Graph::new();
        let left = graph.add_node(node(50., 180.));
        let right = graph.add_node(node(280., 180.));
        let far = graph.add_node(node(1450., 200.));
        graph.add_node(node(1550., 200.));
        let mut store = GraphStore::new(graph);
        let ctx = egui::Context::default();
        let mut profile = CanvasProfile::workflow();
        profile.scene.offscreen_indicators = OffscreenIndicatorPolicy::standard();
        let mut canvas = FlowCanvasState::new(profile);
        canvas.appearance.theme = theme.clone();
        canvas.select_node(&store, Some(left));
        step_canvas(&ctx, &mut canvas, &mut store, 0., vec![]);
        canvas.request_focus(&ctx);
        let out = run_frame(
            &ctx,
            raw_frame(0.05, vec![key(Key::ArrowRight, Modifiers::NONE, true)]),
            |ui| {
                let mut rounded =
                    |ui: &mut egui::Ui, store: &GraphStore, n: &mut NodeRenderContext<'_>| {
                        card(ui, store, n);
                        n.chrome_hint.corner_radius = Some(13.);
                    };
                canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut rounded));
            },
        );
        assert!(canvas.engine.view().selection().nodes.contains(&right));
        assert!(canvas.engine.keyboard_focus_visible());
        assert!(out.shapes.windows(2).any(|w| {
            let (Shape::Rect(inner), Shape::Rect(outer)) = (&w[0].shape, &w[1].shape) else {
                return false;
            };
            inner.stroke.color == theme.surface.background
                && outer.stroke.color == theme.interaction.focus
                && inner.corner_radius.nw == 13
                && outer.corner_radius.nw == 15
                && inner.rect.expand(2.) == outer.rect
                && inner.rect.contains(pos2(330., 210.))
        }));
        assert!(out.shapes.iter().any(
            |s| matches!(&s.shape, Shape::Text(t) if t.galley.text() == "2" && t.pos.x > 590.)
        ));
        canvas.select_node(&store, Some(far));
        let selected = run_frame(&ctx, raw_frame(0.1, vec![]), |ui| {
            canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut card));
        });
        assert!(selected.shapes.iter().any(|s| {
            matches!(&s.shape, Shape::Rect(r) if r.rect.left() > 580. && r.stroke == egui::Stroke::new(2., theme.interaction.accent))
        }));
    }
}

#[test]
fn hover_only_repaints_until_the_optical_transition_finishes() {
    let mut canvas = FlowCanvasState::default();
    let ctx = egui::Context::default();
    let mut store = crossing_graph();
    step_canvas(&ctx, &mut canvas, &mut store, 0., vec![]);
    for i in 1..=25 {
        let events = if i == 1 {
            vec![Event::PointerMoved(pos2(60., 225.))]
        } else {
            vec![]
        };
        let mut hover = None;
        let out = run_frame(&ctx, raw_frame(0.5 + i as f64 * 0.02, events), |ui| {
            let mut render =
                |ui: &mut egui::Ui, store: &GraphStore, n: &mut NodeRenderContext<'_>| {
                    if n.rect.contains(pos2(60., 225.)) {
                        hover = Some(n.item.hover_progress);
                    }
                    card(ui, store, n);
                };
            canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut render));
        });
        if i == 1 {
            assert_eq!(hover, Some(0.));
        } else if i == 2 {
            let progress = hover.unwrap();
            assert!(progress > 0. && progress < 1.);
        }
        let delay = out.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
        assert!(!canvas.engine.needs_tick());
        if i <= 4 {
            assert!(canvas.diagnostics().needs_tick.optical_animation);
            assert!(delay.is_zero() && canvas.request_repaint_if_needed(&ctx));
        } else if i >= 23 {
            assert!(!canvas.engine.needs_visual_frame());
            assert!(!canvas.request_repaint_if_needed(&ctx));
            assert!(delay.as_secs_f32() > 1.);
        }
    }
}

#[test]
fn native_delete_after_idle_paints_the_full_exit_snapshot_before_fading() {
    let ctx = egui::Context::default();
    let mut graph = Graph::new();
    let id = graph.add_node(node(60., 120.));
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default();
    canvas.select_node(&store, Some(id));
    settle_selection(&ctx, &mut canvas, &mut store);
    canvas.request_focus(&ctx);
    let mut ghost = |time, events| {
        let out = run_frame(&ctx, raw_frame(time, events), |ui| {
            canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut card));
        });
        assert!(store.graph().nodes.is_empty());
        out.shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Vec(shapes) => match shapes.as_slice() {
                    [Shape::Rect(body), Shape::Rect(_)] => Some((body.rect.width(), body.fill.a())),
                    _ => None,
                },
                _ => None,
            })
            .expect("exit snapshot")
    };
    assert_eq!(
        ghost(1.0, vec![key(Key::Delete, Modifiers::NONE, true)]),
        (100., 255)
    );
    let (width, alpha) = ghost(1.01, vec![]);
    assert!(width < 100. && (200..255).contains(&alpha));
}

#[test]
fn native_brackets_cycle_downstream_peers_in_both_directions() {
    let ctx = egui::Context::default();
    let mut graph = Graph::new();
    let root = graph.add_node(node(30., 190.));
    let peers = [90., 200., 310.].map(|y| graph.add_node(node(300., y)));
    for peer in peers {
        graph.add_edge(Edge::between_nodes(root, peer));
    }
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::new(CanvasProfile::workflow());
    canvas.select_node(&store, Some(root));
    step_canvas(&ctx, &mut canvas, &mut store, 0., vec![]);
    canvas.request_focus(&ctx);
    for (time, k, mods, expected) in [
        (0.1, Key::ArrowDown, Modifiers::ALT, peers[0]),
        (0.2, Key::CloseBracket, Modifiers::NONE, peers[1]),
        (0.3, Key::OpenBracket, Modifiers::NONE, peers[0]),
        (0.4, Key::OpenBracket, Modifiers::NONE, peers[2]),
    ] {
        step_canvas(
            &ctx,
            &mut canvas,
            &mut store,
            time,
            vec![key(k, mods, true), key(k, mods, false)],
        );
        assert_eq!(
            canvas.engine.view().selection().nodes.first(),
            Some(&expected)
        );
    }
}

#[test]
fn dimmed_container_wash_precedes_edges_and_highlighted_children() {
    let ctx = egui::Context::default();
    let mut graph = Graph::new();
    let group = graph.add_node(
        Node::container_frame(
            "group",
            jellyflow::CanvasRect::new(CanvasPoint::new(20., 40.), CanvasSize::new(540., 300.)),
            (),
        )
        .with_z_index(-1),
    );
    let children = [60., 360.].map(|x| graph.add_node(node(x, 120.).with_container(group)));
    graph.add_edge(Edge::between_nodes(children[0], children[1]));
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default();
    canvas.set_motion_profile(MotionProfile::instant());
    canvas.engine.sync(&store);
    canvas.set_emphasis_mode(jellyflow::EmphasisMode::custom_nodes(children));
    let wash = canvas
        .appearance
        .theme
        .surface
        .background
        .gamma_multiply(0.12);
    let out = run_frame(&ctx, raw_frame(0., vec![]), |ui| {
        let mut render = |ui: &mut egui::Ui, store: &GraphStore, n: &mut NodeRenderContext<'_>| {
            let color = if n.id() == group {
                Color32::DARK_GREEN
            } else {
                Color32::GOLD
            };
            ui.painter().rect_filled(n.rect, 0, color);
            card(ui, store, n);
        };
        canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut render));
    });
    let index = |color| {
        out.shapes
            .iter()
            .position(|s| matches!(&s.shape, Shape::Rect(r) if r.fill == color))
            .unwrap()
    };
    let edge = out.shapes.iter().position(|s| matches!(&s.shape, Shape::Vec(v) if v.iter().any(|shape| matches!(shape, Shape::Mesh(_))))).unwrap();
    assert!(index(Color32::DARK_GREEN) < index(wash));
    assert!(index(wash) < edge && edge < index(Color32::GOLD));
    assert_eq!(
        out.shapes
            .iter()
            .filter(|s| matches!(&s.shape, Shape::Rect(r) if r.fill == wash))
            .count(),
        1
    );
}
