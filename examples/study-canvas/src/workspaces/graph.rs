//! Only reference links connect these concepts. The dashed regions group papers visually.
use super::*;

pub(super) fn build() -> Scene {
    let mut graph = Document::new();
    let mut hubs = vec![];
    for (i, (zone, color, title, citation, satellites)) in [
        (
            "CLUSTER A: NEURAL REPRESENTATIONS",
            BLUE,
            "Distributed Neural Coding",
            &["Hinton · 1986"][..],
            [
                ("Population codes", "Patterns across neurons"),
                ("Sparse coding", "Efficient representation"),
            ],
        ),
        (
            "CLUSTER B: SEMANTIC MEMORY & KNOWLEDGE",
            TEAL,
            "Semantic Network Theory",
            &["Collins & Loftus · 1975"][..],
            [
                ("Spreading activation", "Associative retrieval"),
                ("Concept hierarchy", "Category membership"),
            ],
        ),
        (
            "CLUSTER C: LANGUAGE & SYMBOLIC COGNITION",
            ROSE,
            "Symbol Grounding Problem",
            &["Harnad · 1990"][..],
            [
                ("Embodied cognition", "Perception and action"),
                ("Symbolic reasoning", "Rules and composition"),
            ],
        ),
        (
            "CLUSTER D: COMPUTATIONAL MODELS & BENCHMARKS",
            PURPLE,
            "Connectionist Models",
            &["Rumelhart · 1986"][..],
            [
                ("Parallel processing", "Learned representations"),
                ("Transfer benchmarks", "Generalization tests"),
            ],
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let (x, y) = ((i % 2) as f32 * 762., (i / 2) as f32 * 400.);
        let group = graph.add_node(
            Card::new(zone, "3 concepts", color)
                .face(Face::Zone)
                .at(rect(x, y, 552., 290.)),
        );
        let (hx, sx) = if i % 2 == 0 { (304., 20.) } else { (20., 322.) };
        let hub = graph.add_node(
            Card::new(title, "", color)
                .tags(citation)
                .face(Face::Hub)
                .at(rect(x + hx, y + 108., 228., 104.))
                .with_container(group),
        );
        hubs.push(hub);
        for (j, (name, body)) in satellites.into_iter().enumerate() {
            let sat = graph.add_node(
                Card::new(name, body, color)
                    .at(rect(x + sx, y + 62. + j as f32 * 124., 210., 78.))
                    .with_container(group),
            );
            graph.add_edge(reference(hub, sat, color));
        }
    }
    for (a, b, label, color) in [
        (0, 1, "correlates with", BLUE),
        (0, 2, "derived from", ROSE),
        (1, 3, "applies to", TEAL),
        (2, 3, "contradicts", ROSE),
        (2, 3, "supports", TEAL),
        (0, 3, "extends", PURPLE),
        (2, 1, "challenges pure connectionism", ROSE),
    ] {
        use jellyflow::{
            EdgeAnchor,
            HandlePosition::{Bottom, Left, Right, Top},
        };
        let mut link = reference(hubs[a], hubs[b], color).with_label(label);
        // Diagonal links enter the central gutter before turning, clear of zone headings.
        match (a, b) {
            (0, 3) | (2, 1) => {
                let ratio = if a == 0 { 0.8 } else { 0.2 };
                link.source_anchor = EdgeAnchor::side_at(Right, ratio);
                link.target_anchor = EdgeAnchor::side_at(Left, 1. - ratio);
                link.label_placement = if a == 0 {
                    EdgeLabelPlacement::along_path(0.25).with_normal_offset(-12.)
                } else {
                    EdgeLabelPlacement::along_path(0.5)
                };
            }
            (0, 2) => link.target_anchor = EdgeAnchor::side_at(Top, 0.56),
            (1, 3) => {
                link.source_anchor = EdgeAnchor::side_at(Bottom, 0.06);
                link.target_anchor = EdgeAnchor::side_at(Top, 0.06);
                link.label_placement =
                    EdgeLabelPlacement::along_path(0.32).with_normal_offset(-48.);
            }
            _ => {}
        }
        graph.add_edge(link);
    }
    let mut scene = Scene::new(
        graph,
        "Concept network    /    Select a relationship to inspect both endpoints",
    );
    scene.filters = vec![
        ("All", vec![]),
        ("High-Frequency Hubs", hubs.clone()),
        ("Conflicting Claims", vec![hubs[2], hubs[3]]),
    ];
    scene.paint = |graph, p| {
        if p.frame.layer != CanvasPaintLayer::BehindBackdrop {
            return;
        }
        for node in graph.nodes.values().filter(|n| n.is_container) {
            let r = bounds(node);
            let color = node.data.color;
            p.dashed_rect(r, color);
            p.text(
                node.data.title,
                rect(r.left() + 48., r.top() + 12., 382., 24.),
                13.,
                color,
            );
            let pill = rect(r.right() - 111., r.top() + 12., 94., 24.);
            p.panel(pill, tint(color, 32), 12.);
            p.text(node.data.body, pill, 12., color);
        }
    };
    scene
}
fn reference(a: NodeId, b: NodeId, c: u32) -> Edge<Wire> {
    wire(a, b, c)
        .with_kind(jellyflow::EdgeKind::Reference)
        .with_source_marker(EdgeMarkerKind::ArrowClosed)
}
