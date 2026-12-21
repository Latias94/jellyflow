//! Measure labels at unit zoom, then let Shoal place the compound argument and
//! route all relations in one pass. Stage widths follow the solved ranks.
use super::*;
use jellyflow_layout::{
    GroupPadding, LayoutAlgorithm, LayoutApplyOptions, LayoutGeometry, LayoutRequest,
    LayoutSpacing, layout,
};

const STAGES: [(&str, Color32); 4] = [
    ("1. PREMISES", BLUE),
    ("2. CORE THESIS", GOLD),
    ("3. ARGUMENTS & EVIDENCE", GREEN),
    ("4. SYNTHESIS", VIOLET),
];

pub(super) fn build() -> Diagram {
    let mut g = Document::new();
    let pro = g.add_node(
        container(
            "Supporting Arguments & Evidence",
            GREEN,
            [0., 0., 300., 180.],
        )
        .with_id(NodeId::from_u64(1)),
    );
    let con = g.add_node(
        container(
            "Counterarguments, Risks & Rebuttals",
            ROSE,
            [0., 0., 300., 180.],
        )
        .with_id(NodeId::from_u64(2)),
    );
    let mut add = |kind, title, detail, color, group| {
        let mut n = card(kind, title, detail, color, [0., 0., 196., 158.]);
        n.container = group;
        // Stable IDs keep sibling ranks in the same order after Reset.
        g.add_node(n.with_id(NodeId::from_u64(g.nodes.len() as u64 + 1)))
    };
    let a = add(
        "premise",
        "Premise A",
        "Fluency can mask forgetting",
        BLUE,
        None,
    );
    let b = add("premise", "Premise B", "Recall depends on cues", BLUE, None);
    let thesis = add(
        "thesis",
        "CENTRAL THESIS",
        "Retrieval strengthens recall",
        GOLD,
        None,
    );
    let claim = add(
        "evidence",
        "Effortful retrieval",
        "Rebuild the memory trace",
        GREEN,
        Some(pro),
    );
    let data = add(
        "evidence",
        "Delayed test",
        "More items recalled after a week",
        GREEN,
        Some(pro),
    );
    let risk = add(
        "evidence",
        "Risk of error",
        "A wrong answer can persist",
        ROSE,
        Some(con),
    );
    let reply = add(
        "evidence",
        "Rapid feedback",
        "Explain missed items at once",
        ROSE,
        Some(con),
    );
    let synthesis = add(
        "result",
        "Key Synthesis",
        "Pair testing with feedback",
        VIOLET,
        None,
    );
    let outlook = add(
        "result",
        "Future Outlook",
        "Test transfer to new tasks",
        VIOLET,
        None,
    );
    for (from, to, text, c, src_ratio, dst_ratio) in [
        (a, thesis, "leads to", BLUE, None, Some(0.32)),
        (b, thesis, "", BLUE, None, Some(0.68)),
        (thesis, claim, "supports", GREEN, Some(0.32), None),
        (thesis, risk, "opposed by", ROSE, Some(0.68), None),
        (claim, data, "", GREEN, None, None),
        (risk, reply, "rebutted by", ROSE, None, None),
        (data, synthesis, "informs", GREEN, None, Some(0.34)),
        (reply, synthesis, "", ROSE, Some(0.34), Some(0.66)),
        (reply, outlook, "", VIOLET, Some(0.66), None),
    ] {
        let mut link = wire(from, to, c);
        if let Some(ratio) = src_ratio {
            link.source_anchor =
                jellyflow::EdgeAnchor::side_at(jellyflow::HandlePosition::Right, ratio);
        }
        if let Some(ratio) = dst_ratio {
            link.target_anchor =
                jellyflow::EdgeAnchor::side_at(jellyflow::HandlePosition::Left, ratio);
        }
        if !text.is_empty() {
            link = link.with_label(text);
        }
        g.add_edge(link.with_id(jellyflow::EdgeId::from_u64(g.edges.len() as u64 + 1)));
    }
    let mut d = Diagram::new(g, CanvasProfile::workflow(), render);
    d.canvas.appearance.theme.background = Color32::from_rgb(252, 249, 240);
    d.prepare = Some(solve);
    d.hud = Some(Hud::Scorecard);
    d.layer = headers;
    d
}

fn solve(d: &mut Diagram, p: &Painter) {
    let sizes = d.store.graph().edges.values().filter_map(|e| {
        let pill = label_extent(p, e.label.as_ref()?, 1., e.data);
        Some((e.id, CanvasSize::new(pill.x, pill.y)))
    });
    let mut request = LayoutRequest::shoal()
        .with_geometry(LayoutGeometry::default().with_edge_label_sizes(sizes));
    request.constraints.group_padding = GroupPadding::new(56., 20., 20., 20.);
    if let LayoutAlgorithm::Shoal(options) = &mut request.algorithm {
        options.spacing = LayoutSpacing {
            nodesep: 42.,
            ranksep: 26.,
            edgesep: 16.,
        };
    }
    let mut result = layout(&d.store, &request).expect("valid argument DAG");
    // Keep the solved endpoints and label centers. Sample each short quadratic
    // bend into the stored polyline so picking follows the painted corners.
    for route in &mut result.edge_routes {
        let points = &route.points;
        let mut rounded = vec![points[0]];
        for triple in points.windows(3) {
            let (a, b, c) = (triple[0], triple[1], triple[2]);
            let radius = 14_f32
                .min(a.distance_to(b) * 0.45)
                .min(b.distance_to(c) * 0.45);
            if radius < 0.1 || a.x == c.x || a.y == c.y {
                rounded.push(b);
                continue;
            }
            let start = b.lerp(a, radius / a.distance_to(b));
            let end = b.lerp(c, radius / b.distance_to(c));
            for i in 0..=6 {
                let t = i as f32 / 6.;
                rounded.push(start.lerp(b, t).lerp(b.lerp(end, t), t));
            }
        }
        rounded.push(*points.last().unwrap());
        route.points = rounded;
    }
    let changes = result.into_changes(
        &d.store,
        &LayoutApplyOptions::geometry().with_edge_routes(true),
    );
    d.store.apply_changes(&changes).unwrap();
    d.store.clear_history();
    d.live_decoration = Some(|store| header_bounds(store).0);
}

