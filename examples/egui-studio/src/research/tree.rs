//! A branch hierarchy owns the reading order. Excerpts have no authored edges.
use super::*;
use jellyflow::{BranchAttachment, BranchConnectorStyle, BranchLayoutMode, BranchSide};
use jellyflow_egui::{RevealOptions, RevealRestore};
use jellyflow_layout::{
    LayoutAlgorithm, LayoutApplyOptions, LayoutGeometry, LayoutRequest, LayoutScratch, TreeMode,
    layout,
};
use jellyflow_mindmap::{MindmapCommand, MindmapPolicy, plan_mindmap_command};

const CHAPTER: &str = "Chapter 4: Memory Architecture & Systems";
const REPORT: &str = "p. 108: Sperling's Partial Report Paradigm";
const THEMES: [(&str, Color32); 4] = [
    ("1. Sensory Memory", BLUE),
    ("2. Working Memory", ORANGE),
    ("3. Long-Term Memory", VIOLET),
    ("4. Retrieval & Forgetting", GREEN),
];

pub(super) fn build() -> Diagram {
    let mut g = Document::new();
    let root = g.add_node(card("chapter", CHAPTER, "", BLUE, [0., 0., 284., 150.]));
    let themes = THEMES.map(|(title, c)| {
        let order = g.nodes.len() as i64;
        g.add_node(
            card("theme", title, "", c, [0., 0., 222., 62.])
                .with_branch_parent(root, order)
                .with_branch_side(BranchSide::Right),
        )
    });
    let excerpts = [
        (
            0,
            "Iconic traces fade rapidly",
            REPORT,
            "A tone cues one row after the flash.",
            &["Experiment", "Core Model"],
        ),
        (
            1,
            "Rehearsal sustains sound",
            "p. 115: Articulatory Suppression Effect",
            "Repeating a syllable blocks rehearsal.",
            &["Experiment", "Core Model"],
        ),
        (
            1,
            "Chunks reduce load",
            "p. 118: Chunking Capacity",
            "Group familiar items into one unit.",
            &["Definition", "Review"],
        ),
        (
            2,
            "Concepts share links",
            "p. 128: Semantic Memory Network",
            "Activation spreads to related concepts.",
            &["Core Model", "Definition"],
        ),
        (
            2,
            "Traces become stable",
            "p. 132: Hippocampal Consolidation",
            "Replay helps stabilize new associations.",
            &["Core Model", "Definition"],
        ),
        (
            3,
            "Recall depends on cues",
            "p. 141: Encoding Specificity",
            "Reinstate the context to improve recall.",
            &["Definition", "Review"],
        ),
    ];
    for (i, (theme, claim, title, detail, tags)) in excerpts.into_iter().enumerate() {
        let c = THEMES[theme].1;
        let parent = g.add_node(
            card("claim", claim, "", c, [0., 0., 216., 44.])
                .with_branch_parent(themes[theme], i as i64)
                .with_branch_connector(
                    BranchConnectorStyle::new()
                        .with_attachment(BranchAttachment::bottom_underline(2)),
                ),
        );
        let mut excerpt = card(
            "excerpt",
            title,
            detail,
            c,
            [0., 0., 330., if title == REPORT { 148. } else { 92. }],
        );
        excerpt.data.tags = tags;
        g.add_node(excerpt.with_branch_parent(parent, 0).with_branch_connector(
            BranchConnectorStyle::new().with_attachment(BranchAttachment::SideCenter),
        ));
    }
    let mut profile = CanvasProfile::mindmap_derived();
    profile.drop.orientation = BranchLayoutMode::Right;
    profile.scene.keep_selected_full_lod = true;
    profile.scene.lod_hysteresis = 0.04;
    let mut d = Diagram::new(g, profile, render);
    d.canvas.appearance.theme.background = Color32::from_rgb(247, 247, 242);
    let mut request = LayoutRequest::tree(TreeMode::Right);
    if let LayoutAlgorithm::Tree(t) = &mut request.algorithm {
        t.node_gap = 18.;
        t.rank_gap = 56.;
    }
    let changes = layout(&d.store, &request)
        .unwrap()
        .into_changes(&d.store, &LayoutApplyOptions::geometry());
    d.store.apply_changes(&changes).unwrap();
    d.store.clear_history();
    d
}

fn render(p: &Painter, n: &Node<Card>, r: Rect, z: f32) {
    let c = n.data.accent;
    let area = |x, y, w, h| Rect::from_min_size(r.min + vec2(x, y) * z, vec2(w, h) * z);
    match n.kind.as_str() {
        "chapter" => {
            surface(p, r, z, c, true);
            badge(p, area(12., 10., 86., 22.), z, "Summary", c);
            line(
                p,
                area(12., 38., 238., 24.),
                "Chapter 4: Memory",
                20. * z,
                INK,
            );
            line(
                p,
                area(12., 61., 238., 24.),
                "Architecture & Systems",
                20. * z,
                INK,
            );
            line(
                p,
                area(10., 92., 264., 20.),
                "• Compare stores and their limits",
                15. * z,
                SLATE,
            );
            line(
                p,
                area(10., 115., 264., 20.),
                "• Explain when retrieval fails",
                15. * z,
                SLATE,
            );
        }
        "claim" | "theme" => {
            if n.kind == "claim" {
                p.line_segment([r.left_bottom(), r.right_bottom()], Stroke::new(1.6 * z, c));
            } else {
                p.rect_filled(r, (12. * z) as u8, tint(c, 0.2));
            }
            let mut text = r.shrink2(vec2(7. * z, 0.));
            text.max.x -= 24. * z;
            line(p, text, n.data.title, 17. * z, INK);
        }
        _ => {
            surface(p, r, z, c, false);
            line(p, area(10., 9., 310., 22.), n.data.title, 16. * z, INK);
            line(p, area(10., 33., 310., 20.), n.data.detail, 14. * z, SLATE);
            if n.data.title == REPORT {
                for (i, letter) in "KZRTNQSPVHXG".chars().enumerate() {
                    let cell = area(
                        109. + (i % 4) as f32 * 28.,
                        55. + (i / 4) as f32 * 19.,
                        26.,
                        17.,
                    );
                    p.rect_filled(cell, 2, tint(c, 0.11));
                    line(p, cell, &letter.to_string(), 14. * z, INK);
                }
            }
            for (i, tag) in n.data.tags.iter().enumerate() {
                badge(
                    p,
                    area(64. + i as f32 * 104., r.height() / z - 30., 98., 21.),
                    z,
                    tag,
                    c,
                );
            }
        }
    }
}

