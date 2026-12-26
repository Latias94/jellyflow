use gpui::{
    AppContext as _, Entity, Modifiers, MouseButton, Styled as _, TestAppContext, div, hsla, point,
    px,
};
use jellyflow::{CanvasPoint, Edge, Graph, GraphStore, Node, NodeSizing};
use jellyflow_gpui::{EdgeStyle, FlowCanvas, FlowCanvasEvent, edge_style_resolver, node_renderer};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::support::{mount_canvas, mount_with_side_pane};

#[gpui::test]
fn edge_style_resolver_supports_gradients_and_animated_flow_with_zero_idle_ticks(
    cx: &mut TestAppContext,
) {
    let mut graph = Graph::<String, (), ()>::new();
    let a = graph.add_node(
        Node::new("card", CanvasPoint::new(80.0, 180.0), "A".to_owned())
            .with_sizing(NodeSizing::fixed(140.0, 70.0)),
    );
    let b = graph.add_node(
        Node::new("card", CanvasPoint::new(400.0, 180.0), "B".to_owned())
            .with_sizing(NodeSizing::fixed(140.0, 70.0)),
    );
    let edge_id = graph.add_edge(Edge::between_nodes(a, b));
    let store = cx.new(|_| GraphStore::new(graph));

    let observed_edges = Rc::new(Cell::new(0_usize));
    let observed_clone = observed_edges.clone();
    let resolver = edge_style_resolver(
        move |_src: &Entity<GraphStore<String, (), ()>>, target, _cx| {
            if target.authored_edge() == Some(edge_id) {
                observed_clone.set(observed_clone.get() + 1);
            }
            EdgeStyle::default()
                .with_gradient(hsla(0.43, 0.72, 0.56, 1.0), hsla(0.72, 0.88, 0.72, 1.0))
                .with_width(2.5)
        },
    );
    let renderer =
        node_renderer(|_src: &Entity<GraphStore<String, (), ()>>, _ctx, _, _| div().size_full());
    let (_, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new("edge-style-canvas", store, renderer, cx).with_edge_style_resolver(resolver)
    });

    assert!(
        observed_edges.get() >= 1,
        "EdgeStyleResolver must be consulted during Phase B edge painting"
    );
    let session_idle = vcx.read(|cx| !canvas.read(cx).engine().needs_tick());
    assert!(
        session_idle,
        "static gradient edge must incur zero idle ticks"
    );

    // Switch to animated marching-dash gradient and ensure paint succeeds cleanly.
    let anim_calls = Rc::new(Cell::new(0_usize));
    let anim_calls_c = anim_calls.clone();
    vcx.update(|_window, cx| {
        canvas.update(cx, |c, cx| {
            c.set_edge_style_resolver(
                Some(edge_style_resolver(
                    move |_src: &Entity<GraphStore<String, (), ()>>, _target, _cx| {
                        anim_calls_c.set(anim_calls_c.get() + 1);
                        EdgeStyle::default()
                            .with_gradient(hsla(0.43, 0.72, 0.56, 1.0), hsla(0.72, 0.88, 0.72, 1.0))
                            .with_animated(true)
                            .with_speed(48.0)
                    },
                )),
                cx,
            );
        });
    });
    vcx.refresh().expect("refresh animated gradient edge");
    assert!(anim_calls.get() >= 1);

    // Clearing the resolver stops animated edge painting cleanly.
    vcx.update(|_window, cx| {
        canvas.update(cx, |c, cx| {
            c.set_edge_style_resolver(None, cx);
        });
    });
    vcx.refresh().expect("refresh after clearing resolver");
    let still_idle = vcx.read(|cx| !canvas.read(cx).engine().needs_tick());
    assert!(still_idle);
}

