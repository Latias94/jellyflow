//! A variable-height extraction tree. Only branch_parent defines the teaching order.
use super::*;
use gpui_kit::Focusable as _;
use gpui_kit::base::input::{InputEvent, Textarea, TextareaState};
use jellyflow::{
    BranchAttachment, BranchLayoutMode, EditReconcile, EditSession, GraphSource,
    StructuralConnectorMode,
};
use jellyflow_layout::{LayoutAlgorithm, LayoutScratch, TreeMode, TreeOptions};
use jellyflow_mindmap::{MindmapPolicy, sync_fold_compaction_with_options, toggle_fold_compacted};

pub(super) fn profile() -> CanvasProfile {
    let mut p = CanvasProfile::mindmap();
    p.drop.orientation = BranchLayoutMode::Right;
    p.scene.include_unmeasured_offscreen = true;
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
    let chapter = Card::new(
        "Chapter 4: Memory Architecture & Systems",
        "Chapter Goals\n• Trace a signal into memory.\n• Compare storage limits.\n• Explain retrieval failure.",
        BLUE,
    ).tags(&["Summary"]).face(Face::Chapter);
    let root = graph.add_node(chapter.at(rect(0., 0., 252., 222.)));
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
            "• A tone cues a row after the flash.\n• Delays erase the iconic trace.",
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
        let claim = graph.add_node(
            Card::new(claim, "", color)
                .face(Face::Claim)
                .at(rect(0., 0., 246., 46.))
                .with_branch_parent(parent, i as i64),
        );
        let detail = Card::new(title, body, color).tags(tags);
        let detail = if i == 0 {
            Node::new(
                "excerpt",
                CanvasPoint::default(),
                detail.face(Face::Letters),
            )
            .with_fixed_width(340.)
        } else {
            detail.at(rect(0., 0., 310., 122.))
        };
        graph.add_node(detail.with_branch_parent(claim, 0));
    }
    let options = TreeOptions::new(TreeMode::Right).with_gaps(16., 64.);
    let graph = match layout(&graph, &LayoutRequest::new(LayoutAlgorithm::Tree(options))) {
        Ok(result) => apply_layout(graph, result, false),
        Err(error) => {
            eprintln!("Could not lay out the extraction tree: {error}");
            graph
        }
    };
    Scene::new(
        graph,
        "F2   Edit p. 108    ·    + / −   Fold branch    ·    Esc   Return",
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
                    .w(px(23. * z))
                    .rounded(px(3. * z))
                    .text_center()
                    .text_size(px(12. * z))
                    .line_height(px(17. * z))
                    .bg(tint(BLUE, 20))
                    .child(c.to_string())
            }))
        }))
}
pub(super) struct Editor<T = Entity<TextareaState>> {
    pub input: T,
    session: EditSession<String>,
}

impl<T> Editor<T> {
    fn new(store: &Store, node: NodeId, input: T) -> Self {
        Self {
            input,
            session: EditSession::new_active(
                store.document_key(),
                node,
                store.graph().nodes[&node].data.body.clone(),
            ),
        }
    }

    fn reconcile(&mut self, store: &Store) -> EditReconcile {
        let body = store
            .graph()
            .nodes
            .get(&self.session.target())
            .map(|n| &n.data.body);
        self.session.reconcile(store.document_key(), body)
    }

    fn save(&mut self, store: &mut Store, value: String, overwrite: bool) -> bool {
        *self.session.draft_mut() = value;
        let confirmed = overwrite
            && self.session.conflict()
                == store
                    .graph()
                    .nodes
                    .get(&self.session.target())
                    .map(|n| &n.data.body);
        match self.reconcile(store) {
            EditReconcile::Clean => return true,
            EditReconcile::Dirty => {}
            EditReconcile::Conflicted if confirmed => {}
            _ => return false,
        }
        let id = self.session.target();
        let value = self.session.draft();
        store.graph().nodes[&id].data.body == *value
            || store
                .update_node_data(id, |card| card.body.clone_from(value))
                .is_ok()
    }
}

