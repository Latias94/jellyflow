use super::*;
use jellyflow::{
    BranchAttachment, BranchConnectorStyle, BranchSummary, EdgeVisualOptions, EdgeVisualRole,
    EdgeVisualSpec, FloatingStrategy, NodeEmphasis, PathCommand, resolve_edge_visual_spec,
};
use jellyflow_egui::{EdgeHalo, StrokeCap};

const ZOOMS: [f32; 3] = [0.25, 1.0, 4.0];

fn canvas() -> FlowCanvasState {
    FlowCanvasState::new(
        CanvasProfile::mindmap().with_derived_structural_connectors(EdgeRoute::fork_spine()),
    )
}

fn draw(
    canvas: &mut FlowCanvasState,
    store: &mut GraphStore,
    zoom: f32,
    events: Vec<Event>,
    mut style: impl FnMut(EdgeStyleTarget) -> EdgeStyle,
) -> Vec<Shape> {
    let viewport = ViewportTransform::new(CanvasPoint::default(), zoom).unwrap();
    canvas.engine.set_viewport(viewport);
    let mut raw = raw_frame(0., events);
    raw.screen_rect = Some(Rect::from_min_size(Pos2::ZERO, vec2(2048., 1600.)));
    let out = run_frame(&egui::Context::default(), raw, |ui| {
        let mut render = card;
        let mut resolve = |_: &GraphStore, target: jellyflow::EdgeStyleTarget| style(target);
        let mut callbacks = FlowCanvasCallbacks::new(&mut render);
        callbacks.edge_style = Some(&mut resolve);
        canvas.show(ui, store, &mut callbacks);
    });
    assert_eq!(canvas.engine.viewport(), viewport);
    let shapes = out
        .shapes
        .into_iter()
        .find_map(|entry| match entry.shape {
            Shape::Vec(shapes) if !shapes.is_empty() => Some(shapes),
            _ => None,
        })
        .expect("missing edge layer");
    for shape in &shapes {
        match shape {
            Shape::Mesh(mesh) => {
                assert!(mesh.is_valid() && !mesh.is_empty());
                assert!(mesh.vertices.iter().all(|v| v.pos.is_finite()));
            }

            _ => panic!("unexpected edge shape: {shape:?}"),
        }
    }
    shapes
}

fn tapered() -> EdgeStyle {
    EdgeStyle::default()
        .with_taper(6.0, 1.8)
        .with_cap(StrokeCap::Butt)
}

fn structural_spec(zoom: f32, width: f32, end: f32, role: EdgeVisualRole) -> EdgeVisualSpec {
    resolve_edge_visual_spec(
        EdgeVisualOptions::new(EdgeKind::Structural, zoom, width)
            .with_end_width(end)
            .with_role(role),
    )
    .unwrap()
}

fn core(mesh: &egui::Mesh) -> impl Iterator<Item = &egui::epaint::Vertex> {
    mesh.vertices
        .iter()
        .filter(|v| v.color != Color32::TRANSPARENT)
}

fn has_section(mesh: &egui::Mesh, center: Pos2, width: f32) -> bool {
    core(mesh).any(|a| {
        (a.pos.distance(center) - width * 0.5).abs() < 0.001
            && core(mesh).any(|b| a.pos.lerp(b.pos, 0.5).distance(center) < 0.001)
    })
}

fn components(mesh: &egui::Mesh) -> usize {
    let mut links: Vec<_> = (0..mesh.vertices.len()).collect();
    fn root(links: &[usize], mut i: usize) -> usize {
        while links[i] != i {
            i = links[i];
        }
        i
    }
    for tri in mesh.indices.as_chunks::<3>().0 {
        let [a, b, c] = tri.map(|i| i as usize);
        for other in [b, c] {
            let i = root(&links, other);
            links[i] = root(&links, a);
        }
    }
    links.iter().enumerate().filter(|&(i, &j)| i == j).count()
}