#[gpui::test]
fn edge_style_resolver_can_read_parent_canvas_without_reentrancy_panic(cx: &mut TestAppContext) {
    let mut graph = Graph::<String, (), ()>::new();
    let a = graph.add_node(
        Node::new("card", CanvasPoint::new(80.0, 140.0), "A".to_owned())
            .with_sizing(NodeSizing::fixed(120.0, 60.0)),
    );
    let b = graph.add_node(
        Node::new("card", CanvasPoint::new(320.0, 140.0), "B".to_owned())
            .with_sizing(NodeSizing::fixed(120.0, 60.0)),
    );
    graph.add_edge(Edge::between_nodes(a, b));
    let store = cx.new(|_| GraphStore::new(graph));

    let observed_zoom = Rc::new(Cell::new(0.0_f32));
    let observed_clone = observed_zoom.clone();
    let (_, vcx, _canvas) = mount_canvas(cx, move |cx| {
        let weak_canvas = cx.entity().downgrade();
        let resolver = edge_style_resolver(
            move |_src: &Entity<GraphStore<String, (), ()>>, _target, cx| {
                // Reading parent FlowCanvas::engine() inside EdgeStyleResolver must NOT panic!
                if let Some(canvas_entity) = weak_canvas.upgrade() {
                    observed_clone.set(canvas_entity.read(cx).engine().viewport().zoom);
                }
                EdgeStyle::default()
                    .with_gradient(hsla(0.55, 0.75, 0.55, 1.0), hsla(0.82, 0.75, 0.65, 1.0))
            },
        );
        let renderer = node_renderer(|_src: &Entity<GraphStore<String, (), ()>>, _ctx, _, _| {
            div().size_full()
        });
        FlowCanvas::new("edge-resolver-reentrancy", store, renderer, cx)
            .with_edge_style_resolver(resolver)
    });
    let _ = vcx;
    assert!((observed_zoom.get() - 1.0).abs() < 1e-3);
}

#[gpui::test]
fn measured_label_edges_pick_the_wire_away_from_its_path(cx: &mut TestAppContext) {
    use jellyflow::{EdgeLabelPlacement, HitTarget, ViewPoint, ViewSize};
    use jellyflow_gpui::edge_label_renderer;

    for custom in [false, true] {
        let mut graph = Graph::new();
        let a = graph.add_node(Node::new("a", CanvasPoint::new(60., 80.), ()));
        let b = graph.add_node(Node::new("b", CanvasPoint::new(530., 80.), ()));
        let edge = graph.add_edge(
            Edge::between_nodes(a, b)
                .with_label("A wide label with a detached anchor")
                .with_label_placement(EdgeLabelPlacement::CanvasPoint(CanvasPoint::new(
                    360., 360.,
                ))),
        );
        let store = cx.new(|_| GraphStore::new(graph));
        let canvas = cx.new(|cx| {
            let canvas = FlowCanvas::new(
                "label",
                store,
                node_renderer(|_, _, _, _| div().size_full()),
                cx,
            );
            if custom {
                canvas.with_edge_label_renderer(edge_label_renderer(|_, _, _, _| {
                    div().w(px(280.)).h(px(36.))
                }))
            } else {
                canvas
            }
        });
        let (_, mut vcx, _) = mount_with_side_pane(cx, canvas.clone());
        let click = vcx.read(|cx| {
            let c = canvas.read(cx);
            let engine = c.engine();
            let hits = engine.hit_plan().unwrap();
            let rect = hits.edge_label_bounds(edge).unwrap();
            assert_eq!(rect.center(), Some(ViewPoint::new(360., 360.)));
            if custom {
                assert_eq!(rect.size, ViewSize::new(280., 36.));
            }
            for x in [rect.origin.x + 1., rect.origin.x + rect.size.width - 1.] {
                for y in [rect.origin.y + 1., rect.origin.y + rect.size.height - 1.] {
                    assert_eq!(
                        hits.pick(engine.view(), c.source().read(cx), ViewPoint::new(x, y)),
                        HitTarget::Edge(edge)
                    );
                }
            }
            point(px(120. + rect.origin.x + 1.), px(360.))
        });
        vcx.simulate_click(click, Modifiers::default());
        assert!(vcx.read(|cx| canvas.read(cx).selection().edges.contains(&edge)));
    }
}

