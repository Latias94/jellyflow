//! Horizontal tracks share one year axis. The epoch grid is a world layer,
//! independent of citation routing and the cards' container membership.
use super::*;
use jellyflow::{CanvasEngine, ViewportTransform};
const ERAS: [(f32, f32, &str); 4] = [
    (0., 330., "[2012–2014]"),
    (330., 706., "[2015–2017]"),
    (706., 1320., "[2018–2021]"),
    (1320., 1830., "[2022–2025+]"),
];
const PITCH: f32 = 202.;
pub(super) fn build() -> Scene {
    let mut g = Document::new();
    let lanes: Vec<_> = [
        ("Representation Foundations", BLUE),
        ("Architectural Breakthroughs", TEAL),
        ("Pre-training & Scale", PURPLE),
        ("Reasoning & Cognitive Synthesis", ROSE),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (title, color))| {
        g.add_node(
            Card::new(title, ["T1", "T2", "T3", "T4"][i], color)
                .face(Face::Lane)
                .at(rect(0., i as f32 * PITCH, 1830., 186.)),
        )
    })
    .collect();
    let mut add = |lane: usize, x: f32, w: f32, card: Card| {
        // T2 carries its caption below the cards, the other lanes above them.
        let offset = if lane == 1 { 44. } else { 56. };
        g.add_node(
            card.at(rect(x, lane as f32 * PITCH + offset, w, 108.))
                .with_container(lanes[lane]),
        )
    };
    let milestone = |title, year, color, tags| {
        Card::new(title, year, color)
            .tags(tags)
            .face(Face::Milestone)
    };
    let word = add(
        0,
        52.,
        122.,
        milestone("Word2Vec", "2013", BLUE, &["Mikolov et al."]),
    );
    let glove = add(
        0,
        194.,
        126.,
        milestone("GloVe", "2014", BLUE, &["Pennington et al."]),
    );
    let seq = add(
        1,
        132.,
        170.,
        milestone("Seq2Seq", "2014", BLUE, &["Sutskever et al."]),
    );
    let att = add(
        1,
        344.,
        140.,
        milestone("Attention", "2015", TEAL, &["Bahdanau et al."]),
    );
    let transformer = add(
        1,
        510.,
        180.,
        Card::new("Transformer", "2017", PURPLE)
            .face(Face::Breakthrough)
            .tags(&["Vaswani et al."]),
    );
    let elmo = add(
        0,
        718.,
        128.,
        milestone("ELMo", "2018", PURPLE, &["Peters et al."]),
    );
    let sentence = add(
        0,
        880.,
        174.,
        milestone("Sentence-BERT", "2019", PURPLE, &["Reimers & Gurevych"]),
    );
    let contrast = add(
        0,
        1120.,
        156.,
        milestone("SimCSE", "2021", PURPLE, &["Gao et al."]),
    );
    let embed = add(
        0,
        1380.,
        152.,
        milestone("E5", "2022", ROSE, &["Wang et al."]),
    );
    let sparse = add(
        1,
        1120.,
        160.,
        milestone("Longformer", "2020", PURPLE, &["Beltagy et al."]),
    );
    let flash = add(
        1,
        1380.,
        160.,
        milestone("FlashAttention", "2022", ROSE, &["Dao et al."]),
    );
    let bert = add(
        2,
        870.,
        124.,
        milestone("BERT", "2018", PURPLE, &["Devlin et al."]),
    );
    let gpt = add(
        2,
        1020.,
        130.,
        milestone("GPT-1", "2018", PURPLE, &["Radford et al."]),
    );
    let scale = add(
        2,
        1174.,
        132.,
        milestone("GPT-3", "2020", PURPLE, &["Brown et al."]),
    );
    let instruct = add(
        2,
        1360.,
        160.,
        milestone("InstructGPT", "2022", ROSE, &["Ouyang et al."]),
    );
    let chain = add(
        3,
        1334.,
        150.,
        milestone("Chain-of-Thought", "2022", ROSE, &["Wei et al."]),
    );
    let tree = add(
        3,
        1502.,
        144.,
        milestone("Tree of Thoughts", "2023", ROSE, &["Yao et al."]),
    );
    let reasoning = add(
        3,
        1664.,
        152.,
        milestone("Reasoning Models", "2025", ROSE, &["Guo et al."]),
    );
    for (a, b, label, progress, normal, dashed) in [
        (word, glove, "", 0.5, 0., false),
        (word, seq, "pioneered", 0.30, -4., false),
        (seq, att, "", 0.5, 0., false),
        (att, transformer, "", 0.5, 0., false),
        (glove, elmo, "", 0.5, 0., true),
        (elmo, sentence, "", 0.5, 0., false),
        (sentence, contrast, "", 0.5, 0., false),
        (contrast, embed, "", 0.5, 0., false),
        (transformer, sparse, "", 0.5, 0., true),
        (sparse, flash, "", 0.5, 0., false),
        (transformer, bert, "cited by 12k+", 0.37, 5., true),
        (transformer, gpt, "paradigm shift", 0.36, 4., false),
        (bert, sentence, "derived from", 0.62, 5., true),
        (gpt, scale, "", 0.5, 0., false),
        (scale, instruct, "", 0.5, 0., false),
        (scale, chain, "prompting", 0.68, 4., true),
        (instruct, reasoning, "alignment", 0.6, -5., true),
        (chain, tree, "", 0.5, 0., false),
        (tree, reasoning, "", 0.5, 0., false),
    ] {
        let mut edge = wire(a, b, g.nodes[&a].data.color);
        if !label.is_empty() {
            let curvature = match label {
                "pioneered" => 0.18,
                "cited by 12k+" => 0.15,
                "derived from" => 0.14,
                "alignment" => -0.16,
                _ => -0.12,
            };
            edge = edge.with_route(EdgeRoute::Arc { curvature });
        }
        if (a == transformer && b == gpt) || b == reasoning && a == instruct {
            edge.target_anchor = jellyflow::EdgeAnchor::side(jellyflow::HandlePosition::Top);
        }
        edge.data.dashed = dashed;
        if !label.is_empty() {
            edge = edge.with_label(label).with_label_placement(
                EdgeLabelPlacement::along_path(progress).with_normal_offset(normal),
            );
        }
        g.add_edge(edge);
    }
    let mut scene = Scene::new(
        g,
        "Citation paths    /    Solid   Direct lineage       Dashed   Cross-track influence",
    );
    scene.filters = vec![
        ("All Eras", vec![]),
        (
            "Breakthrough Lineage",
            vec![word, seq, att, transformer, bert, gpt, scale],
        ),
        (
            "Reasoning Frontier",
            vec![scale, instruct, chain, tree, reasoning],
        ),
    ];
    scene.paint = |_, p| {
        if p.frame.layer != CanvasPaintLayer::AboveBackdrop {
            return;
        }
        for (x, end, label) in ERAS {
            if x > 0. {
                p.line((x, -12.), (x, PITCH * 4. - 16.), tint(MUTED, 130), true);
                let callout = rect(x - 69., -12., 138., 26.);
                p.panel(callout, rgb(PURPLE).into(), 13.);
                p.text("Paradigm Shift", callout, 13., 0xffffff);
            }
            p.path(
                &[
                    (x + 8., -10.),
                    (x + 8., -21.),
                    (end - 8., -21.),
                    (end - 8., -10.),
                ],
                tint(MUTED, 140),
                false,
                false,
            );
            p.text(label, rect(x, -54., end - x, 28.), 18., INK);
        }
    };
    scene
}