pub(super) fn edit_target(
    graph: &Document,
    selection: &jellyflow::Selection,
    review: Option<NodeId>,
    report: Option<NodeId>,
) -> Option<NodeId> {
    selection
        .nodes
        .iter()
        .copied()
        .chain(review)
        .chain(report)
        .find(|id| {
            graph
                .nodes
                .get(id)
                .is_some_and(|n| n.data.face == Face::Letters)
        })
}

fn discard_missing<T>(editor: &mut Option<Editor<T>>, store: &Store) -> bool {
    editor
        .take_if(|e| {
            matches!(
                e.reconcile(store),
                EditReconcile::Missing | EditReconcile::WrongDocument
            ) && !e.session.is_dirty()
        })
        .is_some()
}

pub(super) fn reconcile_editor(
    this: &mut Research,
    window: &mut Window,
    cx: &mut Context<Research>,
) {
    let Some(editor) = &mut this.editor else {
        return;
    };
    *editor.session.draft_mut() = editor.input.read(cx).value().to_string();
    if discard_missing(&mut this.editor, this.store.read(cx)) {
        window.focus(&this.canvas.read(cx).focus_handle(cx), cx);
    } else if let Some(editor) = &this.editor
        && editor.input.read(cx).value().as_ref() != editor.session.draft()
    {
        editor.input.update(cx, |input, cx| {
            input.set_value(editor.session.draft().clone(), window, cx)
        });
    }
    cx.notify();
}

pub(super) fn edit(
    this: &mut Research,
    id: NodeId,
    window: &mut Window,
    cx: &mut Context<Research>,
) -> bool {
    let Some(card) = this.store.read(cx).graph().nodes.get(&id) else {
        return false;
    };
    if card.data.face != Face::Letters {
        return false;
    }
    let value = card.data.body.clone();
    if let Some(editor) = &this.editor {
        if editor.session.target() == id {
            editor.input.update(cx, |input, cx| input.focus(window, cx));
            return true;
        }
        if editor.input.read(cx).is_composing() {
            return false;
        }
        this.suspend_draft(cx);
        if this
            .editor
            .as_ref()
            .is_some_and(|editor| editor.session.is_dirty())
        {
            cx.notify();
            return false;
        }
    }
    if !this.canvas.read(cx).visible_node_ids().contains(&id) {
        this.reveal(id, cx);
    }
    this.review = Some(id);
    let input = cx.new(|cx| TextareaState::new(window, cx).auto_grow(4, 8));
    cx.subscribe(&input, |this, input, event: &InputEvent, cx| {
        if let Some(editor) = &mut this.editor
            && editor.input == input
        {
            match event {
                InputEvent::Blur => this.suspend_draft(cx),
                InputEvent::Focus => editor.session.promote_active(),
                _ => {}
            }
        }
    })
    .detach();
    input.update(cx, |input, cx| {
        input.set_value(value, window, cx);
        input.focus(window, cx);
    });
    // This is a sidebar draft. Registering it as an inline canvas editor would
    // intercept Escape and Undo even after focus returns to the canvas.
    this.editor = Some(Editor::new(this.store.read(cx), id, input));
    cx.notify();
    true
}
impl Research {
    pub(crate) fn suspend_draft(&mut self, cx: &mut Context<Self>) {
        self.cancel_peek(cx);
        if let Some(editor) = &mut self.editor {
            *editor.session.draft_mut() = editor.input.read(cx).value().to_string();
            editor.session.suspend();
        }
    }
}

pub(super) fn escape(this: &mut Research, window: &mut Window, cx: &mut Context<Research>) {
    this.suspend_draft(cx);
    if this.editor.as_ref().is_some_and(|e| e.session.is_dirty()) {
        window.focus(&this.canvas.read(cx).focus_handle(cx), cx);
    } else {
        close(this, window, cx);
    }
}