#[gpui::test]
fn edge_labels_flip_below_the_hit_radius_and_stack(cx: &mut TestAppContext) {
    use jellyflow::{
        CanvasPart, CanvasProfile, EdgeLabel, EdgeRoute, ViewPoint, ViewRect, ViewSize,
    };
    use jellyflow_gpui::edge_label_renderer;

    let mut graph: Graph = Graph::new();
    let [left, right] = [40., 500.].map(|x| {
        graph.add_node(
            Node::new("card", CanvasPoint::new(x, 4.), ()).with_sizing(NodeSizing::fixed(80., 20.)),
        )
    });
    let edge = graph.add_edge(
        Edge::between_nodes(left, right)
            .with_route(EdgeRoute::orthogonal())
            .with_label("first")
            .with_extra_label(EdgeLabel::new("second")),
    );
    let store = cx.new(|_| GraphStore::new(graph));
    let hit_radius = 36.;
    let measured = Rc::new(RefCell::new([None; 2]));
    let painted = measured.clone();
    let (_, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        let mut profile = CanvasProfile::default();
        profile.scene.handle_hit_radius_px = hit_radius;
        FlowCanvas::new(
            "label-clearance",
            store,
            node_renderer(|_, _, _, _| div().size_full()),
            cx,
        )
        .with_profile(profile)
        .with_edge_label_renderer(edge_label_renderer(move |_, label, _, _| {
            let painted = painted.clone();
            let item = label.item;
            gpui::canvas(
                |_, _, _| (),
                move |bounds, (), window, _| {
                    window.paint_quad(gpui::fill(bounds, hsla(0.4, 0.7, 0.5, 1.)));
                    painted.borrow_mut()[item.label_index] = Some((bounds, item));
                },
            )
            .w(px(60.))
            .h(px(20.))
        }))
    });
    vcx.update(|_, cx| canvas.update(cx, |c, cx| assert!(c.select_edge(Some(edge), cx))));
    vcx.refresh().unwrap();

    vcx.read(|cx| {
        let canvas = canvas.read(cx);
        let engine = canvas.engine();
        let mut previous_bottom = None;
        for (slot, label) in measured.borrow().iter().enumerate() {
            let (painted, item) = label.unwrap();
            assert!(item.has_bend_handle);
            assert_eq!(item.screen_pos.y, 14.);
            let bend = point(px(item.screen_pos.x), px(item.screen_pos.y));
            assert_eq!(
                canvas.pick_detail(bend).unwrap().part,
                CanvasPart::EdgeBendHandle { edge, waypoint: 0 }
            );
            let rect = engine.edge_label_bounds_at(edge, slot).unwrap();
            assert_eq!(
                rect,
                ViewRect::new(
                    ViewPoint::new(painted.origin.x.as_f32(), painted.origin.y.as_f32()),
                    ViewSize::new(painted.size.width.as_f32(), painted.size.height.as_f32()),
                )
            );
            assert!(rect.origin.y >= item.screen_pos.y + hit_radius + 1.);
            if let Some(bottom) = previous_bottom {
                assert!(rect.origin.y >= bottom + 4.);
            }
            previous_bottom = Some(rect.origin.y + rect.size.height);
            let top_of_label = point(px(rect.center().unwrap().x), px(rect.origin.y + 0.5));
            assert_eq!(
                canvas.pick_detail(top_of_label).unwrap().part,
                CanvasPart::EdgeLabel { edge, slot }
            );
        }
    });
}