pub(super) const WIDTH: f32 = 544.;
pub(super) fn center(index: usize) -> CanvasPoint {
    let (from, to, _) = ERAS[index];
    CanvasPoint::new((from + to) / 2., PITCH * 2. - 8.)
}
pub(super) fn next(era: Option<usize>, right: bool) -> usize {
    if right {
        era.map_or(0, |i| (i + 1).min(ERAS.len() - 1))
    } else {
        era.map_or(ERAS.len() - 1, |i| i.saturating_sub(1))
    }
}
pub(super) fn camera_era(engine: &CanvasEngine, size: ViewSize) -> Option<usize> {
    let x = engine
        .safe_viewport_rect(size)
        .center()?
        .to_canvas_point(engine.viewport_destination())?
        .x;
    Some(
        ERAS.partition_point(|&(_, end, _)| end <= x)
            .min(ERAS.len() - 1),
    )
}

fn era_viewport(engine: &CanvasEngine, size: ViewSize, index: usize) -> Option<ViewportTransform> {
    let anchor = engine.safe_viewport_rect(size).center()?;
    let mut target = engine.viewport();
    target.pan = CanvasPoint::new(anchor.x / target.zoom, anchor.y / target.zoom) - center(index);
    Some(target)
}

fn scrub(this: &mut Research, index: usize, window: &mut Window, cx: &mut Context<Research>) {
    this.canvas.update(cx, |canvas, cx| {
        let Some(target) = era_viewport(&canvas.engine(), canvas.viewport_size(), index) else {
            return;
        };
        if canvas.is_camera_preview_active() || canvas.begin_camera_preview(cx) {
            canvas.preview_viewport(target, window, cx);
        }
    });
    cx.notify();
}

fn finish(this: &mut Research, window: &mut Window, cx: &mut Context<Research>) {
    if this.canvas.read(cx).is_camera_preview_active() {
        this.canvas.update(cx, |canvas, cx| {
            canvas.commit_camera_preview(None, window, cx)
        });
        cx.notify();
    }
}