#[test]
fn bottom_underline_shares_the_cubic_join_and_tapers_to_the_far_corner() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(topic(20., 40.).with_branch_connector(
        BranchConnectorStyle::new().with_route(EdgeRoute::MindmapBranch {
            curvature: 0.5,
            underline: true,
        }),
    ));
    let connector =
        BranchConnectorStyle::new().with_attachment(BranchAttachment::bottom_underline(1));
    let child = graph.add_node(
        topic(240., 140.)
            .with_branch_parent(root, 0)
            .with_branch_connector(connector),
    );
    let mut store = GraphStore::new(graph);
    for zoom in ZOOMS {
        let mut canvas = canvas();
        let shapes = draw(&mut canvas, &mut store, zoom, vec![], |_| tapered());
        let route = canvas.engine.view().structural_route(child).unwrap();
        assert!(matches!(
            route.path.commands.as_slice(),
            [
                PathCommand::MoveTo(_),
                PathCommand::CubicTo { .. },
                PathCommand::LineTo(_)
            ]
        ));
        let [Shape::Mesh(mesh)] = shapes.as_slice() else {
            panic!("expected one ribbon")
        };
        let start = pos2(100., 60.) * zoom;
        let join = pos2(240., 180.) * zoom;
        let end = pos2(320., 180.) * zoom;
        let spec = structural_spec(zoom, 6., 1.8, EdgeVisualRole::Default);
        let (start_width, end_width) = (spec.width_px, spec.end_width_px);
        assert!(has_section(mesh, start, start_width));
        assert!(has_section(mesh, end, end_width));
        assert_eq!(components(mesh), 1);
        let options = jellyflow::EdgeFlattenOptions::new(0.1)
            .for_zoom(zoom)
            .unwrap();
        let path = jellyflow::flatten_edge_path(&route.path, options).unwrap();
        let length: f32 = path
            .segments
            .iter()
            .map(|s| s.from.distance_to(s.to) * zoom)
            .sum();
        let radius = (end_width + (start_width - end_width) * join.distance(end) / length) * 0.5;
        // The underline shares its outer boundary with the final cubic's round join.
        assert!(mesh.vertices.iter().enumerate().any(|(i, v)| {
            v.color != Color32::TRANSPARENT
                && (v.pos.x - join.x).abs() < 0.001
                && (v.pos.distance(join) - radius).abs() < 0.001
                && mesh.indices.iter().filter(|&&j| j as usize == i).count() >= 3
        }));
    }
}

#[test]
fn floating_radial_ribbons_meet_both_rectangles_in_each_quadrant() {
    let mut graph: Graph = Graph::new();
    let floating = BranchConnectorStyle::new().with_attachment(BranchAttachment::Floating(
        FloatingStrategy::RectIntersection,
    ));
    let root = graph.add_node(topic(200., 160.).with_branch_connector(floating));
    let directions = [vec2(1., 1.), vec2(-1., 1.), vec2(-1., -1.), vec2(1., -1.)];
    for (order, dir) in directions.iter().enumerate() {
        graph.add_node(
            topic(200. + 150. * dir.x, 160. + 120. * dir.y).with_branch_parent(root, order as i64),
        );
    }
    let mut store = GraphStore::new(graph);
    for zoom in ZOOMS {
        let shapes = draw(&mut canvas(), &mut store, zoom, vec![], |_| tapered());
        let [Shape::Mesh(batch)] = shapes.as_slice() else {
            panic!()
        };
        let shapes: Vec<_> = crate::support::mesh_runs(batch)
            .into_iter()
            .map(Shape::mesh)
            .collect();
        assert_eq!(shapes.len(), directions.len());
        let spec = structural_spec(zoom, 6., 1.8, EdgeVisualRole::Default);
        let (start_width, end_width) = (spec.width_px, spec.end_width_px);
        for dir in directions {
            let start = (pos2(240., 180.) + vec2(25., 20.) * dir) * zoom;
            let end = (pos2(240., 180.) + vec2(125., 100.) * dir) * zoom;
            assert!(shapes.iter().any(|s| matches!(s, Shape::Mesh(mesh)
                    if has_section(mesh, start, start_width) && has_section(mesh, end, end_width)
                        && components(mesh) == 1)));
        }
    }
}

#[test]
fn only_fork_members_contribute_to_the_shared_stroke() {
    // The thin nearest-side branch joins the fork only beyond the junction.
    for (x, width) in [(128., 4.), (260., 1.)] {
        check_shared_stroke(x, width);
    }
}