#[gpui::test]
fn marker_colors_override_shared_and_gradient_colors_per_end(cx: &mut TestAppContext) {
    use jellyflow::EdgeMarkerKind;
    use jellyflow_gpui::{EdgeStyle, edge_style_resolver};
    let mut graph = Graph::new();
    let a = graph.add_node(Node::new("a", CanvasPoint::new(40., 100.), ()));
    let b = graph.add_node(Node::new("b", CanvasPoint::new(600., 100.), ()));
    graph.add_edge(Edge::between_nodes(a, b));
    let store = cx.new(|_| GraphStore::new(graph));
    let source = gpui::hsla(0.05, 0.9, 0.5, 1.);
    let target = gpui::hsla(0.75, 0.9, 0.5, 1.);
    let common = gpui::hsla(0.35, 0.9, 0.5, 1.);
    let base = EdgeStyle::default()
        .with_gradient(source, target)
        .with_source_marker(EdgeMarkerKind::CircleOpen)
        .with_target_marker(EdgeMarkerKind::CircleOpen)
        .with_endpoint_backoff(14., 14.);
    assert_eq!(
        (base.source_marker_color, base.target_marker_color),
        (None, None)
    );
    let shared = base.with_marker_color(common);
    let custom = shared
        .with_source_marker_color(target)
        .with_target_marker_color(source);
    let (_, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new(
            "markers",
            store,
            node_renderer(|_: &Entity<GraphStore>, _, _, _| div().size_full()),
            cx,
        )
    });
    for (style, expected) in [
        (base, vec![source, target]),
        (shared, vec![common, common]),
        (custom, vec![target, source]),
        (
            custom
                .with_source_marker(EdgeMarkerKind::DiamondOpen)
                .with_target_marker(EdgeMarkerKind::Bar),
            vec![],
        ),
    ] {
        vcx.update(|_, cx| {
            canvas.update(cx, |c, cx| {
                c.set_edge_style_resolver(Some(edge_style_resolver(move |_, _, _| style)), cx);
            })
        });
        vcx.refresh().unwrap();
        vcx.update(|window, cx| {
            let bg = canvas.read(cx).appearance().theme.surface.background;
            let mut rings: Vec<_> = window
                .painted_quads()
                .into_iter()
                .filter(|q| {
                    q.border_widths.top.as_f32() > 0.
                        && [source, target, common].contains(&q.border_color)
                })
                .collect();
            rings.sort_by(|a, b| {
                a.bounds
                    .origin
                    .x
                    .as_f32()
                    .total_cmp(&b.bounds.origin.x.as_f32())
            });
            // GPUI can split a rounded quad into several masked strips with identical bounds.
            rings.dedup_by_key(|ring| ring.bounds);
            assert_eq!(rings.len(), expected.len());
            for (ring, color) in rings.iter().zip(expected) {
                assert_eq!(ring.border_color, color);
                assert_eq!(ring.background, gpui::solid_background(bg));
                assert!(
                    (ring.corner_radii.top_left.as_f32() / window.scale_factor() - 3.8).abs()
                        < 0.01
                );
            }
        });
    }
    assert!(!vcx.read(|cx| canvas.read(cx).engine().needs_tick()));
}

