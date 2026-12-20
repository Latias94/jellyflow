//! A variable-height extraction tree. Only branch_parent defines the teaching order.
use super::*;
use jellyflow::{
    BranchAttachment, BranchConnectorStyle, BranchLayoutMode, StructuralConnectorMode,
};
use jellyflow_layout::{LayoutAlgorithm, LayoutGeometry, LayoutScratch, TreeMode, TreeOptions};
use jellyflow_mindmap::{MindmapCommand, MindmapPolicy, apply_mindmap_command};

pub(super) fn profile() -> CanvasProfile {
    let mut p = CanvasProfile::mindmap();
    p.drop.orientation = BranchLayoutMode::Right;
    p.scene.structural_connectors = StructuralConnectorMode::derived_with_attachment(
        EdgeRoute::MindmapBranch {
            curvature: 0.45,
            underline: false,
        },
        BranchAttachment::SideCenter,
    );
    p
}
pub(super) fn build() -> Scene {
    let mut graph = Document::new();
    let root=graph.add_node(Card::new("Chapter 4: Memory Architecture & Systems","Trace how a fleeting signal becomes a memory. Compare storage limits and explain retrieval failure.",BLUE).tags(&["Summary"]).face(Face::Chapter).at(rect(0.,0.,252.,222.)));
    let topics = [
        ("1. Sensory Memory", BLUE),
        ("2. Working Memory", TEAL),
        ("3. Long-Term Memory", PURPLE),
        ("4. Retrieval & Forgetting", ROSE),
    ]
    .map(|(name, color)| Card::new(name, "", color).face(Face::Topic));
    let topics: Vec<_> = topics
        .into_iter()
        .enumerate()
        .map(|(i, topic)| {
            graph.add_node(
                topic
                    .at(rect(0., 0., 232., 48.))
                    .with_branch_parent(root, i as i64),
            )
        })
        .collect();
    for (i, (parent, claim, title, body, tags)) in [
        (
            0,
            "Iconic traces fade rapidly",
            "p. 108: Sperling's Partial Report Paradigm",
            "A tone cues one row after the display disappears.",
            &["Experiment", "Iconic trace"][..],
        ),
        (
            1,
            "The phonological loop",
            "p. 115: Articulatory Suppression Effect",
            "Repeating a sound blocks verbal rehearsal.",
            &["Experiment", "Rehearsal"],
        ),
        (
            1,
            "Grouping expands recall",
            "p. 118: Chunking Capacity",
            "Familiar units compress several items into one.",
            &["Definition", "Core Model"],
        ),
        (
            2,
            "Concepts form associations",
            "p. 128: Semantic Memory Network",
            "Activation spreads across related concepts.",
            &["Core Model", "Semantic"],
        ),
        (
            2,
            "Consolidation takes time",
            "p. 132: Hippocampal Consolidation",
            "New associations stabilize across sleep and recall.",
            &["Definition", "Systems"],
        ),
        (
            3,
            "Recall depends on context",
            "p. 139: Encoding Specificity",
            "Matching retrieval cues restore access to stored traces.",
            &["Experiment", "Retrieval"],
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let parent = topics[parent];
        let color = graph.nodes[&parent].data.color;
        let connector = |attachment| BranchConnectorStyle::new().with_attachment(attachment);
        let claim = graph.add_node(
            Card::new(claim, "", color)
                .face(Face::Claim)
                .at(rect(0., 0., 246., 46.))
                .with_branch_parent(parent, i as i64)
                .with_branch_connector(connector(BranchAttachment::bottom_underline(2))),
        );
        let (face, h) = if i == 0 {
            (Face::Letters, 186.)
        } else {
            (Face::Card, 122.)
        };
        graph.add_node(
            Card::new(title, body, color)
                .face(face)
                .tags(tags)
                .at(rect(0., 0., 310., h))
                .with_branch_parent(claim, 0)
                .with_branch_connector(connector(BranchAttachment::SideCenter)),
        );
    }
    let options = TreeOptions::new(TreeMode::Right).with_gaps(16., 64.);
    Scene::new(
        solve(
            graph,
            LayoutRequest::new(LayoutAlgorithm::Tree(options)),
            false,
        ),
        "Select a claim to review it   ·   + / −   Fold branch   ·   Esc   Return to previous view",
    )
}

pub(super) fn letter_grid(z: f32) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(2. * z))
        .children(["QTRM", "BKPS", "HFZX"].map(|row| {
            div().flex().gap(px(3. * z)).children(row.chars().map(|c| {
                div()
                    .w(px(28. * z))
                    .rounded(px(3. * z))
                    .text_center()
                    .text_size(px(12. * z))
                    .line_height(px(17. * z))
                    .bg(tint(BLUE, 20))
                    .child(c.to_string())
            }))
        }))
}
pub(super) fn toggle(this: &mut Research, id: NodeId, _: &mut Window, cx: &mut Context<Research>) {
    // A reveal may temporarily override a stored fold. An explicit toggle first
    // returns that branch to its document state without adding a redundant undo.
    let overridden = this.canvas.update(cx, |canvas, cx| {
        let changed = canvas
            .engine_mut()
            .set_view_collapsed(this.store.read(cx), id, None);
        if changed {
            cx.notify();
        }
        changed
    });
    if overridden {
        cx.notify();
        return;
    }
    let mut policy = MindmapPolicy::default();
    policy.default_layout = BranchLayoutMode::Right;
    policy.spacing.nodesep = 16.;
    policy.spacing.ranksep = 64.;
    this.store.update(cx, |store, cx| {
        if let Ok(jellyflow::ApplyOutcome::Applied(_)) = apply_mindmap_command(
            store,
            &policy,
            &LayoutGeometry::default(),
            &mut LayoutScratch::default(),
            &MindmapCommand::ToggleFold { node: id },
            |_| unreachable!(),
        ) {
            cx.notify();
        }
    });
    this.canvas.update(cx, |c, cx| c.sync_now(cx));
    cx.notify();
}
pub(super) fn outline(this: &Research, cx: &mut Context<Research>) -> Div {
    let graph = this.store.read(cx).graph();
    fn visit(g: &Document, parent: Option<NodeId>, depth: usize, rows: &mut Vec<(NodeId, usize)>) {
        let mut nodes: Vec<_> = g
            .nodes
            .values()
            .filter(|n| n.branch_parent == parent)
            .collect();
        nodes.sort_by_key(|n| n.sibling_order);
        for n in nodes {
            rows.push((n.id, depth));
            visit(g, Some(n.id), depth + 1, rows);
        }
    }
    let mut rows = vec![];
    visit(graph, None, 0, &mut rows);
    let review = this
        .review
        .and_then(|id| graph.nodes.get(&id))
        .or_else(|| graph.nodes.get(&rows.first()?.0));
    let heading = |text: &'static str| {
        div()
            .text_size(px(11.))
            .font_weight(FontWeight::BOLD)
            .text_color(rgb(MUTED))
            .child(text)
    };
    div()
        .w(px(252.))
        .h_full()
        .flex_none()
        .flex()
        .flex_col()
        .p(px(14.))
        .gap(px(12.))
        .border_l_1()
        .border_color(tint(INK, 25))
        .child(heading("HIERARCHY OUTLINE"))
        .child(
            div()
                .id("chapter-outline")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .children(rows.into_iter().enumerate().map(|(i, (id, depth))| {
                    let card = &graph.nodes[&id].data;
                    div()
                        .id(("topic", i))
                        .pl(px(5. + depth as f32 * 9.))
                        .py(px(6.))
                        .pr(px(4.))
                        .rounded_md()
                        .text_size(px(12.))
                        .line_height(px(16.))
                        .text_color(rgb(if depth <= 1 { card.color } else { INK }))
                        .when(depth <= 1, |d| d.font_weight(FontWeight::SEMIBOLD))
                        .when(Some(id) == this.review, |d| d.bg(tint(card.color, 24)))
                        .cursor_pointer()
                        .hover(|s| s.bg(tint(BLUE, 15)))
                        .child(card.title)
                        .on_click(cx.listener(move |this, _, _, cx| this.reveal(id, cx)))
                })),
        )
        .child(heading("ACTIVE REVIEW"))
        .when_some(review, |d, n| {
            d.child(
                div()
                    .p(px(12.))
                    .rounded_lg()
                    .bg(tint(n.data.color, 15))
                    .text_size(px(13.))
                    .text_color(rgb(INK))
                    .child(n.data.title)
                    .child(
                        div()
                            .mt(px(6.))
                            .text_size(px(12.))
                            .text_color(rgb(MUTED))
                            .child(if n.data.body.is_empty() {
                                "Which experiment supports this idea?"
                            } else {
                                n.data.body
                            }),
                    ),
            )
        })
}
