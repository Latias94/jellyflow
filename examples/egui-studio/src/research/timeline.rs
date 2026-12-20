//! Fixed era columns and track containers give each milestone two coordinates.
//! Citation labels follow the arc, even when a milestone is dragged.
use super::*;
use jellyflow::EdgeLabelPlacement;

const ERAS: [&str; 4] = [
    "[2012–2014: Word Vectors]",
    "[2015–2017: Seq2Seq & Attention]",
    "[2018–2021: Self-Supervised Pre-training]",
    "[2022–2025+: Foundation & Reasoning]",
];
const TRACKS: [(&str, Color32); 4] = [
    ("TRACK 1: Representation Foundations", BLUE),
    ("TRACK 2: Architectural Breakthroughs", VIOLET),
    ("TRACK 3: Pre-training & Scale", GREEN),
    ("TRACK 4: Reasoning & Cognitive Synthesis", ORANGE),
];
const ERA: f32 = 410.;
const LANE: f32 = 188.;
const WIDTH: f32 = 4. * ERA;

fn track<const N: usize>(
    g: &mut Document,
    track: usize,
    entries: [(&'static str, &'static str, f32, f32); N],
) -> [NodeId; N] {
    let (title, color) = TRACKS[track];
    let y = LANE * track as f32;
    let frame = g.add_node(container(title, color, [0., y, WIDTH, LANE - 12.]));
    entries.map(|(name, year, x, offset)| {
        let featured = year == "2017";
        let (kind, c, w) = if featured {
            ("breakthrough", GOLD, 224.)
        } else {
            ("milestone", color, 158.)
        };
        g.add_node(card(kind, name, year, c, [x, y + offset, w, 60.]).with_container(frame))
    })
}

pub(super) fn build() -> Diagram {
    let mut g = Document::new();
    let [word, glove] = track(
        &mut g,
        0,
        [("Word2Vec", "2013", 24., 64.), ("GloVe", "2014", 226., 64.)],
    );
    let [seq, attention, transformer] = track(
        &mut g,
        1,
        [
            ("Seq2Seq", "2014", 224., 66.),
            ("Attention", "2015", 430., 24.),
            ("2017 Transformer Breakthrough", "2017", 578., 106.),
        ],
    );
    let [elmo, bert, gpt1, gpt3, instruct] = track(
        &mut g,
        2,
        [
            ("ELMo", "2018", 838., 36.),
            ("BERT", "2018", 1046., 36.),
            ("GPT-1", "2018", 838., 106.),
            ("GPT-3", "2020", 1046., 106.),
            ("InstructGPT", "2022", 1260., 76.),
        ],
    );
    let [chain, tree, models] = track(
        &mut g,
        3,
        [
            ("Chain-of-Thought", "2022", 1244., 36.),
            ("Tree of Thoughts", "2023", 1462., 36.),
            ("Reasoning Models", "2024–2025+", 1462., 106.),
        ],
    );
    // The label offsets leave the diagonal corridor between tracks clear.
    for (from, to, text, progress, offset) in [
        (word, glove, "", 0.5, 0.),
        (word, seq, "pioneered", 0.42, -14.),
        (glove, attention, "derived from", 0.54, -18.),
        (seq, attention, "", 0.5, 0.),
        (attention, transformer, "", 0.5, 0.),
        (transformer, elmo, "cited by 12k+", 0.48, -22.),
        (transformer, gpt1, "paradigm shift", 0.43, 28.),
        (elmo, bert, "", 0.5, 0.),
        (gpt1, gpt3, "", 0.5, 0.),
        (gpt3, instruct, "", 0.5, 0.),
        (gpt3, chain, "", 0.5, 0.),
        (instruct, chain, "", 0.5, 0.),
        (chain, tree, "", 0.5, 0.),
        (tree, models, "", 0.5, 0.),
    ] {
        let mut link = wire(from, to, g.nodes[&from].data.accent);
        if g.nodes[&from].container != g.nodes[&to].container {
            link.data = link.data.with_dash(7., 4.);
        }
        if [word, attention, instruct, tree].contains(&from) && to != glove {
            link.source_anchor = EdgeAnchor::side(HandlePosition::Bottom);
            link.target_anchor = EdgeAnchor::side(HandlePosition::Top);
        } else if from == glove {
            link.target_anchor = EdgeAnchor::side(HandlePosition::Top);
        } else if from == transformer && to == gpt1 {
            link.source_anchor = EdgeAnchor::side(HandlePosition::Bottom);
        }
        if !text.is_empty() {
            link = link
                .with_label(text)
                .with_label_placement(EdgeLabelPlacement::AlongPath {
                    progress,
                    normal_offset: offset,
                    tangent_offset: 0.,
                });
        }
        g.add_edge(link);
    }
    let mut d = Diagram::new(g, CanvasProfile::workflow(), render);
    d.layer = epochs;
    d.decoration = Some(CanvasRect::new(
        CanvasPoint::new(0., -68.),
        CanvasSize::new(WIDTH, 68.),
    ));
    d.filters = vec![
        ("All Eras", EmphasisMode::None),
        (
            "Breakthrough Lineage",
            EmphasisMode::Custom {
                nodes: [word, seq, attention, transformer, gpt1, gpt3].into(),
                edges: Default::default(),
            },
        ),
        (
            "Reasoning Frontier",
            EmphasisMode::Custom {
                nodes: [gpt3, instruct, chain, tree, models].into(),
                edges: Default::default(),
            },
        ),
    ];
    d
}