fn close(this: &mut Research, window: &mut Window, cx: &mut Context<Research>) {
    this.editor = None;
    window.focus(&this.canvas.read(cx).focus_handle(cx), cx);
    cx.notify();
}
pub(super) fn save_draft(
    this: &mut Research,
    overwrite: bool,
    window: &mut Window,
    cx: &mut Context<Research>,
) {
    let Some(editor) = &mut this.editor else {
        return;
    };
    if editor.input.read(cx).is_composing() {
        return;
    }
    let value = editor.input.read(cx).value().to_string();
    if this.store.update(cx, |store, cx| {
        let saved = editor.save(store, value, overwrite);
        if saved {
            cx.notify();
        }
        saved
    }) {
        close(this, window, cx);
    } else {
        cx.notify();
    }
}

#[test]
fn dirty_excerpt_survives_undo_and_can_be_saved_after_redo() {
    let mut store = Store::new(build().graph);
    let original = store
        .graph()
        .nodes
        .values()
        .find(|n| n.data.face == Face::Letters)
        .unwrap()
        .id;
    let (copies, _) = store
        .duplicate_nodes([original], CanvasPoint::new(10., 10.))
        .unwrap();
    let node = copies[0];
    let mut editor = Some(Editor::new(&store, node, ()));
    *editor.as_mut().unwrap().session.draft_mut() = "Unsaved".into();
    assert!(store.undo());
    assert!(!discard_missing(&mut editor, &store));
    let mut editor = editor.unwrap();
    assert!(!editor.save(&mut store, "Unsaved".into(), true));
    assert_eq!(editor.session.draft(), "Unsaved");
    assert!(store.redo());
    assert!(editor.save(&mut store, editor.session.draft().clone(), false));
    assert_eq!(store.graph().nodes[&node].data.body, "Unsaved");
}

#[gpui_kit::test]
fn excerpt_shortcuts_defer_to_composition_and_escape_suspends_dirty_text(
    cx: &mut gpui_kit::TestAppContext,
) {
    use gpui_kit::{EntityInputHandler as _, Keystroke};
    cx.update(gpui_kit::init);
    cx.add_empty_window().update(|window, cx| {
        let view = cx.new(|cx| Research::new(ExtractionTree, window, cx));
        view.update(cx, |view, cx| {
            edit(view, view.report.unwrap(), window, cx);
            let input = view.editor.as_ref().unwrap().input.clone();
            input.update(cx, |input, cx| {
                input.replace_and_mark_text_in_range(None, "字", None, window, cx)
            });
            for key in ["ctrl-f", "ctrl-enter", "enter", "escape", "ctrl-z"] {
                assert!(!view.shortcut(&Keystroke::parse(key).unwrap(), window, cx));
                assert!(input.read(cx).focus_handle(cx).is_focused(window));
            }
            input.update(cx, |input, cx| input.unmark_text(window, cx));
            assert!(view.shortcut(&Keystroke::parse("escape").unwrap(), window, cx));
            let session = &view.editor.as_ref().unwrap().session;
            assert_eq!(session.phase(), jellyflow::EditPhase::Suspended);
            assert!(session.draft().contains('字'));
            let original = session.target();
            let other = view.store.update(cx, |store, _| {
                store
                    .duplicate_nodes([original], CanvasPoint::new(50., 50.))
                    .unwrap()
                    .0[0]
            });
            view.canvas
                .update(cx, |canvas, cx| canvas.select_node(Some(other), cx));
            assert!(!view.shortcut(&Keystroke::parse("f2").unwrap(), window, cx));
            assert_eq!(view.editor.as_ref().unwrap().session.target(), original);
            assert!(edit(view, original, window, cx));
            assert!(input.read(cx).focus_handle(cx).is_focused(window));
            close(view, window, cx);
            assert!(edit(view, other, window, cx));
            assert_eq!(view.editor.as_ref().unwrap().session.target(), other);
        });
    });
}

