//! Compound Shoal layout. Labels reserve the same space the renderer will use.
use super::*;
use jellyflow_layout::{
    GroupPadding, LayoutAlgorithm, LayoutConstraints, LayoutGeometry, LayoutSpacing, ShoalOptions,
};

pub(super) fn build(measure: impl Fn(&str) -> CanvasSize) -> Scene {
    let mut g = Document::new();
    let mut add = |stage: &str, card: Card, group: Option<NodeId>| {
        let mut node = card.at(rect(0., 0., 180., 168.));
        node.kind = stage.into();
        node.container = group;
        g.add_node(node)
    };
    let a = add(
        "premise",
        Card::new(
            "Premise A",
            "Timely feedback helps while a problem is still fresh.",
            BLUE,
        )
        .tags(&["Learning science"]),
        None,
    );
    let b = add(
        "premise",
        Card::new(
            "Premise B",
            "Large classes limit how often a tutor can respond individually.",
            BLUE,
        )
        .tags(&["Capacity"]),
        None,
    );
    let thesis = add(
        "thesis",
        Card::new(
            "CENTRAL THESIS",
            "Teachers can use AI tutors to extend formative feedback.",
            GOLD,
        )
        .face(Face::Gold),
        None,
    );
    let pro = add(
        "evidence",
        Card::new("Supporting Arguments & Evidence", "", TEAL).face(Face::Panel),
        None,
    );
    let con = add(
        "evidence",
        Card::new("Counterarguments, Risks & Rebuttals", "", ROSE).face(Face::Panel),
        None,
    );
    let practice = add(
        "evidence",
        Card::new(
            "Guided practice",
            "A short hint lets learners try again.",
            TEAL,
        )
        .tags(&["Mechanism"]),
        Some(pro),
    );
    let evidence = add(
        "evidence",
        Card::new(
            "Retrieval gains",
            "Compare unaided recall after a delay across both groups.",
            TEAL,
        )
        .tags(&["Evidence test"]),
        Some(pro),
    );
    let risk = add(
        "evidence",
        Card::new(
            "Overreliance",
            "Immediate answers can replace productive struggle.",
            ROSE,
        )
        .tags(&["Risk"]),
        Some(con),
    );
    let rebuttal = add(
        "evidence",
        Card::new(
            "Hint before answer",
            "Require a first attempt and let teachers audit the hints.",
            ROSE,
        )
        .tags(&["Safeguard"]),
        Some(con),
    );
    let synthesis = add(
        "synthesis",
        Card::new(
            "Key Synthesis",
            "Prioritize supervised hints and measure independent learning.",
            PURPLE,
        )
        .tags(&["Conditional claim"]),
        None,
    );
    let outlook = add(
        "synthesis",
        Card::new(
            "Future Outlook",
            "Run a classroom trial with delayed tests and an equity audit.",
            PURPLE,
        )
        .tags(&["Next study"]),
        None,
    );
    for (source, target, label, c) in [
        (a, thesis, "leads to", BLUE),
        (b, thesis, "motivates", BLUE),
        (thesis, practice, "supports", TEAL),
        (practice, evidence, "predicts", TEAL),
        (thesis, risk, "challenges", ROSE),
        (risk, rebuttal, "rebuts", ROSE),
        (evidence, synthesis, "informs", TEAL),
        (rebuttal, synthesis, "qualifies", ROSE),
        (synthesis, outlook, "informs", PURPLE),
    ] {
        g.add_edge(
            wire(source, target, c)
                .with_route(EdgeRoute::smooth_step())
                .with_label(label),
        );
    }
    let sizes = g
        .edges
        .iter()
        .filter_map(|(&id, edge)| Some((id, measure(edge.label.as_deref()?))));
    let geometry = LayoutGeometry::default().with_edge_label_sizes(sizes);
    let mut options = ShoalOptions::default();
    options.spacing = LayoutSpacing {
        nodesep: 28.,
        ranksep: 10.,
        edgesep: 12.,
    };
    let request = LayoutRequest::new(LayoutAlgorithm::Shoal(options))
        .with_geometry(geometry)
        .with_constraints(
            LayoutConstraints::default().with_group_padding(GroupPadding {
                top: 46.,
                bottom: 46.,
                left: 14.,
                right: 14.,
            }),
        );
    let legend = "Argument map    /    Green   Supporting evidence       Rose   Counterargument       Violet   Synthesis";
    let mut result = match layout(&g, &request) {
        Ok(result) => result,
        Err(error) => {
            eprintln!("Could not lay out the argument map: {error}");
            return Scene::new(g, legend);
        }
    };
    // Shoal can choose either vertical orientation. Mirror the entire solution,
    // including bends and label centers, to preserve every clearance.
    let y = |id| result.nodes.iter().find(|n| n.node == id).map(|n| n.pos.y);
    if y(pro).zip(y(con)).is_some_and(|(pro, con)| pro > con) {
        for n in &mut result.nodes {
            n.pos.y = -n.pos.y - n.size.height;
            n.center.y = -n.center.y;
        }
        for route in &mut result.edge_routes {
            for point in route.points.iter_mut().chain(route.label_center.iter_mut()) {
                point.y = -point.y;
            }
        }
    }
    let derived = result.to_derived_edge_routes(14.);
    let mut scene = Scene::new(apply_layout(g, result, false), legend);
    scene.derived_routes = derived;
    scene.paint = header;
    scene.extra_bounds = Some(header_bounds);
    scene
}