pub(super) fn step(
    this: &mut Research,
    key: &gpui_kit::Keystroke,
    window: &mut Window,
    cx: &mut Context<Research>,
) -> bool {
    if this.canvas.read(cx).is_camera_preview_active() {
        if key.key == "escape" {
            this.canvas.update(cx, |canvas, cx| {
                canvas.cancel_camera_preview(None, window, cx)
            });
            cx.notify();
        }
        return matches!(key.key.as_str(), "escape" | "left" | "right");
    }
    let canvas = this.canvas.read(cx);
    if key.modifiers != Default::default()
        || canvas.has_active_gesture()
        || !matches!(key.key.as_str(), "left" | "right")
    {
        return false;
    }
    let index = next(
        camera_era(&canvas.engine(), canvas.viewport_size()),
        key.key == "right",
    );
    this.canvas.update(cx, |canvas, cx| {
        canvas.center_on_with_insets(
            center(index),
            canvas.viewport().zoom,
            canvas.safe_insets(),
            Some(jellyflow::ViewportTransition::FAST),
            window,
            cx,
        );
    });
    cx.notify();
    true
}
pub(super) fn scrubber(this: &Research, cx: &mut Context<Research>) -> Div {
    use gpui_kit::MouseButton;
    let canvas = this.canvas.read(cx);
    let era = camera_era(&canvas.engine(), canvas.viewport_size());
    div()
        .absolute()
        .bottom(px(14.))
        .w_full()
        .flex()
        .justify_center()
        .child(
            div()
                .id("eras")
                .w(px(WIDTH))
                .h(px(48.))
                .flex()
                .items_center()
                .p(px(5.))
                .occlude()
                .bg(rgb(0xffffff))
                .border_1()
                .border_color(tint(INK, 32))
                .shadow_sm()
                .rounded(px(14.))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| finish(this, window, cx)),
                )
                .on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| finish(this, window, cx)),
                )
                .children(ERAS.iter().enumerate().map(|(i, &(_, _, name))| {
                    let active = era == Some(i);
                    div()
                        .id(("era", i))
                        .flex_1()
                        .h_full()
                        .flex()
                        .relative()
                        .justify_center()
                        .items_center()
                        .rounded(px(8.))
                        .cursor_pointer()
                        .bg(if active { rgb(PURPLE) } else { rgb(0xffffff) })
                        .text_color(rgb(if active { 0xffffff } else { INK }))
                        .text_size(px(12.))
                        .line_height(px(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .font_features(tabular())
                        .hover(move |s| s.bg(rgb(if active { PURPLE } else { 0xf0ecfa })))
                        .child(name)
                        .child(
                            div()
                                .absolute()
                                .bottom_0()
                                .left_0()
                                .right_0()
                                .h(px(3.))
                                .bg(tint(if active { 0xffffff } else { PURPLE }, 95)),
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, window, cx| {
                                scrub(this, i, window, cx);
                                cx.stop_propagation();
                            }),
                        )
                        .on_mouse_move(cx.listener(
                            move |this, event: &gpui_kit::MouseMoveEvent, window, cx| {
                                if this.canvas.read(cx).is_camera_preview_active()
                                    && event.pressed_button == Some(MouseButton::Left)
                                {
                                    let canvas = this.canvas.read(cx);
                                    if camera_era(&canvas.engine(), canvas.viewport_size())
                                        != Some(i)
                                    {
                                        scrub(this, i, window, cx);
                                    }
                                }
                            },
                        ))
                })),
        )
}

#[test]
fn scrub_coalesces_history_and_escape_preserves_prior_stop() {
    let size = ViewSize::new(780., 460.);
    for commit in [true, false] {
        let mut engine = CanvasEngine::new(GenealogyTimeline.profile());
        let prior = engine.viewport();
        engine.center_on(size, center(1), 1.25, None);
        let start = engine.viewport();
        assert_eq!(camera_era(&engine, size), Some(1));
        assert!(engine.begin_camera_preview());
        for i in 0..40 {
            engine.preview_viewport(era_viewport(&engine, size, i % 4).unwrap());
            assert_eq!(camera_era(&engine, size), Some(i % 4));
        }
        let end = engine.viewport();
        if commit {
            engine.commit_camera_preview(None);
            assert_eq!(engine.viewport(), end);
            engine.navigate_back(None);
        } else {
            engine.cancel_camera_preview(None);
        }
        assert!(!engine.is_camera_preview_active());
        assert_eq!(engine.viewport(), start);
        engine.navigate_back(None);
        assert_eq!(engine.viewport(), prior);
        assert!(!engine.can_navigate_back());
        assert!(!engine.needs_tick());
    }
}