pub(super) fn fold_button(ui: &mut Ui, nc: &mut NodeRenderContext<'_>, rect: Rect) -> bool {
    let z = nc.zoom;
    let hit = Rect::from_center_size(
        rect.right_center() - vec2(16. * z, 0.),
        Vec2::splat(26. * z),
    );
    let response = ui.interact(hit, ui.scope_id().with("fold"), Sense::click());
    nc.nodrag_response(&response);
    ui.painter().circle(
        hit.center(),
        10. * z,
        if response.hovered() {
            tint(BLUE, 0.2)
        } else {
            WHITE
        },
        Stroke::new(1., SLATE),
    );
    line(
        ui.painter(),
        hit,
        if nc.item.collapsed { "+" } else { "−" },
        17. * z,
        INK,
    );
    response.clicked()
}

pub(super) struct Review {
    pub open: bool,
    restore: Option<RevealRestore>,
}

impl Default for Review {
    fn default() -> Self {
        Self {
            open: true,
            restore: None,
        }
    }
}

impl Review {
    pub(super) fn fold(&mut self, d: &mut Diagram, node: NodeId) {
        // A reveal can temporarily override a persisted fold. Clicking minus in
        // that state simply ends the override, leaving the document folded.
        if d.canvas.engine.set_view_collapsed(&d.store, node, None) {
            return;
        }
        let mut policy = MindmapPolicy::default();
        policy.default_layout = BranchLayoutMode::Right;
        policy.spacing.nodesep = 18.;
        policy.spacing.ranksep = 56.;
        if let Ok(plan) = plan_mindmap_command(
            &d.store,
            &policy,
            &LayoutGeometry::default(),
            &mut LayoutScratch::default(),
            &MindmapCommand::ToggleFold { node },
        ) {
            // Leave room for a temporary outline reveal without shifting or
            // overlapping neighboring branches. Only persist the fold itself.
            let folds: Vec<_> = plan
                .changes
                .into_iter()
                .filter(|change| matches!(change, jellyflow::GraphChange::SetCollapsed { .. }))
                .collect();
            d.store.apply_changes(&folds).unwrap();
        }
    }

    pub(super) fn reveal(&mut self, d: &mut Diagram, id: NodeId) {
        if let Some(plan) = d
            .canvas
            .reveal_node(&d.store, id, RevealOptions::default(), None)
        {
            if let Some(previous) = &mut self.restore {
                previous.unfolded_ancestors.extend(plan.unfolded_ancestors);
            } else {
                self.restore = Some(plan.restore);
            }
            d.canvas.select_node(&d.store, Some(id));
        }
    }

    pub(super) fn show(&mut self, ui: &mut Ui, d: &mut Diagram) {
        if ui.input(|i| i.key_pressed(egui::Key::Escape))
            && let Some(restore) = self.restore.take()
        {
            d.canvas.restore_reveal(&d.store, &restore, None);
        }
        if !self.open || ui.available_width() < 550. {
            return;
        }
        egui::Panel::right("chapter-review")
            .default_size(200.)
            .resizable(false)
            .show(ui, |ui| {
                ui.add_space(10.);
                ui.heading("Outline & Review");
                ui.small("Select a topic · Esc to return");
                ui.separator();
                egui::ScrollArea::vertical().show(ui, |ui| {
                    let mut clicked = None;
                    let mut rows: Vec<_> = d.store.graph().nodes.values().collect();
                    rows.sort_by_key(|n| n.sibling_order);
                    for theme in rows.iter().filter(|n| n.kind == "theme") {
                        ui.add_space(9.);
                        if ui
                            .selectable_label(
                                false,
                                RichText::new(theme.data.title)
                                    .color(theme.data.accent)
                                    .strong(),
                            )
                            .clicked()
                        {
                            clicked = Some(theme.id);
                        }
                        for claim in rows.iter().filter(|n| n.branch_parent == Some(theme.id)) {
                            for excerpt in rows.iter().filter(|n| n.branch_parent == Some(claim.id))
                            {
                                let selected = d
                                    .canvas
                                    .engine
                                    .view()
                                    .selection()
                                    .nodes
                                    .contains(&excerpt.id);
                                if ui.selectable_label(selected, excerpt.data.title).clicked() {
                                    clicked = Some(excerpt.id);
                                }
                            }
                        }
                    }
                    if let Some(id) = clicked {
                        self.reveal(d, id);
                    }
                });
            });
    }
}
