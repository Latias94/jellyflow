//! Fixed editorial columns make comparisons across sources explicit. The row
//! guides belong to the panel, while the endpoint shapes belong to each edge.
use super::*;
const STEP: f32 = 150.;
pub(super) fn build() -> Scene {
    let mut g = Document::new();
    let columns = [
        ("SOURCE PAPERS", 0., 238., BLUE),
        ("CORE METHODOLOGY & ARCHITECTURE", 302., 318., PURPLE),
        ("SYNTHESIS THEMES & CROSS-PAPER MATRIX", 706., 356., TEAL),
        ("RESEARCH GAPS & VERDICT", 1150., 266., GOLD),
    ]
    .map(|(title, x, w, color)| {
        g.add_node(
            Card::new(title, "", color)
                .face(Face::Panel)
                .at(rect(x, 0., w, 658.)),
        )
    });
    let mut add = |col: usize, row: usize, card: Card| {
        let id = columns[col];
        let r = bounds(&g.nodes[&id]);
        g.add_node(
            card.at(rect(
                r.left() + 18.,
                62. + row as f32 * STEP,
                r.size.width - 36.,
                118.,
            ))
            .with_container(id),
        )
    };
    let mut methods = vec![];
    let mut sources = vec![];
    for (i, (title, body, color, method, note)) in [
        (
            "Vaswani 2017",
            "Attention Is All You Need",
            BLUE,
            "Self-attention",
            "Replace recurrent steps with parallel token interactions.",
        ),
        (
            "Devlin 2019",
            "BERT and bidirectional representations",
            TEAL,
            "Masked language modeling",
            "Recover hidden tokens using both sides of the context.",
        ),
        (
            "Brown 2020",
            "Language Models are Few-Shot Learners",
            PURPLE,
            "Autoregressive scaling",
            "Supply demonstrations through the prompt at inference time.",
        ),
        (
            "Bubeck 2023",
            "Exploratory studies of GPT-4",
            ROSE,
            "Capability probes",
            "Test novel tasks through qualitative case studies.",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        sources.push(add(0, i, Card::new(title, body, color).face(Face::Paper)));
        methods.push(add(1, i, Card::new(method, note, color)));
    }
    let themes = [
        Card::new(
            "Context carries information",
            "Every architecture relies on relations among tokens.",
            TEAL,
        )
        .tags(&["Consensus"]),
        Card::new(
            "Which direction matters?",
            "Bidirectional encoding and causal prediction optimize different tasks.",
            ROSE,
        )
        .tags(&["Contradiction"]),
        Card::new(
            "Transfer without updates",
            "Prompt examples can replace some task-specific tuning.",
            TEAL,
        )
        .tags(&["Consensus"]),
        Card::new(
            "Reasoning or recall?",
            "Task novelty and training exposure remain difficult to separate.",
            GOLD,
        )
        .tags(&["Unresolved Gap"]),
    ];
    let themes: Vec<_> = themes
        .into_iter()
        .enumerate()
        .map(|(i, c)| add(2, i, c))
        .collect();
    let verdict = [
        Card::new(
            "Shared foundation",
            "Control model size and context length.",
            BLUE,
        ),
        Card::new(
            "Target Research Hypothesis (H1)",
            "Objective choice predicts transfer under equal compute.",
            GOLD,
        )
        .face(Face::Gold),
        Card::new(
            "Proposed comparison",
            "Match data and compute, then vary training objectives.",
            PURPLE,
        ),
        Card::new(
            "Open question",
            "Can held-out tasks rule out memorization?",
            ROSE,
        ),
    ];
    let verdict: Vec<_> = verdict
        .into_iter()
        .enumerate()
        .map(|(i, c)| add(3, i, c))
        .collect();
    use EdgeMarkerKind::{Bar, Circle, CircleOpen};
    let mut join = |a, b, end| {
        let c = g.nodes[&a].data.color;
        let mut link = wire(a, b, c)
            .with_source_marker(Circle)
            .with_target_marker(end);
        // Separate direct and diagonal sockets even when two links share a paper.
        let across_rows = g.nodes[&a].pos.y != g.nodes[&b].pos.y;
        link.source_anchor = jellyflow::EdgeAnchor::side_at(
            jellyflow::HandlePosition::Right,
            if across_rows { 0.26 } else { 0.5 },
        );
        link.target_anchor = jellyflow::EdgeAnchor::side_at(
            jellyflow::HandlePosition::Left,
            if across_rows { 0.74 } else { 0.5 },
        );
        g.add_edge(link);
    };
    for i in 0..4 {
        join(sources[i], methods[i], CircleOpen);
        join(methods[i], themes[i], Circle);
        join(themes[i], verdict[i], if i == 3 { Bar } else { CircleOpen });
    }
    join(methods[1], themes[0], CircleOpen);
    join(methods[2], themes[1], Bar);
    join(methods[3], themes[2], CircleOpen);
    join(themes[2], verdict[1], Circle);
    let mut scene = Scene::new(
        g,
        "Evidence matrix    /    ●   Direct support       ○   Comparison       ┃   Limitation",
    );
    scene.paint = |graph, p| {
        if p.frame.layer != CanvasPaintLayer::AboveBackdrop {
            return;
        }
        for r in graph
            .nodes
            .values()
            .filter(|n| n.is_container && n.data.color == TEAL)
            .map(bounds)
        {
            for row in 1..4 {
                let y = r.top() + 46. + row as f32 * STEP;
                p.line(
                    (r.left() + 1., y),
                    (r.right() - 1., y),
                    tint(TEAL, 65),
                    false,
                );
            }
            for x in [r.left() + 9., r.right() - 9.] {
                p.line((x, r.top() + 36.), (x, r.bottom()), tint(TEAL, 40), false);
            }
        }
    };
    scene
}