fn header_bounds(store: &Store) -> (CanvasRect, [f32; 5]) {
    let mut columns = [(f32::INFINITY, f32::NEG_INFINITY); 4];
    let mut top = f32::INFINITY;
    for n in store.graph().nodes.values() {
        let i = match n.kind.as_str() {
            "premise" => 0,
            "thesis" => 1,
            "result" => 3,
            _ => 2,
        };
        let r = bounds(n);
        top = top.min(r.top());
        columns[i].0 = columns[i].0.min(r.left());
        columns[i].1 = columns[i].1.max(r.right());
    }
    let mut x = [columns[0].0; 5];
    x[4] = columns[3].1;
    for i in 1..4 {
        x[i] = (columns[i - 1].1 + columns[i].0) * 0.5;
    }
    (
        CanvasRect::new(
            CanvasPoint::new(x[0], top - 102.),
            CanvasSize::new(x[4] - x[0], 56.),
        ),
        x,
    )
}

fn headers(p: &Painter, s: &Store, f: &CanvasPaintContext) {
    if f.layer != CanvasPaintLayer::BehindBackdrop {
        return;
    }
    let (header, x) = header_bounds(s);
    let z = f.zoom();
    for (i, (text, color)) in STAGES.iter().enumerate() {
        let rect = CanvasRect::new(
            CanvasPoint::new(x[i], header.top()),
            CanvasSize::new(x[i + 1] - x[i], header.size.height),
        );
        let Some(r) = f.canvas_rect_to_screen(rect) else {
            continue;
        };
        let notch = vec2(18. * z, 0.);
        // Two convex halves avoid triangulating the concave notch.
        for (l, h) in [(r.min, r.right_top()), (r.left_bottom(), r.max)] {
            p.add(Shape::convex_polygon(
                vec![
                    l,
                    h - notch,
                    r.right_center() + vec2(0., (r.center().y - l.y).signum() * 0.6),
                    r.left_center() + notch + vec2(0., (r.center().y - l.y).signum() * 0.6),
                ],
                *color,
                Stroke::NONE,
            ));
        }
        line(p, r.shrink2(vec2(24. * z, 0.)), text, 17. * z, WHITE);
    }
}

pub(super) fn scorecard(ui: &Ui, r: Rect) {
    let p = ui.painter();
    let column =
        |x, w| Rect::from_min_size(r.min + vec2(x * r.width(), 8.), vec2(w * r.width(), 28.));
    line(p, column(0.03, 0.42), "Dialectical Scorecard", 15., INK);
    badge(p, column(0.48, 0.23), 1., "2 supporting", GREEN);
    badge(p, column(0.72, 0.26), 1., "1 risk · 1 reply", ROSE);
}

fn render(ui: &mut Ui, nc: &mut NodeRenderContext<'_>, n: &Node<Card>, r: Rect, z: f32) {
    let p = ui.painter();
    let color = n.data.accent;
    if n.is_container {
        let radius = 10;
        p.rect(
            r,
            radius,
            tint(color, 0.065),
            Stroke::new(1., tint(color, 0.5)),
            StrokeKind::Inside,
        );
        let strip = Rect::from_min_size(r.min, vec2(r.width(), 40. * z));
        p.rect_filled(
            strip,
            egui::CornerRadius {
                nw: radius,
                ne: radius,
                sw: 0,
                se: 0,
            },
            color,
        );
        let mut header = ui.new_child(egui::UiBuilder::new().max_rect(strip).layout(
            egui::Layout::centered_and_justified(egui::Direction::LeftToRight),
        ));
        nc.label(
            &mut header,
            RichText::new(n.data.title)
                .strong()
                .size(18. * z)
                .color(WHITE),
        );
    } else {
        let thesis = n.kind == "thesis";
        surface(p, r, z, color, thesis);
        if thesis {
            p.rect_stroke(
                r.shrink(6. * z),
                (4. * z).max(2.) as u8,
                Stroke::new(z, GOLD),
                StrokeKind::Inside,
            );
        }
        let title = Rect::from_center_size(
            r.center() - vec2(0., 33. * z),
            vec2(r.width() - 22. * z, 32. * z),
        );
        body(
            ui,
            nc,
            title,
            n.data.title,
            19. * z,
            if thesis { GOLD } else { INK },
        );
        body(
            ui,
            nc,
            title.translate(vec2(0., 55. * z)).shrink2(vec2(5. * z, 0.)),
            &n.data.detail,
            18. * z,
            SLATE,
        );
    }
}
