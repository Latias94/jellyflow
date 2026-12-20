//! A comparison matrix uses containment for columns and independent edges for
//! evidence. Socket shape and endpoint color carry separate information.
use super::*;
use jellyflow::EdgeMarkerKind::{Bar, Circle, CircleOpen};

const MATRIX: &str = "SYNTHESIS THEMES & CROSS-PAPER MATRIX";
const ROW: f32 = 146.;
const HEIGHT: f32 = 654.;

pub(super) fn build() -> Diagram {
    let mut g = Document::new();
    let [sources, methods, themes, verdicts] = [
        ("SOURCE PAPERS", BLUE, 0., 242.),
        ("CORE METHODOLOGY & ARCHITECTURE", VIOLET, 312., 310.),
        (MATRIX, GREEN, 718., 356.),
        ("RESEARCH GAPS & VERDICT", GOLD, 1160., 292.),
    ]
    .map(|(title, c, x, w)| g.add_node(container(title, c, [x, 0., w, HEIGHT])));
    let mut method_ids = Vec::new();
    let mut theme_ids = Vec::new();
    for (i, (paper, focus, method, detail, theme, claim, tags, color)) in [
        (
            "Vaswani 2017",
            "Attention Is All You Need",
            "Self-attention",
            "Parallel token interactions",
            "Context matters",
            "Attention links distant tokens",
            &["Consensus"],
            BLUE,
        ),
        (
            "Devlin 2019",
            "BERT",
            "Masked language modeling",
            "Bidirectional context",
            "Transfer learning",
            "Pre-training helps new tasks",
            &["Consensus"],
            GREEN,
        ),
        (
            "Brown 2020",
            "GPT-3",
            "Autoregressive scaling",
            "In-context examples",
            "Adaptation strategy",
            "Fine-tune weights or prompt?",
            &["Contradiction"],
            ROSE,
        ),
        (
            "Bubeck 2023",
            "Sparks of AGI",
            "Capability probes",
            "Exploratory task suite",
            "Generalization",
            "Do gains survive new tasks?",
            &["Unresolved Gap"],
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
        let mut synthesis =
            card("theme", theme, claim, color, [750., y - 5., 292., 106.]).with_container(themes);
        synthesis.data.tags = tags;
        let theme = g.add_node(synthesis);
        method_ids.push(method);
        theme_ids.push(theme);
        connect(&mut g, paper, method, color, CircleOpen);
        connect(
            &mut g,
            method,
            theme,
            color,
            if color == ROSE { Bar } else { CircleOpen },
        );
    }
    for (a, b) in [(0, 1), (1, 2), (2, 3)] {
        connect(&mut g, method_ids[a], theme_ids[b], SLATE, CircleOpen);
    }
    let gap = g.add_node(
        card(
            "gap",
            "Evaluation gap",
            "Benchmarks may be familiar",
            ROSE,
            [1180., 137., 252., 100.],
        )
        .with_container(verdicts),
    );
    let h1 = g.add_node(
        card(
            "hypothesis",
            "Target Research Hypothesis (H1)",
            "Novel tasks narrow the scale advantage",
            GOLD,
            [1176., 410., 260., 138.],
        )
        .with_container(verdicts),
    );
    for (i, id) in theme_ids.into_iter().enumerate() {
        connect(
            &mut g,
            id,
            if i < 2 { gap } else { h1 },
            if i < 2 { GREEN } else { GOLD },
            if i == 2 { Bar } else { CircleOpen },
        );
    }
    let mut d = Diagram::new(g, CanvasProfile::workflow(), render);
    d.layer = hairlines;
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
        .with_marker_scale(1.35)
        .with_endpoint_backoff(2., 6.);
    // Keep evidence from adjacent rows on distinct sockets.
    if c == SLATE {
        link.source_anchor = EdgeAnchor::side_at(HandlePosition::Right, 0.78);
        link.target_anchor = EdgeAnchor::side_at(HandlePosition::Left, 0.22);
    } else if g.nodes[&from].kind == "theme" {
        let above = bounds(&g.nodes[&from]).top() < bounds(&g.nodes[&to]).top();
        link.target_anchor =
            EdgeAnchor::side_at(HandlePosition::Left, if above { 0.3 } else { 0.7 });
    }
    g.add_edge(link);
}

fn hairlines(p: &Painter, s: &Store, f: &CanvasPaintContext) {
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
    for i in 0..=4 {
        p.hline(r.x_range(), r.top() + (59. + ROW * i as f32) * z, stroke);
    }
    for i in 1..4 {
        p.vline(
            r.left() + r.width() * i as f32 / 4.,
            r.top() + 59. * z..=r.bottom() - 11. * z,
            stroke,
        );
    }
}

fn render(p: &Painter, n: &Node<Card>, r: Rect, z: f32) {
    let c = n.data.accent;
    if n.is_container {
        p.rect(
            r,
            8,
            tint(c, 0.055),
            Stroke::new(1., tint(c, 0.35)),
            StrokeKind::Inside,
        );
        let heading = Rect::from_min_size(r.min, vec2(r.width(), 52. * z));
        line(
            p,
            heading.shrink2(vec2(10. * z, 0.)),
            n.data.title,
            15. * z,
            c,
        );
        p.hline(r.x_range(), heading.bottom(), Stroke::new(2. * z, c));
        return;
    }
    surface(p, r, z, c, n.kind == "hypothesis");
    if n.kind == "paper" {
        let q = r.right_top();
        p.add(Shape::convex_polygon(
            vec![q - vec2(26. * z, 0.), q, q + vec2(0., 26. * z)],
            c,
            Stroke::NONE,
        ));
    }
    if let Some(tag) = n.data.tags.first() {
        caption(p, r.translate(vec2(0., -14. * z)), z, &n.data);
        badge(
            p,
            Rect::from_center_size(r.center_bottom() - vec2(0., 23. * z), vec2(126., 24.) * z),
            z,
            tag,
            c,
        );
    } else {
        caption(p, r, z, &n.data);
    }
}
