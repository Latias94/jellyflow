//! A comparison matrix uses `LayoutAlgorithm::Matrix` for the 3×2 synthesis grid
//! and independent edges for cross-paper evidence. Socket shape and endpoint color
//! carry separate information.
use super::*;
use jellyflow::EdgeMarkerKind::{Bar, Circle, CircleOpen};
use jellyflow_layout::{
    GroupPadding, LayoutRequest, LayoutScope, MatrixGeometry, MatrixOptions, layout,
};

const MATRIX: &str = "SYNTHESIS THEMES & CROSS-PAPER MATRIX";
const ROW: f32 = 146.;
const HEIGHT: f32 = 654.;

pub(super) fn build() -> Diagram {
    let mut g = Document::new();
    let [sources, methods, themes, verdicts] = [
        ("SOURCE PAPERS", BLUE, 0., 242.),
        ("CORE METHODOLOGY & ARCHITECTURE", VIOLET, 312., 310.),
        (MATRIX, GREEN, 704., 510.),
        ("RESEARCH GAPS & VERDICT", GOLD, 1280., 292.),
    ]
    .map(|(title, c, x, w)| g.add_node(container(title, c, [x, 0., w, HEIGHT])));
    let mut methods_by_paper = Vec::new();
    for (i, (paper, focus, method, detail, color)) in [
        (
            "Vaswani 2017",
            "Attention Is All You Need",
            "Self-attention",
            "Parallel token interactions",
            BLUE,
        ),
        (
            "Devlin 2019",
            "BERT",
            "Masked language modeling",
            "Bidirectional context",
            GREEN,
        ),
        (
            "Brown 2020",
            "GPT-3",
            "Autoregressive scaling",
            "In-context examples",
            ROSE,
        ),
        (
            "Bubeck 2023",
            "Sparks of AGI",
            "Capability probes",
            "Exploratory task suite",
            VIOLET,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let y = 84. + i as f32 * ROW;
        let paper = g.add_node(
            card("paper", paper, focus, color, [20., y, 202., 96.]).with_container(sources),
        );
        let method = g.add_node(
            card("method", method, detail, color, [334., y, 266., 96.]).with_container(methods),
        );
        methods_by_paper.push(method);
        connect(&mut g, paper, method, color, CircleOpen);
    }
    let mut matrix_options = MatrixOptions::default()
        .with_rows(3)
        .with_cols(2)
        .with_min_cell_size(CanvasSize::new(240., 184.))
        .with_cell_padding(GroupPadding::new(37., 12., 37., 12.))
        .with_row_gap(16.)
        .with_col_gap(24.);
    let mut matrix_nodes = Vec::new();
    let mut comparisons = Vec::new();
    for (i, (theme, claim, verdict, reason, c)) in [
        (
            "Context",
            "Token interactions",
            "Consensus",
            "Context helps prediction",
            GREEN,
        ),
        (
            "Adaptation",
            "Transfer to new tasks",
            "Contradiction",
            "Update weights or prompt?",
            ROSE,
        ),
        (
            "Generalization",
            "Beyond benchmarks",
            "Unresolved Gap",
            "Test on unseen problems",
            VIOLET,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let theme = g.add_node(
            card("theme", theme, claim, c, [716., 97., 204., 110.]).with_container(themes),
        );
        let comparison = g.add_node(
            card("comparison", verdict, reason, c, [716., 97., 216., 110.]).with_container(themes),
        );
        matrix_options = matrix_options
            .with_item(theme, i, 0)
            .with_item(comparison, i, 1);
        matrix_nodes.extend([theme, comparison]);
        connect(&mut g, methods_by_paper[i], theme, c, CircleOpen);
        connect(&mut g, methods_by_paper[i + 1], theme, SLATE, CircleOpen);
        connect(
            &mut g,
            theme,
            comparison,
            c,
            if i == 1 { Bar } else { CircleOpen },
        );
        if let Some(&previous) = comparisons.last() {
            let mut link = wire(previous, comparison, SLATE)
                .with_source_marker(Circle)
                .with_target_marker(Circle)
                .with_route(EdgeRoute::Straight);
            link.source_anchor = EdgeAnchor::side(HandlePosition::Bottom);
            link.target_anchor = EdgeAnchor::side(HandlePosition::Top);
            link.data = link.data.with_marker_scale(1.45);
            g.add_edge(link);
        }
        comparisons.push(comparison);
    }
    // Scoped matrix anchors its top-left card to the seeded corner `(716, 97)`
    // so `cells_bounds` spans `[704.., 60..]` symmetrically inside the frame.
    let matrix_request =
        LayoutRequest::matrix(matrix_options).with_scope(LayoutScope::nodes(matrix_nodes));
    let matrix_result = match layout(&g, &matrix_request) {
        Ok(result) => result,
        Err(error) => {
            eprintln!("Could not lay out the synthesis matrix: {error}");
            return Diagram::new(g, CanvasProfile::workflow(), render);
        }
    };
    let Some(matrix_geometry) = matrix_result.matrix else {
        return Diagram::new(g, CanvasProfile::workflow(), render);
    };
    for placed in matrix_result.nodes {
        if let Some(node) = g.nodes.get_mut(&placed.node) {
            node.pos = placed.pos;
        }
    }
    let frame_w = matrix_geometry.cells_bounds.size.width;
    let left = matrix_geometry.cells_bounds.left();
    if let Some(frame) = g.nodes.get_mut(&themes) {
        frame.pos.x = left;
        frame.sizing = jellyflow::NodeSizing::fixed(frame_w, HEIGHT);
    }
    let verdicts_x = left + frame_w + 66.;
    if let Some(frame) = g.nodes.get_mut(&verdicts) {
        frame.pos.x = verdicts_x;
    }
    let gap = g.add_node(
        card(
            "gap",
            "Evaluation gap",
            "Benchmarks may be familiar",
            ROSE,
            [verdicts_x + 20., 137., 252., 100.],
        )
        .with_container(verdicts),
    );
    let h1 = g.add_node(
        card(
            "hypothesis",
            "H1 · Target Hypothesis",
            "Novel tasks narrow the scale advantage",
            GOLD,
            [verdicts_x + 16., 466., 260., 138.],
        )
        .with_container(verdicts),
    );
    for (i, id) in comparisons.into_iter().enumerate() {
        connect(
            &mut g,
            id,
            if i < 2 { gap } else { h1 },
            if i < 2 { GREEN } else { GOLD },
            if i == 2 { Bar } else { CircleOpen },
        );
    }
    let mut d = Diagram::new(g, CanvasProfile::workflow(), render);
    d.matrix = Some(matrix_geometry);
    d
}

fn connect(g: &mut Document, from: NodeId, to: NodeId, c: Color32, end: EdgeMarkerKind) {
    let mut link = wire(from, to, c)
        .with_source_marker(Circle)
        .with_target_marker(end);
    link.data = link
        .data
        .with_source_marker_color(g.nodes[&from].data.accent)
        .with_target_marker_color(if end == Bar {
            ROSE
        } else {
            g.nodes[&to].data.accent
        })
        .with_marker_scale(1.35);
    // Keep evidence from adjacent rows on distinct sockets.
    if c == SLATE {
        link.source_anchor = EdgeAnchor::side_at(HandlePosition::Right, 0.24);
        link.target_anchor = EdgeAnchor::side_at(HandlePosition::Left, 0.76);
    } else if g.nodes[&to].kind == "gap" {
        let above = bounds(&g.nodes[&from]).top() < bounds(&g.nodes[&to]).top();
        link.target_anchor =
            EdgeAnchor::side_at(HandlePosition::Left, if above { 0.3 } else { 0.7 });
    }
    g.add_edge(link);
}

pub(super) fn hairlines(p: &Painter, s: &Store, matrix: &MatrixGeometry, f: &CanvasPaintContext) {
    if f.layer != CanvasPaintLayer::AboveBackdrop {
        return;
    }
    let Some(n) = s.graph().nodes.values().find(|n| n.data.title == MATRIX) else {
        return;
    };
    let Some(r) = f.canvas_rect_to_screen(bounds(n)) else {
        return;
    };
    let z = f.zoom();
    let stroke = Stroke::new(1., GREEN.gamma_multiply(0.27));
    for &row_y in &matrix.row_dividers {
        if let Some(pt) = f.canvas_to_screen(CanvasPoint::new(matrix.cells_bounds.left(), row_y)) {
            p.hline(r.x_range(), pt.y, stroke);
        }
    }
    for &col_x in &matrix.col_dividers {
        if let Some(pt) = f.canvas_to_screen(CanvasPoint::new(col_x, matrix.cells_bounds.top())) {
            p.vline(pt.x, r.top() + 52. * z..=r.bottom(), stroke);
        }
    }
}

fn render(ui: &mut Ui, nc: &mut NodeRenderContext<'_>, n: &Node<Card>, r: Rect, z: f32) {
    let p = ui.painter();
    let c = n.data.accent;
    if n.is_container {
        let radius = (10. * z).clamp(4., 14.) as u8;
        p.rect(
            r,
            radius,
            tint(c, 0.045),
            Stroke::new(1., tint(c, 0.28)),
            StrokeKind::Inside,
        );
        let heading = Rect::from_min_size(r.min, vec2(r.width(), 52. * z));
        p.rect_filled(
            heading.shrink2(vec2(1., 1.)),
            egui::CornerRadius {
                nw: radius.saturating_sub(1),
                ne: radius.saturating_sub(1),
                sw: 0,
                se: 0,
            },
            tint(c, 0.105),
        );
        line(
            p,
            heading.shrink2(vec2(10. * z, 0.)),
            n.data.title,
            14.5 * z,
            c,
        );
        p.hline(
            r.x_range(),
            heading.bottom(),
            Stroke::new(1.25 * z, tint(c, 0.38)),
        );
        return;
    }
    surface(p, r, z, c, n.kind == "hypothesis");
    if n.kind == "paper" {
        let q = r.right_top();
        p.add(Shape::convex_polygon(
            vec![
                q - vec2(40., 0.) * z,
                q - vec2(19., 0.) * z,
                q + vec2(0., 19.) * z,
                q + vec2(0., 40.) * z,
            ],
            c,
            Stroke::NONE,
        ));
        let paper = Rect::from_min_size(r.min + vec2(15., 21.) * z, vec2(15., 19.) * z);
        p.rect_stroke(paper, 2, Stroke::new(1.5 * z, c), StrokeKind::Inside);
        for i in 1..=3 {
            p.hline(
                paper.shrink(3. * z).x_range(),
                paper.top() + i as f32 * 5. * z,
                Stroke::new(z, c),
            );
        }
    }
    if n.kind == "comparison" {
        let strip = Rect::from_min_size(r.min, vec2(r.width(), 40. * z));
        let radius = (10. * z) as u8;
        p.rect_filled(
            strip,
            egui::CornerRadius {
                nw: radius,
                ne: radius,
                sw: 0,
                se: 0,
            },
            c,
        );
        body(ui, nc, strip, n.data.title, 17. * z, WHITE);
        body(
            ui,
            nc,
            r.shrink(9. * z).translate(vec2(0., 18. * z)),
            &n.data.detail,
            15. * z,
            INK,
        );
    } else {
        caption(ui, nc, r, z, &n.data);
    }
}
