//! Three fixed frames and one live convex hull share explicit containment.
use super::*;

struct Cluster {
    heading: &'static str,
    hub: &'static str,
    code: &'static str,
    color: Color32,
    topics: [&'static str; 4],
}
const CLUSTERS: [Cluster; 4] = [
    Cluster {
        heading: "CLUSTER A: NEURAL REPRESENTATIONS",
        hub: "Distributed Neural Coding",
        code: "NEURAL",
        color: BLUE,
        topics: [
            "Sparse firing",
            "Feature binding",
            "Cell assemblies",
            "Population codes",
        ],
    },
    Cluster {
        heading: "CLUSTER B: SEMANTIC MEMORY & KNOWLEDGE",
        hub: "Semantic Network Theory",
        code: "MEMORY",
        color: GREEN,
        topics: [
            "Priming",
            "Associative links",
            "Category norms",
            "Spreading activation",
        ],
    },
    Cluster {
        heading: "CLUSTER C: LANGUAGE & SYMBOLIC COGNITION",
        hub: "Symbol Grounding Problem",
        code: "LANGUAGE",
        color: VIOLET,
        topics: ["Reference", "Embodiment", "Compositionality", "Perception"],
    },
    Cluster {
        heading: "CLUSTER D: COMPUTATIONAL MODELS & BENCHMARKS",
        hub: "Connectionist Models",
        code: "MODELS",
        color: ORANGE,
        topics: [
            "Backpropagation",
            "Hidden layers",
            "Parallel learning",
            "Generalization",
        ],
    },
];
fn zone(i: usize) -> CanvasRect {
    CanvasRect::new(
        CanvasPoint::new((i % 2) as f32 * 840., (i / 2) as f32 * 514.),
        CanvasSize::new(600., 366.),
    )
}

pub(super) fn build() -> Diagram {
    let mut g = Document::new();
    let groups: [_; 4] = std::array::from_fn(|i| {
        let r = zone(i);
        let mut group = container(
            CLUSTERS[i].heading,
            CLUSTERS[i].color,
            [r.left(), r.top(), r.size.width, r.size.height],
        );
        group.data.detail = CLUSTERS[i].code.into();
        g.add_node(group.with_id(NodeId::from_u64(5 + i as u64)))
    });
    let mut topics = Vec::new();
    let hubs = std::array::from_fn(|i| {
        let cluster = &CLUSTERS[i];
        let CanvasPoint { x, y } = zone(i).origin;
        let c = cluster.color;
        let hub = g.add_node(
            card("hub", cluster.hub, "", c, [x + 164., y + 160., 272., 60.])
                .with_id(NodeId::from_u64(1 + i as u64))
                .with_container(groups[i]),
        );

        for (j, topic) in cluster.topics.iter().enumerate() {
            let left = j % 2 == 0;
            let mut pos = [
                x + if left { 24. } else { 390. },
                y + if j < 2 { 61. } else { 266. },
                186.,
                52.,
            ];
            if i == 2 {
                let (dx, dy) = [(34., 86.), (342., 38.), (100., 280.), (386., 264.)][j];
                pos[0] = x + dx;
                pos[1] = y + dy;
            }
            let satellite = g.add_node(
                card("concept", topic, "", c, pos)
                    .with_id(NodeId::from_u64(9 + topics.len() as u64))
                    .with_container(groups[i]),
            );
            topics.push(satellite);
            let mut link = wire(hub, satellite, tint(c, 0.75));
            let (a, b) = if j < 2 {
                (HandlePosition::Top, HandlePosition::Bottom)
            } else {
                (HandlePosition::Bottom, HandlePosition::Top)
            };
            // The outer spokes share a side so balanced fan-out can spread them.
            // Reserve the inner center for the vertical comparison links.
            link.source_anchor = if (i < 2) == (j < 2) {
                EdgeAnchor::side(a)
            } else {
                EdgeAnchor::side_at(a, if left { 0.17 } else { 0.83 })
            };
            link.target_anchor = EdgeAnchor::side(b);
            g.add_edge(link.with_id(jellyflow::EdgeId::from_u64(g.edges.len() as u64 + 1)));
        }
        hub
    });
    let [a, b, c, d] = hubs;
    // Both arcs share identical endpoints. The engine separates their paths and
    // resolves each label against its own offset path.
    let mut relation = |from, to, color, text: &str| {
        g.add_edge(
            wire(from, to, color)
                .with_id(jellyflow::EdgeId::from_u64(g.edges.len() as u64 + 1))
                .with_source_marker(EdgeMarkerKind::ArrowClosed)
                .with_label(text),
        )
    };
    let against = relation(a, b, ROSE, "contradicts");
    let support = relation(a, b, GREEN, "supports");
    relation(c, d, VIOLET, "challenges pure connectionism");
    for (from, to, text, color) in [(a, c, "correlates with", BLUE), (b, d, "applies to", GREEN)] {
        let mut link = wire(from, to, color)
            .with_source_marker(EdgeMarkerKind::ArrowClosed)
            .with_label(text);
        link.source_anchor = EdgeAnchor::side(HandlePosition::Bottom);
        link.target_anchor = EdgeAnchor::side(HandlePosition::Top);
        g.add_edge(link.with_id(jellyflow::EdgeId::from_u64(g.edges.len() as u64 + 1)));
    }
    // Use the inward-facing satellites for the diagonal comparisons. Both
    // arcs stay in the gutter instead of running through the four corner cards.
    for (from, to, text, color) in [
        (topics[3], topics[12], "modeled by", ORANGE),
        (topics[9], topics[6], "grounds", VIOLET),
    ] {
        let mut link = wire(from, to, color)
            .with_label(text)
            .with_label_progress(0.28);
        link.data = link.data.with_width(2.6);
        g.add_edge(link.with_id(jellyflow::EdgeId::from_u64(g.edges.len() as u64 + 1)));
    }
    for link in g.edges.values_mut() {
        if let Some(label) = link.label.as_deref() {
            link.route = EdgeRoute::arc(match label {
                "supports" | "contradicts" => 0.,
                "correlates with" | "grounds" => 0.045,
                _ => -0.045,
            });
            link.data = link.data.with_label_knockout(6.);
        }
    }
    let mut profile = CanvasProfile::workflow();
    profile.scene.parallel_edge_spacing = 68.;
    let mut diagram = Diagram::new(g, profile, render);
    diagram.canvas.appearance.theme.surface.background = Color32::from_rgb(249, 250, 252);
    let mut extent = zone(0).union(zone(3)).unwrap_or_else(|| zone(0));
    extent.size.height += 32.;
    diagram.decoration = Some(extent);
    diagram.canvas.engine.sync(&diagram.store);
    diagram
        .canvas
        .set_container_hull(groups[2], Some(jellyflow::HullOptions::new(26., 20.)));
    let accent = diagram.store.graph().nodes[&groups[2]].data.accent;
    diagram.canvas.appearance.hull_style = Some(jellyflow::ContainerHullStyle {
        fill: Some(accent.gamma_multiply(0.065)),
        stroke: Some(tint(accent, 0.75)),
        stroke_width: 1.5,
        dash: Some([9., 6.]),
    });
    diagram.layer = paint_zones;
    diagram.adorn = Some(cluster_badge);
    diagram.filters = vec![
        ("All", EmphasisMode::None),
        (
            "High-Frequency Hubs",
            EmphasisMode::Custom {
                nodes: hubs.into_iter().collect(),
                edges: Default::default(),
            },
        ),
        (
            "Conflicting Claims",
            EmphasisMode::Custom {
                nodes: [a, b].into(),
                edges: [against, support].into(),
            },
        ),
    ];
    diagram
}

fn paint_zones(p: &Painter, s: &Store, f: &CanvasPaintContext) {
    if f.layer != CanvasPaintLayer::AboveBackdrop {
        return;
    }
    let z = f.zoom();
    for n in s.graph().nodes.values().filter(|n| n.is_container) {
        let c = n.data.accent;
        let fill = c.gamma_multiply(0.065);
        let stroke = Stroke::new(1.5 * z, tint(c, 0.75));
        if f.container_hull(n.id).is_some() {
            continue;
        }
        if let Some(r) = f.canvas_rect_to_screen(bounds(n)) {
            p.rect_filled(r, 4, fill);
            p.extend(Shape::dashed_line(
                &[r.min, r.right_top(), r.max, r.left_bottom(), r.min],
                stroke,
                9. * z,
                6. * z,
            ));
        }
    }
}

fn cluster_badge(p: &Painter, s: &Store, ctx: &NodeAdornmentContext, art: &mut NodeAdornments<'_>) {
    if !ctx.item.is_container {
        return;
    }
    let Some(node) = s.graph().nodes.get(&ctx.item.id) else {
        return;
    };
    let card = &node.data;
    let z = ctx.zoom;
    let offset =
        ctx.hull_top_right.unwrap_or(ctx.node_rect.right_top()) - ctx.node_rect.right_top();
    let placement = AdornmentPlacement::top_right()
        .with_offset_px(ViewPoint::new(offset.x - 72. * z, offset.y));
    art.with_role(jellyflow::AdornmentRole::GroupHeader)
        .passive(NodeLayer::Backdrop, placement, vec2(116., 30.) * z, |r| {
            let text = p.layout_no_wrap(card.detail.clone(), FontId::proportional(14. * z), WHITE);
            Shape::Vec(vec![
                Shape::rect_filled(r, 40, card.accent),
                Shape::galley(r.center() - text.size() * 0.5, text, WHITE),
            ])
        });
}

fn render(ui: &mut Ui, nc: &mut NodeRenderContext<'_>, n: &Node<Card>, r: Rect, z: f32) {
    let p = ui.painter();
    if n.is_container {
        let y = if matches!(n.data.accent, VIOLET | ORANGE) {
            365.
        } else {
            10.
        };
        line(
            p,
            Rect::from_min_size(r.min + vec2(14., y) * z, vec2(435., 28.) * z),
            n.data.title,
            15. * z,
            n.data.accent,
        );
        return;
    }
    let hub = n.kind == "hub";
    surface(p, r, z, n.data.accent, hub);
    body(
        ui,
        nc,
        r.shrink2(vec2(13. * z, 0.)),
        n.data.title,
        if hub { 18. * z } else { 16. * z },
        INK,
    );
}