fn epochs(p: &Painter, _: &Store, f: &CanvasPaintContext) {
    if f.layer != CanvasPaintLayer::AboveBackdrop {
        return;
    }
    let z = f.zoom();
    for (i, text) in ERAS.iter().enumerate() {
        let era = CanvasRect::new(
            CanvasPoint::new(i as f32 * ERA, -66.),
            CanvasSize::new(ERA, 4. * LANE + 54.),
        );
        let Some(r) = f.canvas_rect_to_screen(era) else {
            continue;
        };
        if i > 0 {
            p.extend(Shape::dashed_line(
                &[r.min, r.left_bottom()],
                Stroke::new(1.3 * z, SLATE.gamma_multiply(0.6)),
                8. * z,
                5. * z,
            ));
        }
        let top = Rect::from_min_size(r.min, vec2(r.width(), 48. * z)).shrink2(vec2(9. * z, 0.));
        line(p, top, text, 17. * z, INK);
        let tick = vec2(0., 8. * z);
        p.add(Shape::line(
            vec![
                top.left_bottom() - tick,
                top.left_bottom(),
                top.max,
                top.max - tick,
            ],
            Stroke::new(1.5 * z, TRACKS[i].1),
        ));
    }
}

fn render(p: &Painter, n: &Node<Card>, r: Rect, z: f32) {
    let c = n.data.accent;
    if n.is_container {
        p.rect_filled(r, 6, tint(c, 0.09));
        p.rect_filled(Rect::from_min_size(r.min, vec2(8. * z, r.height())), 4, c);
        line(
            p,
            Rect::from_min_size(
                r.min + vec2(12., if c == VIOLET { 144. } else { 6. }) * z,
                vec2(370., 26.) * z,
            ),
            n.data.title,
            16. * z,
            c,
        );
    } else {
        let star = n.kind == "breakthrough";
        surface(p, r, z, c, star);
        if star {
            p.rect_stroke(
                r.expand(4. * z),
                10,
                Stroke::new(1.4 * z, c),
                StrokeKind::Outside,
            );
            line(p, r.shrink2(vec2(10. * z, 0.)), n.data.title, 17. * z, INK);
        } else {
            caption(p, r, z, &n.data);
        }
    }
}
