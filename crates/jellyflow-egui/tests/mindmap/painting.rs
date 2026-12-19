use super::*;
use jellyflow::{
    BranchAttachment, BranchConnectorStyle, BranchSummary, FloatingStrategy, NodeEmphasis,
    PathCommand,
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
        let mut resolve = |_: &GraphStore, target| style(target);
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
            Shape::LineSegment { points, stroke } => {
                assert!(points.iter().all(|p| p.is_finite()) && stroke.width.is_finite());
            }
            _ => panic!("unexpected edge shape: {shape:?}"),
        }
    }
    shapes
}

fn tapered() -> EdgeStyle {
    EdgeStyle::default()
        .with_taper(6.0, 1.8)
        .with_line_cap(StrokeCap::Butt)
}

// Butt caps leave one four-vertex cross-section at each stop, including both fringes.
fn ribbon_centers(mesh: &egui::Mesh, max_width: f32) -> Vec<Pos2> {
    let (sections, remainder) = mesh.vertices.as_chunks::<4>();
    assert!(remainder.is_empty() && sections.len() >= 2);
    sections
        .iter()
        .map(|section| {
            let center = section[1].pos.lerp(section[2].pos, 0.5);
            // The miter limit bounds even the outer fringe to twice its radius.
            assert!(
                section
                    .iter()
                    .all(|v| v.pos.distance(center) <= max_width + 2.0 * 0.65 + 0.001)
            );
            center
        })
        .collect()
}

fn tapered_centers(mesh: &egui::Mesh) -> Vec<Pos2> {
    let centers = ribbon_centers(mesh, 6.0);
    assert_eq!(mesh.indices.len(), (centers.len() - 1) * 18);
    let width = |i: usize| {
        mesh.vertices[4 * i + 1]
            .pos
            .distance(mesh.vertices[4 * i + 2].pos)
    };
    assert!((width(0) - 6.0).abs() < 0.001);
    assert!((width(centers.len() - 1) - 1.8).abs() < 0.001);
    centers
}

#[test]
fn bottom_underline_shares_the_cubic_join_and_tapers_to_the_far_corner() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(topic(20., 40.));
    let connector = BranchConnectorStyle::new()
        .with_route(EdgeRoute::MindmapBranch {
            curvature: 0.5,
            underline: true,
        })
        .with_attachment(BranchAttachment::bottom_underline(1));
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
        let centers = tapered_centers(mesh);
        let join = centers.len() - 2;
        assert_point(centers[0], pos2(100., 60.) * zoom);
        assert_point(centers[join], pos2(240., 180.) * zoom);
        assert_point(centers[join + 1], pos2(320., 180.) * zoom);
        // Both the final cubic strip and the underline use the same opaque vertices.
        let strips = mesh.indices.as_chunks::<18>().0;
        for vertex in [4 * join + 1, 4 * join + 2] {
            assert!(strips[join - 1].contains(&(vertex as u32)));
            assert!(strips[join].contains(&(vertex as u32)));
        }
        let total: f32 = centers
            .windows(2)
            .map(|pair| pair[0].distance(pair[1]))
            .sum();
        let fraction = centers[join].distance(centers[join + 1]) / total;
        let radius = centers[join].y - mesh.vertices[4 * join + 2].pos.y;
        assert!((radius.abs() - (0.9 + 2.1 * fraction)).abs() < 0.001);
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
        assert_eq!(shapes.len(), directions.len());
        let mut endpoints = Vec::new();
        for shape in shapes {
            let Shape::Mesh(mesh) = shape else {
                panic!("unexpected fork trunk")
            };
            let centers = tapered_centers(&mesh);
            endpoints.push((centers[0], *centers.last().unwrap()));
        }
        for dir in directions {
            let start = (pos2(240., 180.) + vec2(25., 20.) * dir) * zoom;
            let end = (pos2(240., 180.) + vec2(125., 100.) * dir) * zoom;
            assert!(
                endpoints
                    .iter()
                    .any(|(a, b)| a.distance(start) < 0.01 && b.distance(end) < 0.01)
            );
        }
    }
}