fn check_shared_stroke(nearest_x: f32, expected_width: f32) {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(topic(20., 140.));
    let upper = graph.add_node(topic(260., 20.).with_branch_parent(root, 0));
    let lower = graph.add_node(topic(260., 260.).with_branch_parent(root, 3));
    let floating = graph.add_node(
        topic(260., 90.)
            .with_branch_parent(root, 1)
            .with_branch_connector(BranchConnectorStyle::new().with_attachment(
                BranchAttachment::Floating(FloatingStrategy::RectIntersection),
            )),
    );
    graph.add_node(
        topic(nearest_x, 190.)
            .with_branch_parent(root, 2)
            .with_branch_connector(
                BranchConnectorStyle::new()
                    .with_attachment(BranchAttachment::Floating(FloatingStrategy::NearestSide)),
            ),
    );
    let mut store = GraphStore::new(graph);
    for zoom in ZOOMS {
        let shapes = draw(&mut canvas(), &mut store, zoom, vec![], |edge| {
            if matches!(edge, EdgeStyleTarget::SharedTrunk { .. }) {
                return EdgeStyle::default();
            }
            let EdgeStyleTarget::Edge { item, .. } = edge else {
                panic!()
            };
            let target = item.target;
            let (color, width) = if target == upper {
                (Color32::GOLD, 5.)
            } else if target == lower {
                (Color32::GOLD, 4.)
            } else if target == floating {
                (Color32::RED, 1.)
            } else {
                (Color32::GOLD, 1.)
            };
            EdgeStyle::default().with_color(color).with_width(width)
        });
        let joint = pos2(128., 160.) * zoom;
        let width = structural_spec(
            zoom,
            expected_width,
            expected_width,
            EdgeVisualRole::Default,
        )
        .resting_width_px;
        let [Shape::Mesh(batch)] = shapes.as_slice() else {
            panic!()
        };
        let shapes: Vec<_> = crate::support::mesh_runs(batch)
            .into_iter()
            .map(Shape::mesh)
            .collect();
        for shape in &shapes[..3] {
            let Shape::Mesh(mesh) = shape else {
                panic!("missing fork trunk")
            };
            assert!(has_section(mesh, joint, width));
            assert!(core(mesh).all(|v| v.color == Color32::GOLD));
            assert!(core(mesh).any(|v| v.pos == joint));
        }
        let Shape::Mesh(stem) = &shapes[0] else {
            unreachable!()
        };
        assert!(has_section(stem, pos2(100., 160.) * zoom, width));
        assert_eq!(shapes.len(), 7);
        assert!(
            shapes[3..]
                .iter()
                .all(|s| matches!(s, Shape::Mesh(m) if components(m) == 1))
        );
    }
}

