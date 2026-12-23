//! A comparison matrix uses `LayoutAlgorithm::Matrix` for the 3×2 synthesis grid
//! and independent edges for cross-paper evidence. Column headers, row/column
//! dividers, and synthesis card coordinates come from `MatrixGeometry`.
use super::*;
use jellyflow_layout::{GroupPadding, LayoutScope, MatrixCellSpec, MatrixGeometry, MatrixOptions};

const STEP: f32 = 150.;
const PANEL_HEIGHT: f32 = 658.;
const MATRIX_COLUMNS: [&str; 2] = ["SYNTHESIS THEMES", "CROSS-PAPER FINDINGS"];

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
                .at(rect(x, 0., w, PANEL_HEIGHT)),
        )
    });
    let mut add_fixed = |col: usize, row: usize, card: Card| {
        let id = columns[col];
        let r = bounds(&g.nodes[&id]);
        let card_rect = rect(
            r.left() + 14.,
            55. + row as f32 * STEP,
            r.size.width - 28.,
            132.,
        );
        g.add_node(card.at(card_rect).with_container(id))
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
        sources.push(add_fixed(
            0,
            i,
            Card::new(title, "", color).face(Face::Paper).tags(citation),
        ));
        methods.push(add_fixed(
            1,
            i,
            Card::new(method, note, color).tags(citation),
        ));
    }

    // Seed all six synthesis cells at the top-left corner `(706, 85)` so the scoped
    // Matrix solver anchors `cells_bounds` inside the teal panel beneath its banner.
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
    .map(|c| g.add_node(c.at(rect(706., 85., 220., 146.)).with_container(columns[2])))
    .collect();

    let matrix_options = MatrixOptions::default()
        .with_rows(3)
        .with_cols(2)
        .with_min_cell_size(CanvasSize::new(252., 180.))
        .with_cell_padding(GroupPadding::new(16., 15., 16., 15.))
        .with_row_gap(12.)
        .with_col_gap(20.)
        .with_col_header_height(24.)
        .with_header_gap(6.)
        .with_items(
            cells
                .iter()
                .enumerate()
                .map(|(i, &id)| (id, MatrixCellSpec::new(i % 3, i / 3))),
        );

    let legend =
        "Evidence matrix    /    ●   Direct support       ○   Comparison       ┃   Limitation";
    let matrix_request =
        LayoutRequest::matrix(matrix_options).with_scope(LayoutScope::nodes(cells.clone()));
    let matrix_result = match layout(&g, &matrix_request) {
        Ok(result) => result,
        Err(error) => {
            eprintln!("Could not lay out the synthesis matrix: {error}");
            return Scene::new(g, legend);
        }
    };
    let Some(matrix_geometry) = matrix_result.matrix else {
        return Scene::new(g, legend);
    };
    for placed in matrix_result.nodes {
        if let Some(node) = g.nodes.get_mut(&placed.node) {
            node.pos = placed.pos;
        }
    }
    let frame_left = matrix_geometry.cells_bounds.left();
    let frame_width = matrix_geometry.cells_bounds.size.width;
    if let Some(frame) = g.nodes.get_mut(&columns[2]) {
        frame.pos.x = frame_left;
        frame.sizing = jellyflow::NodeSizing::fixed(frame_width, PANEL_HEIGHT);
    }
    let verdict_x = frame_left + frame_width + 76.;
    if let Some(frame) = g.nodes.get_mut(&columns[3]) {
        frame.pos.x = verdict_x;
    }
    let verdict_panel = bounds(&g.nodes[&columns[3]]);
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
    .map(|(i, c)| {
        let row_y = g.nodes[&cells[i]].pos.y;
        let card_rect = rect(
            verdict_panel.left() + 16.,
            row_y,
            verdict_panel.size.width - 32.,
            146.,
        );
        g.add_node(c.at(card_rect).with_container(columns[3]))
    })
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
    let mut scene = Scene::new(g, legend);
    scene.matrix = Some(matrix_geometry);
    scene
}

pub(super) fn paint_grid(matrix: &MatrixGeometry, p: &mut Painter<'_>) {
    if p.frame.layer != CanvasPaintLayer::AboveBackdrop {
        return;
    }
    let stroke = tint(TEAL, 68);
    let left = matrix.cells_bounds.left();
    let right = matrix.cells_bounds.right();
    for &row_y in &matrix.row_dividers {
        p.line((left, row_y), (right, row_y), stroke, false);
    }
    let top = matrix.bounds.top();
    let bottom = matrix.cells_bounds.bottom();
    for &col_x in &matrix.col_dividers {
        p.line((col_x, top), (col_x, bottom), stroke, false);
    }
    for (col, label) in matrix.cols.iter().zip(MATRIX_COLUMNS) {
        if let Some(header) = col.header_rect {
            p.text(label, header, 10.5, TEAL);
        }
    }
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