const STAGES: [(&str, &str, u32); 4] = [
    ("premise", "BACKGROUND & PREMISES", BLUE),
    ("thesis", "CORE THESIS", GOLD),
    ("evidence", "ARGUMENT BRANCHES & EVIDENCE", TEAL),
    ("synthesis", "SYNTHESIS & CONCLUSIONS", PURPLE),
];

fn stage_rects(graph: &Document) -> Vec<(CanvasRect, &'static str, u32)> {
    let min_y = graph
        .nodes
        .values()
        .map(|n| n.pos.y)
        .fold(f32::INFINITY, f32::min);
    if !min_y.is_finite() {
        return Vec::new();
    }
    let y = min_y - 62.;
    STAGES
        .into_iter()
        .filter_map(|(key, label, color)| {
            let (left, right) = graph
                .nodes
                .values()
                .filter(|n| n.kind == key)
                .map(bounds)
                .fold((f32::INFINITY, f32::NEG_INFINITY), |(l, r), b| {
                    (l.min(b.left()), r.max(b.right()))
                });
            (left < right).then(|| (rect(left - 8., y, right - left + 16., 40.), label, color))
        })
        .collect()
}

pub(super) fn header_bounds(graph: &Document) -> Option<CanvasRect> {
    stage_rects(graph)
        .into_iter()
        .map(|(r, _, _)| r)
        .reduce(|acc, r| acc.union(r).unwrap_or(acc))
}

fn header(graph: &Document, p: &mut Painter<'_>) {
    if p.frame.layer != CanvasPaintLayer::BehindBackdrop {
        return;
    }
    for (r, label, color) in stage_rects(graph) {
        p.chevron(r, color);
        p.text(label, r, 12., color);
    }
}

pub(super) fn panels(size: ViewSize) -> Vec<ViewRect> {
    if size.width < 320. || size.height < 74. {
        return vec![];
    }
    let width = ((size.width - 44.) * 0.5).min(288.);
    [16., size.width - width - 16.]
        .map(|x| {
            ViewRect::new(
                ViewPoint::new(x, size.height - 74.),
                ViewSize::new(width, 60.),
            )
        })
        .into()
}

#[test]
fn hud_panels_share_the_available_width() {
    for width in [300., 320., 512., 619., 620., 900.] {
        let rects = panels(ViewSize::new(width, 420.));
        if width < 320. {
            assert!(rects.is_empty());
            continue;
        }
        assert_eq!(rects.len(), 2);
        assert!(!rects[0].intersects(rects[1]));
        assert_eq!(rects[1].origin.x + rects[1].size.width, width - 16.);
    }
}

pub(super) fn hud(size: ViewSize) -> impl Iterator<Item = Div> {
    [
        (
            "Source Excerpt Stream",
            "“A short hint lets learners try again.”",
            BLUE,
        ),
        (
            "Dialectical Scorecard",
            "2 premises   ·   1 risk   ·   1 safeguard",
            TEAL,
        ),
    ]
    .into_iter()
    .zip(panels(size))
    .map(|((name, detail, c), rect)| {
        div()
            .absolute()
            .top(px(rect.origin.y))
            .left(px(rect.origin.x))
            .w(px(rect.size.width))
            .h(px(rect.size.height))
            .occlude()
            .flex()
            .flex_col()
            .justify_center()
            .px(px(14.))
            .rounded(px(11.))
            .border_1()
            .border_color(tint(c, 60))
            .bg(rgb(0xffffff))
            .shadow_sm()
            .text_size(px(13.))
            .line_height(px(19.))
            .text_color(rgb(c))
            .child(div().truncate().font_weight(FontWeight::BOLD).child(name))
            .child(div().truncate().text_color(rgb(MUTED)).child(detail))
    })
}