#[gpui::test]
fn summary_bracket_and_mixed_fork_use_independent_styles(cx: &mut TestAppContext) {
    use jellyflow::{
        BranchAttachment, BranchConnectorStyle, BranchSummary, CanvasProfile, EdgeMarkerKind,
        EdgeRoute, FloatingStrategy, NodeEmphasis,
    };
    use jellyflow_gpui::{EdgeStyle, EdgeStyleTarget, StrokeCap, edge_style_resolver};

    let mut graph: Graph = Graph::new();
    let card = |x, y| {
        Node::new("card", CanvasPoint::new(x, y), ()).with_sizing(NodeSizing::fixed(80., 40.))
    };
    let root = graph.add_node(card(100., 180.));
    let fork = graph.add_node(card(400., 100.).with_branch_parent(root, 0));
    let floating = graph.add_node(
        card(400., 260.)
            .with_branch_parent(root, 1)
            .with_branch_connector(BranchConnectorStyle::new().with_attachment(
                BranchAttachment::Floating(FloatingStrategy::RectIntersection),
            )),
    );
    let summary = graph
        .add_node(card(600., 180.).with_branch_summary(BranchSummary::new(root, [fork, floating])));
    let store = cx.new(|_| GraphStore::new(graph));
    let ink = gpui::hsla(0.8, 0.9, 0.5, 1.);
    let seen = Rc::new(RefCell::new(Vec::new()));
    let observed = seen.clone();
    let (_, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new(
            "mixed-fork",
            store,
            node_renderer(|_, _, _, _| div().size_full()),
            cx,
        )
        .with_profile(
            CanvasProfile::mindmap().with_derived_structural_connectors(EdgeRoute::fork_spine()),
        )
        .with_edge_style_resolver(edge_style_resolver(move |_, target, _| match target {
            EdgeStyleTarget::SummaryBracket { item } => {
                let jellyflow::SummaryBracketPaintItem {
                    summary_node,
                    parent,
                    branch_depth,
                    root_branch,
                    selected,
                    hovered,
                    emphasis,
                    ..
                } = *item;
                assert_eq!((summary_node, parent), (summary, root));
                assert_eq!((branch_depth, root_branch), (1, Some(summary)));
                assert_eq!(emphasis, NodeEmphasis::Normal);
                observed.borrow_mut().push((selected, hovered));
                EdgeStyle::default()
                    .with_color(ink)
                    .with_width(3.)
                    .with_dash(8., 4.)
                    .with_cap(StrokeCap::Square)
                    .with_halo(jellyflow_gpui::EdgeHalo::new(ink).with_width(2.))
                    .with_target_marker(EdgeMarkerKind::Circle)
            }
            EdgeStyleTarget::SharedTrunk { .. } => EdgeStyle::default(),
            EdgeStyleTarget::Edge { item, .. } if item.target == fork => EdgeStyle::default()
                .with_color(gpui::hsla(0.3, 0.8, 0.5, 1.))
                .with_width(5.),
            EdgeStyleTarget::Edge { item, .. } if item.target == floating => EdgeStyle::default()
                .with_color(gpui::hsla(0.6, 0.8, 0.5, 1.))
                .with_width(2.),
            _ => panic!("unexpected target {target:?}"),
        }))
    });
    assert_eq!(seen.borrow().last(), Some(&(false, false)));
    vcx.read(|cx| {
        let c = canvas.read(cx);
        let plan = c.view_snapshot().build_edge_paint_plan(
            c.source().read(cx),
            c.viewport_size(),
            &c.current_presentation(cx),
        );
        assert_eq!(plan.shared_trunks.len(), 1);
        assert_eq!(
            plan.trunk_commands(&plan.shared_trunks[0]).unwrap().len(),
            4
        );
        assert_eq!(plan.resting_edges.len(), 2);
        for item in &plan.resting_edges {
            assert_eq!(item.source_side, plan.shared_trunks[0].group.side);
            assert_eq!(item.trunk_group.is_some(), item.target == fork);
        }
    });
    // GPUI can split the circular marker into several quads with the same bounds.
    vcx.update(|window, _| {
        let quads = window.painted_quads();
        let marker = quads
            .iter()
            .find(|q| {
                q.background == gpui::solid_background(ink) && q.corner_radii.top_left.as_f32() > 0.
            })
            .expect("painted bracket endpoint");
        let center = marker.bounds.center();
        let scale = window.scale_factor();
        // Circle target marker (radius 3.8 at zoom 1.0) sits tangentially inset along the
        // brace tip arriving from spine x=552 to rim x=504 (center x = 504 + 3.8 = 507.8).
        assert!((center.x.as_f32() / scale - 507.8).abs() < 1.);
        assert!((center.y.as_f32() / scale - 300.).abs() < 1.);
    });
    let pos = point(px(630.), px(200.));
    vcx.simulate_mouse_move(pos, None, Modifiers::default());
    vcx.refresh().unwrap();
    assert_eq!(seen.borrow().last(), Some(&(false, true)));
    vcx.simulate_click(pos, Modifiers::default());
    vcx.refresh().unwrap();
    assert!(seen.borrow().last().unwrap().0);
}