#[test]
fn draft_detects_undo_redo_and_document_replacement() {
    let mut store = Store::new(build().graph);
    let id = store
        .graph()
        .nodes
        .values()
        .find(|n| n.data.face == Face::Letters)
        .unwrap()
        .id;
    store
        .update_node_data(id, |c| c.body = "changed".into())
        .unwrap();
    let mut draft = Editor::new(&store, id, "draft");
    assert!(store.undo());
    let mut undone = Editor::new(&store, id, "another draft");
    assert!(!draft.save(&mut store, draft.input.into(), false));
    assert!(store.redo());
    assert!(!undone.save(&mut store, undone.input.into(), false));
    assert_eq!(store.graph().nodes[&id].data.body, "changed");
    let mut other = Store::new(store.graph().clone());
    assert!(!draft.save(&mut other, draft.input.into(), true));
    assert!(undone.save(&mut store, undone.input.into(), true));
    assert_eq!(store.graph().nodes[&id].data.body, undone.input);
}

#[test]
fn f2_targets_selected_duplicate_and_undo_discards_its_editor() {
    let mut store = Store::new(build().graph);
    let original = store
        .graph()
        .nodes
        .values()
        .find(|n| n.data.face == Face::Letters)
        .unwrap()
        .id;
    let (copies, _) = store
        .duplicate_nodes([original], CanvasPoint::new(10., 10.))
        .unwrap();
    let node = copies[0];
    let mut selection = jellyflow::Selection::default();
    selection.nodes.insert(node);
    assert_eq!(
        edit_target(store.graph(), &selection, Some(original), Some(original)),
        Some(node)
    );
    assert_eq!(
        edit_target(
            store.graph(),
            &Default::default(),
            Some(node),
            Some(original)
        ),
        Some(node)
    );
    assert_eq!(
        edit_target(store.graph(), &Default::default(), None, Some(original)),
        Some(original)
    );
    let mut late = Editor::new(&store, node, "late save");
    let mut editor = Some(Editor::new(&store, node, "draft"));
    assert!(!discard_missing(&mut editor, &store));
    assert!(store.undo());
    assert!(discard_missing(&mut editor, &store));
    assert!(editor.is_none());
    assert!(!late.save(&mut store, late.input.into(), true));
    assert!(store.can_redo());
}

pub(super) fn policy() -> MindmapPolicy {
    let mut policy = MindmapPolicy::default().with_layout(jellyflow_mindmap::MindmapLayout::Right);
    policy.spacing.nodesep = 16.;
    policy.spacing.ranksep = 64.;
    policy
}

pub(super) const fn compaction(animate: bool) -> CompactionOptions {
    CompactionOptions::new(animate).with_preserve_measured_roots(true)
}

pub(super) fn toggle_fold(this: &Research, node: NodeId, cx: &mut Context<Research>) {
    let changed = this.canvas.update(cx, |canvas, cx| {
        canvas.sync_now(cx);
        let mut engine = canvas.engine_mut();
        engine.set_reduce_motion(cx.reduce_motion());
        let changed = toggle_fold_compacted(
            this.store.read(cx),
            &mut engine,
            &policy(),
            &mut LayoutScratch::default(),
            node,
            compaction(true),
        )
        .unwrap_or(false);
        if changed {
            cx.notify();
        }
        changed
    });
    if changed {
        cx.notify();
    }
}

