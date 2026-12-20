//! Fixed editorial columns make comparisons across sources explicit. The row
//! guides belong to the panel, while the endpoint shapes belong to each edge.
use super::*;
const STEP: f32 = 150.;
pub(super) fn build() -> Scene {
    let mut g = Document::new();
    let columns = [
        ("SOURCE PAPERS", 0., 238., BLUE),
        ("CORE METHODOLOGY & ARCHITECTURE", 292., 312., PURPLE),
        ("SYNTHESIS THEMES & CROSS-PAPER MATRIX", 690., 524., TEAL),
        ("RESEARCH GAPS & VERDICT", 1290., 266., GOLD),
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
        let r = match col {
            2 => rect(
                r.left() + 16. + (row / 3) as f32 * 272.,
                82. + (row % 3) as f32 * 194.,
                220.,
                146.,
            ),
            3 => rect(
                r.left() + 16.,
                82. + row as f32 * 194.,
                r.size.width - 32.,
                146.,
            ),
            _ => rect(
                r.left() + 14.,
                55. + row as f32 * STEP,
                r.size.width - 28.,
                132.,
            ),
        };
        g.add_node(card.at(r).with_container(id))
    };
    let mut methods = vec![];
    let mut sources = vec![];
    for (i, (citation, title, color, method, note)) in [
        (
            &["[1] Vaswani · 2017"],
            "Attention Is All You Need",
            BLUE,
            "Self-attention",
            "Replace recurrent steps with parallel token interactions.",
        ),
        (
            &["[2] Devlin · 2019"],
            "BERT and bidirectional representations",
            TEAL,
            "Masked language modeling",
            "Recover hidden tokens using both sides of the context.",
        ),
        (
            &["[3] Brown · 2020"],
            "Language Models are Few-Shot Learners",
            PURPLE,
            "Autoregressive scaling",
            "Supply demonstrations through the prompt at inference time.",
        ),
        (
            &["[4] Bubeck · 2023"],
            "Exploratory studies of GPT-4",
            ROSE,
            "Capability probes",
            "Test novel tasks through qualitative case studies.",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        sources.push(add(
            0,
            i,
            Card::new(title, "", color).face(Face::Paper).tags(citation),
        ));
        methods.push(add(1, i, Card::new(method, note, color).tags(citation)));
    }
    let cells: Vec<_> = [
        Card::new(
            "Token context",
            "How does each token gather evidence from its neighbors?",
            BLUE,
        )
        .tags(&["[1]", "[2]"]),
        Card::new(
            "Training objectives",
            "Which tokens may a model see while it learns?",
            PURPLE,
        )
        .tags(&["[2]", "[3]"]),
        Card::new(
            "Transfer to new tasks",
            "Does performance reflect reasoning or recall?",
            ROSE,
        )
        .tags(&["[3]", "[4]"]),
        Card::new(
            "Shared mechanism",
            "Attention connects distant words in both architectures.",
            TEAL,
        )
        .tags(&["Consensus"]),
        Card::new(
            "Direction matters",
            "Masked models use both sides. Causal models can only look back.",
            ROSE,
        )
        .tags(&["Contradiction"]),
        Card::new(
            "Unknown exposure",
            "Prompt success alone cannot rule out memorization.",
            GOLD,
        )
        .tags(&["Unresolved Gap"]),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, c)| add(2, i, c))
    .collect();
    let verdict: Vec<_> = [
        Card::new(
            "Synthesized findings",
            "Attention is shared. Objectives determine which context can guide prediction.",
            TEAL,
        ),
        Card::new(
            "Research Gaps",
            "Match training data and compute. Test on newly written tasks.",
            ROSE,
        ),
        Card::new(
            "Target Research Hypothesis (H1)",
            "At equal compute, training objective predicts transfer to unseen tasks.",
            GOLD,
        )
        .face(Face::Gold),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, c)| add(3, i, c))
    .collect();
    use EdgeMarkerKind::{Bar, Circle, CircleOpen};
    let mut join = |a, b, end, exit, entry| {
        let c = g.nodes[&a].data.color;
        let mut link = wire(a, b, c)
            .with_source_marker(Circle)
            .with_target_marker(end);
        link.source_anchor = jellyflow::EdgeAnchor::side_at(jellyflow::HandlePosition::Right, exit);
        link.target_anchor = jellyflow::EdgeAnchor::side_at(jellyflow::HandlePosition::Left, entry);
        g.add_edge(link);
    };
    for i in 0..4 {
        join(sources[i], methods[i], CircleOpen, 0.5, 0.5);
    }
    for i in 0..3 {
        // Keep the upper and lower sockets ordered by the row at the other end.
        join(
            methods[i],
            cells[i],
            Circle,
            if i == 0 { 0.5 } else { 0.64 },
            0.36,
        );
        join(
            methods[i + 1],
            cells[i],
            CircleOpen,
            if i == 2 { 0.5 } else { 0.36 },
            0.64,
        );
        join(cells[i], cells[i + 3], CircleOpen, 0.5, 0.5);
        join(
            cells[i + 3],
            verdict[i],
            if i == 1 { Bar } else { Circle },
            if i == 0 { 0.5 } else { 0.64 },
            if i == 2 { 0.5 } else { 0.36 },
        );
    }
    join(cells[4], verdict[0], CircleOpen, 0.36, 0.64);
    join(cells[5], verdict[1], Bar, 0.36, 0.64);
    for col in cells.as_chunks::<3>().0 {
        for pair in col.windows(2) {
            let mut e = wire(pair[0], pair[1], g.nodes[&pair[0]].data.color)
                .with_source_marker(Circle)
                .with_target_marker(Circle);
            e.source_anchor = jellyflow::EdgeAnchor::side(jellyflow::HandlePosition::Bottom);
            e.target_anchor = jellyflow::EdgeAnchor::side(jellyflow::HandlePosition::Top);
            g.add_edge(e);
        }
    }
    Scene::new(
        g,
        "Evidence matrix    /    ●   Direct support       ○   Comparison       ┃   Limitation",
    )
}

pub(super) fn ribbon(color: u32, z: f32) -> impl IntoElement {
    gpui_kit::canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let point =
                |x, y| gpui_kit::point(bounds.origin.x + px(x * z), bounds.origin.y + px(y * z));
            let mut path = PathBuilder::fill();
            path.move_to(point(0., 0.));
            path.line_to(point(16., 0.));
            path.line_to(point(42., 26.));
            path.line_to(point(42., 42.));
            path.close();
            if let Ok(path) = path.build() {
                window.paint_path(path, rgb(color));
            }
        },
    )
    .absolute()
    .top_0()
    .right_0()
    .size(px(42. * z))
}