#[gpui::test]
fn derived_fork_styles_and_hits_need_no_authored_edge(cx: &mut TestAppContext) {
    use jellyflow::{CanvasProfile, EdgeRoute, ViewEdgeId};
    use jellyflow_gpui::{
        EdgeStyle, EdgeStyleTarget, edge_hover_action_renderer, edge_style_resolver,
    };
    let mut graph: Graph = Graph::new();
    let card = |x, y| {
        Node::new("card", CanvasPoint::new(x, y), ()).with_sizing(NodeSizing::fixed(80., 40.))
    };
    let root = graph.add_node(card(100., 180.));
    let a = graph.add_node(card(400., 180.).with_branch_parent(root, 1));
    let b = graph.add_node(card(400., 300.).with_branch_parent(root, 2));
    let leaf = graph.add_node(card(650., 130.).with_branch_parent(a, 1));
    let store = cx.new(|_| GraphStore::new(graph));
    let red = gpui::hsla(0.01, 0.82, 0.54, 1.);
    let blue = gpui::hsla(0.58, 0.82, 0.54, 1.);
    let seen = Rc::new(RefCell::new(std::collections::BTreeSet::new()));
    let observed = seen.clone();
    let (_, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new(
            "derived-fork",
            store,
            node_renderer(|_, _, _, _| div().size_full().bg(gpui::rgb(0x36445b)).rounded_md()),
            cx,
        )
        .with_profile(
            CanvasProfile::mindmap().with_derived_structural_connectors(EdgeRoute::fork_spine()),
        )
        .with_context_menu(true)
        .with_edge_hover_action_renderer(edge_hover_action_renderer(|_, _, _, _| -> gpui::Div {
            panic!("derived branch has no authored action")
        }))
        .with_edge_style_resolver(edge_style_resolver(move |_, target, _| {
            if matches!(target, EdgeStyleTarget::SharedTrunk { .. }) {
                return EdgeStyle::default();
            }
            assert!(target.is_derived_structural());
            assert_eq!(target.authored_edge(), None);
            let EdgeStyleTarget::Edge { item, .. } = target else {
                unreachable!()
            };
            let jellyflow::EdgePaintItem {
                view_edge,
                source,
                target,
                effective_source,
                effective_target,
                branch_depth,
                root_branch,
                ..
            } = *item;
            assert_eq!(view_edge, ViewEdgeId::Structural(target));
            assert_eq!((source, target), (effective_source, effective_target));
            observed
                .borrow_mut()
                .insert((source, target, branch_depth, root_branch));
            EdgeStyle::default()
                .with_color(if root_branch == Some(a) { red } else { blue })
                .with_width(6. / f32::from(branch_depth))
        }))
    });
    assert_eq!(
        *seen.borrow(),
        [
            (root, a, 1, Some(a)),
            (root, b, 1, Some(b)),
            (a, leaf, 2, Some(a))
        ]
        .into_iter()
        .collect()
    );
    vcx.read(|cx| {
        let c = canvas.read(cx);
        let plan = c.view_snapshot().build_edge_paint_plan(
            c.source().read(cx),
            c.viewport_size(),
            &c.current_presentation(cx),
        );
        // Each parent emits its horizontal stem plus vertical spine segment as deduplicated trunks.
        assert_eq!(plan.shared_trunks.len(), 2);
        for parent in [root, a] {
            assert_eq!(
                plan.shared_trunks
                    .iter()
                    .filter(|t| t.group.parent == parent)
                    .map(|t| plan.trunk_commands(t).unwrap().len() / 2)
                    .sum::<usize>(),
                2
            );
        }
    });
    let pos = point(px(300.), px(200.));
    vcx.simulate_mouse_move(pos, None, Modifiers::default());
    vcx.refresh().unwrap();
    vcx.simulate_click(pos, Modifiers::default());
    let selection = vcx.read(|cx| canvas.read(cx).selection());
    assert!(selection.structural_branches.contains(&a));
    assert!(selection.edges.is_empty());
    let menu = Rc::new(std::cell::Cell::new(None));
    vcx.update(|_, cx| {
        let menu = menu.clone();
        cx.subscribe(&canvas, move |_, event, _| {
            if let FlowCanvasEvent::ContextMenu(request) = event {
                menu.set(Some(request.target));
            }
        })
        .detach();
    });
    vcx.simulate_mouse_down(pos, MouseButton::Right, Modifiers::default());
    vcx.simulate_mouse_up(pos, MouseButton::Right, Modifiers::default());
    assert_eq!(menu.get(), Some(jellyflow::HitTarget::StructuralBranch(a)));
}