pub(super) fn reflow(this: &Research, cx: &mut Context<Research>) {
    this.canvas.update(cx, |canvas, cx| {
        let store = this.store.read(cx);
        let mut engine = canvas.engine_mut();
        engine.set_reduce_motion(cx.reduce_motion());
        if sync_fold_compaction_with_options(
            store,
            &mut engine,
            &policy(),
            &mut LayoutScratch::default(),
            compaction(true),
        )
        .unwrap_or(false)
        {
            cx.notify();
        }
    });
}
pub(super) fn measured(this: &mut Research, window: &mut Window, cx: &mut Context<Research>) {
    let sizes = this.canvas.read(cx).engine().view().measured_node_sizes();
    if sizes != this.sizes {
        let first = this.sizes.is_empty();
        this.sizes = sizes;
        reflow(this, cx);
        if first {
            this.fit(window, cx);
        }
    }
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
        .peek
        .or(this.review)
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
                        .on_hover(cx.listener(move |this,hovered:&bool,_,cx|this.hover_review(id,*hovered,cx)))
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
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.reveal(id, cx)),
                        )
                })),
        )
        .child(heading("ACTIVE REVIEW"))
        .when_some(this.editor.as_ref(), |d, editor| {
            let missing = editor.session.document() != this.store.read(cx).document_key()
                || !graph.nodes.contains_key(&editor.session.target());
            let conflict = editor.session.conflict().is_some();
            let save = button(if conflict { "Overwrite" } else { "Save" }, true)
                .on_click(cx.listener(move |this, _, w, cx| save_draft(this, conflict, w, cx)));
            let cancel = button("Discard", false)
                .on_click(cx.listener(|this, _, w, cx| close(this, w, cx)));
            d.when(editor.session.is_dirty() && !missing && !conflict, |d| {
                let title=graph.nodes[&editor.session.target()].data.title;
                d.child(div().text_size(px(12.)).text_color(rgb(ROSE))
                    .child(format!("Draft for {title} · Resume here, save or discard before switching.")))
            })
                .child(Textarea::new(&editor.input))
                .when(missing || conflict, |d| {
                    d.child(
                        div().text_size(px(12.)).text_color(rgb(ROSE))
                            .child(if missing {
                                "Excerpt unavailable. Copy your draft or undo the removal."
                            } else {
                                "The excerpt changed. Overwrite it with your draft or discard to keep the current text."
                            }),
                    )
                })
                .child(div().flex().gap(px(6.)).when(!missing, |d| d.child(save)).child(cancel))
        })
        .when_some(review.filter(|_| this.editor.is_none()), |d, n| {
            d.when(n.data.face == Face::Letters, |d| {
                let id = n.id;
                d.child(
                    button("Edit excerpt", true)
                        .on_click(cx.listener(move |this, _, w, cx| {edit(this, id, w, cx);})),
                )
            })
            .child(
                div()
                    .id("active-review")
                    .max_h(px(160.))
                    .overflow_y_scroll()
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
                                "Which experiment supports this idea?".to_owned()
                            } else {
                                n.data.body.clone()
                            }),
                    ),
            )
        })
}

#[gpui_kit::test]
fn review_hover_returns_without_losing_the_last_committed_review(
    cx: &mut gpui_kit::TestAppContext,
) {
    cx.update(gpui_kit::init);
    cx.add_empty_window().update(|window, cx| {
        let view = cx.new(|cx| Research::new(ExtractionTree, window, cx));
        view.update(cx, |view, cx| {
            let id = view.report.unwrap();
            let before = view.canvas.update(cx, |canvas, cx| {
                let store = view.store.read(cx);
                let mut engine = canvas.engine_mut();
                let mount = engine.begin_frame(store, ViewSize::new(560., 400.));
                engine.finish_frame(store, mount, []);
                engine.viewport()
            });
            for commit in [false, true] {
                view.hover_review(id, true, cx);
                assert!(view.canvas.read(cx).is_peek_reveal_active());
                if commit {
                    view.reveal(id, cx);
                    assert_eq!(view.review, Some(id));
                    assert!(view.shortcut(
                        &gpui_kit::Keystroke::parse("escape").unwrap(),
                        window,
                        cx
                    ));
                } else {
                    view.hover_review(id, false, cx);
                }
                assert_eq!(view.review, None);
                assert!(view.returns.is_empty());
                assert_eq!(view.canvas.read(cx).viewport(), before);
            }
        });
    });
}
