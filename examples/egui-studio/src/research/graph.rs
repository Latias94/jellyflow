//! The four clusters are visual regions. Moving a concept never reparents it.
use super::*;
use jellyflow::EdgeLabelPlacement;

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
    let hubs = std::array::from_fn(|i| {
        let cluster = &CLUSTERS[i];
        let CanvasPoint { x, y } = zone(i).origin;
        let c = cluster.color;
        let hub = g.add_node(card(
            "hub",
            cluster.hub,
            "",
            c,
            [x + 164., y + 160., 272., 60.],
        ));

        for (j, topic) in cluster.topics.iter().enumerate() {
            let left = j % 2 == 0;
            let pos = [
                x + if left { 24. } else { 390. },
                y + if j < 2 { 61. } else { 266. },
                186.,
                52.,
            ];
            let satellite = g.add_node(card("concept", topic, "", c, pos));
            let mut link = wire(hub, satellite, tint(c, 0.75));
            let (a, b) = if j < 2 {
                (HandlePosition::Top, HandlePosition::Bottom)
            } else {
                (HandlePosition::Bottom, HandlePosition::Top)
            };
            link.source_anchor = EdgeAnchor::side_at(a, if left { 0.17 } else { 0.83 });
            link.target_anchor = EdgeAnchor::side(b);
            g.add_edge(link);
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
        g.add_edge(link);
    }
    for (from, to, text, offset, color) in [
        (a, d, "derived from", 80., ORANGE),
        (c, b, "extends", -80., VIOLET),
    ] {
        let mut link = wire(from, to, color)
            .with_label(text)
            .with_label_placement(EdgeLabelPlacement::along_path(0.40).with_normal_offset(offset));
        link.data = link.data.with_dash(6., 4.);
        g.add_edge(link);
    }
    let mut profile = CanvasProfile::workflow();
    profile.scene.parallel_edge_spacing = 46.;
    let mut diagram = Diagram::new(g, profile, render);
    diagram.canvas.appearance.theme.background = Color32::from_rgb(249, 250, 252);
    diagram.decoration = zone(0).union(zone(3));
    diagram.layer = paint_zones;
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

fn paint_zones(p: &Painter, _: &Store, f: &CanvasPaintContext) {
    if f.layer != CanvasPaintLayer::BehindBackdrop {
        return;
    }
    let z = f.zoom();
    for (i, cluster) in CLUSTERS.iter().enumerate() {
        let Some(r) = f.canvas_rect_to_screen(zone(i)) else {
            continue;
        };
        let c = cluster.color;
        p.rect_filled(r, 4, c.gamma_multiply(0.06));
        p.extend(Shape::dashed_line(
            &[r.min, r.right_top(), r.max, r.left_bottom(), r.min],
            Stroke::new(1.4 * z, tint(c, 0.76)),
            9. * z,
            6. * z,
        ));
        line(
            p,
            Rect::from_min_size(
                r.min + vec2(10., if i < 2 { 10. } else { 330. }) * z,
                vec2(454., 26.) * z,
            ),
            cluster.heading,
            14. * z,
            c,
        );
        badge(
            p,
            Rect::from_min_size(r.right_top() + vec2(-123., 10.) * z, vec2(108., 26.) * z),
            z,
            cluster.code,
            c,
        );
    }
}

fn render(p: &Painter, n: &Node<Card>, r: Rect, z: f32) {
    let hub = n.kind == "hub";
    surface(p, r, z, n.data.accent, hub);
    if !hub {
        p.rect_filled(
            Rect::from_min_size(r.min + vec2(4., 8.) * z, vec2(4. * z, r.height() - 16. * z)),
            3,
            n.data.accent,
        );
    }
    line(
        p,
        r.shrink2(vec2(13. * z, 0.)),
        n.data.title,
        if hub { 20. * z } else { 16. * z },
        INK,
    );
}