#[test]
fn summary_bracket_resolves_once_and_follows_summary_node_state() {
    let mut graph: Graph = Graph::new();
    let parent = graph.add_node(topic(20., 120.));
    let first = graph.add_node(topic(180., 40.).with_branch_parent(parent, 0));
    let last = graph.add_node(topic(180., 200.).with_branch_parent(parent, 1));
    let summary = graph
        .add_node(topic(340., 120.).with_branch_summary(BranchSummary::new(parent, [first, last])));
    let mut store = GraphStore::new(graph);
    for zoom in ZOOMS {
        for (selected, hovered, emphasis, role) in [
            (false, false, NodeEmphasis::Normal, EdgeVisualRole::Default),
            (true, false, NodeEmphasis::Normal, EdgeVisualRole::Selected),
            (false, true, NodeEmphasis::Normal, EdgeVisualRole::Hovered),
            (false, false, NodeEmphasis::Dimmed, EdgeVisualRole::Dimmed),
        ] {
            let mut canvas = canvas();
            canvas.set_motion_profile(jellyflow::MotionProfile::instant());
            let mut events = Vec::new();
            if selected {
                let mut selection = Selection::default();
                selection.select_node(summary, SelectionMode::Replace);
                canvas.engine.set_selection(&store, selection);
            }
            if hovered {
                events.push(Event::PointerMoved(pos2(380., 140.) * zoom));
            }
            if emphasis == NodeEmphasis::Dimmed {
                canvas.engine.set_emphasis_mode(EmphasisMode::Custom {
                    nodes: [parent].into(),
                    edges: Default::default(),
                });
            }
            let mut seen = Vec::new();
            let shapes = draw(&mut canvas, &mut store, zoom, events, |target| {
                let EdgeStyleTarget::SummaryBracket { item } = target else {
                    return EdgeStyle::default();
                };
                seen.push((
                    item.summary_node,
                    item.parent,
                    item.branch_depth,
                    item.root_branch,
                    item.selected,
                    item.hovered,
                    item.emphasis,
                ));
                let style = EdgeStyle::default()
                    .with_color(Color32::GOLD)
                    .with_width(3.)
                    .with_cap(StrokeCap::Butt);
                if selected || hovered {
                    style
                } else {
                    style
                        .with_halo(EdgeHalo::new(Color32::GREEN).with_width(2.))
                        .with_dash(9., 6.)
                }
            });
            assert_eq!(
                seen,
                [(
                    summary,
                    parent,
                    1,
                    Some(summary),
                    selected,
                    hovered,
                    emphasis
                )]
            );
            let Some(Shape::Mesh(batch)) = shapes.last() else {
                panic!()
            };
            let mut layers = Vec::<egui::Mesh>::new();
            for run in crate::support::mesh_runs(batch) {
                if layers
                    .last()
                    .is_none_or(|m| m.vertices[0].color != run.vertices[0].color)
                {
                    layers.push(run);
                } else {
                    layers.last_mut().unwrap().append(run);
                }
            }
            let [.., halo, stroke] = layers.as_slice() else {
                panic!("missing bracket or halo")
            };
            let start = pos2(276., 40.) * zoom;
            let spec = structural_spec(zoom, 3., 3., role);
            let width = spec.width_px;
            assert!(has_section(stroke, start, width));
            assert!(has_section(halo, start, width));
            if selected || hovered {
                assert_eq!(
                    halo.vertices[0].color,
                    Color32::GOLD.gamma_multiply(spec.halo_alpha)
                );
                assert_eq!(stroke.vertices[0].color, Color32::GOLD);
                let apex = pos2(340., 140.) * zoom;
                for (mesh, fringe) in [
                    (stroke, 0.65),
                    (halo, jellyflow::halo_per_side_spread_px(spec.halo_width_px)),
                ] {
                    let right = mesh.calc_bounds().right();
                    let expected = apex.x + width * 0.5 + fringe;
                    assert!((expected - 0.1..=expected + 0.001).contains(&right));
                    assert_eq!(components(mesh), 1);
                }
                assert!(has_section(stroke, pos2(276., 240.) * zoom, width));
            } else {
                let opacity = if emphasis == NodeEmphasis::Dimmed {
                    canvas.appearance.chrome.dimmed_edge_opacity
                } else {
                    1.0
                };
                assert_eq!(
                    halo.vertices[0].color,
                    Color32::GREEN.gamma_multiply(opacity)
                );
                assert_eq!(
                    stroke.vertices[0].color,
                    Color32::GOLD.gamma_multiply(opacity)
                );
                let dashes = components(stroke);
                assert!(dashes > 1);
                assert_eq!(dashes, components(halo));
            }
        }
    }
}

#[test]
fn bracket_variants_use_the_planned_contours_once() {
    use jellyflow::SummaryBracketShape::*;
    let mut graph: Graph = Graph::new();
    let parent = graph.add_node(topic(20., 120.));
    let first = graph.add_node(topic(180., 40.).with_branch_parent(parent, 0));
    let last = graph.add_node(topic(180., 200.).with_branch_parent(parent, 1));
    graph
        .add_node(topic(340., 120.).with_branch_summary(BranchSummary::new(parent, [first, last])));
    let mut store = GraphStore::new(graph);
    let mut canvas = canvas();
    let mut counts = Vec::new();
    for shape in [CurlyBrace, SquareBracket, StraightBar] {
        let mut scene = canvas.engine.profile().scene;
        scene.summary_bracket_shape = shape;
        canvas.set_scene_settings(scene);
        let mut calls = 0;
        let shapes = draw(&mut canvas, &mut store, 1., vec![], |target| {
            if let EdgeStyleTarget::SummaryBracket { item } = target {
                assert_eq!(item.shape, shape);
                calls += 1;
                EdgeStyle::default()
                    .with_cap(StrokeCap::Butt)
                    .with_color(Color32::GOLD)
            } else {
                EdgeStyle::default()
            }
        });
        assert_eq!(calls, 1);
        let count = shapes
            .iter()
            .filter_map(|s| {
                if let Shape::Mesh(m) = s {
                    Some(m)
                } else {
                    None
                }
            })
            .flat_map(|m| &m.vertices)
            .filter(|v| v.color == Color32::GOLD)
            .count();
        counts.push(count);
    }
    assert!(
        counts[0] > counts[1] && counts[1] > counts[2] && counts[2] > 0,
        "{counts:?}"
    );
}