#[test]
fn only_fork_members_contribute_to_the_shared_stroke() {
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
        topic(260., 190.)
            .with_branch_parent(root, 2)
            .with_branch_connector(
                BranchConnectorStyle::new().with_route(EdgeRoute::mindmap_branch()),
            ),
    );
    let mut store = GraphStore::new(graph);
    for zoom in ZOOMS {
        let shapes = draw(&mut canvas(), &mut store, zoom, vec![], |edge| {
            let EdgeStyleTarget::Edge { target, .. } = edge else {
                panic!()
            };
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
        let mut trunks = 0;
        for shape in shapes {
            if let Shape::LineSegment {
                points: [a, b],
                stroke,
            } = shape
                && ((a == pos2(100., 160.) * zoom && b == joint) || (a == joint && b.x == a.x))
            {
                assert_eq!(stroke, egui::Stroke::new(4., Color32::GOLD));
                trunks += 1;
            }
        }
        assert_eq!(trunks, 3);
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
        for (selected, hovered, emphasis, width) in [
            (false, false, NodeEmphasis::Normal, 3.0),
            (true, false, NodeEmphasis::Normal, 4.5),
            (false, true, NodeEmphasis::Normal, 3.8),
            (false, false, NodeEmphasis::Dimmed, 3.0),
        ] {
            let mut canvas = canvas();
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
                if !matches!(target, EdgeStyleTarget::SummaryBracket { .. }) {
                    return EdgeStyle::default();
                }
                seen.push(target);
                let style = EdgeStyle::default()
                    .with_color(Color32::GOLD)
                    .with_width(3.)
                    .with_line_cap(StrokeCap::Butt);
                if selected || hovered {
                    style
                } else {
                    style
                        .with_halo(EdgeHalo::new(Color32::GREEN, 2.))
                        .with_dash(9., 6.)
                }
            });
            assert_eq!(
                seen,
                [EdgeStyleTarget::SummaryBracket {
                    summary_node: summary,
                    parent,
                    branch_depth: 1,
                    root_branch: Some(summary),
                    selected,
                    hovered,
                    emphasis,
                }]
            );
            let meshes: Vec<_> = shapes
                .iter()
                .filter_map(|shape| match shape {
                    Shape::Mesh(mesh) => Some(mesh),
                    _ => None,
                })
                .collect();
            let [halo, stroke] = meshes.as_slice() else {
                panic!("missing bracket or halo")
            };
            let centers = ribbon_centers(stroke, width);
            assert_point(centers[0], pos2(276., 40.) * zoom);
            assert!(
                (stroke.vertices[1].pos.distance(stroke.vertices[2].pos) - width).abs() < 0.001
            );
            if selected || hovered {
                let accent = canvas.appearance.theme.accent;
                assert_eq!(halo.vertices[1].color, accent.gamma_multiply(0.32));
                assert_ne!(stroke.vertices[1].color, Color32::GOLD);
                let apex = pos2(340., 140.) * zoom;
                assert!(centers.iter().any(|p| p.distance(apex) < 0.01));
                assert_point(*centers.last().unwrap(), pos2(276., 240.) * zoom);
            } else {
                let opacity = if emphasis == NodeEmphasis::Dimmed {
                    canvas.appearance.chrome.dimmed_edge_opacity
                } else {
                    1.0
                };
                assert_eq!(
                    halo.vertices[1].color,
                    Color32::GREEN.gamma_multiply(opacity)
                );
                assert_eq!(
                    stroke.vertices[1].color,
                    Color32::GOLD.gamma_multiply(opacity)
                );
                // Each gap adds another disconnected start section to the strip.
                assert!(stroke.vertices.len() / 4 > stroke.indices.len() / 18 + 1);
            }
        }
    }
}
