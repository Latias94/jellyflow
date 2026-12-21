use super::*;
use jellyflow_mindmap::{
    CompactionOptions, begin_peek_reveal_compacted, end_peek_reveal_compacted,
};

impl StudyScene {
    pub(super) fn refresh_emphasis(&mut self) {
        let document = self.store.document_key();
        let rev = self.store.revisions();
        if self.filter_key.as_ref().is_some_and(|k| {
            k.query == self.search_query
                && k.tag == self.active_tag
                && k.document == document
                && k.topology == rev.topology
                && k.content == rev.content
        }) {
            return;
        }
        self.cancel_peek();
        self.matches.clear();
        self.filter_key = Some(FilterKey {
            query: self.search_query.clone(),
            tag: self.active_tag.clone(),
            document,
            topology: rev.topology,
            content: rev.content,
        });
        let q = self.search_query.trim().to_ascii_lowercase();
        if q.is_empty() && self.active_tag.is_none() {
            self.canvas.set_emphasis_mode(EmphasisMode::None);
            return;
        }
        let mut matched = BTreeSet::new();
        for (&id, node) in &self.store.graph().nodes {
            let tag_ok = self
                .active_tag
                .as_ref()
                .is_none_or(|t| node.data.tags.iter().any(|nt| nt == t));
            let text_ok = q.is_empty()
                || node.data.title.to_ascii_lowercase().contains(&q)
                || node.data.excerpt.to_ascii_lowercase().contains(&q)
                || node
                    .data
                    .tags
                    .iter()
                    .any(|t| t.to_ascii_lowercase().contains(&q));
            if tag_ok && text_ok {
                matched.insert(id);
            }
        }
        self.matches.extend(matched.iter().copied());
        self.matches
            .sort_by_key(|id| self.store.graph().nodes[id].sibling_order);
        self.canvas
            .set_emphasis_mode(EmphasisMode::custom_nodes(matched));
    }

    pub(super) fn reveal_node(&mut self, node: NodeId, editing: bool) {
        if !self.topics && !editing {
            self.canvas.engine.sync(&self.store);
            // Arrow navigation returns to the prior card. A camera-only reveal
            // with no selection leaves subsequent selections alone.
            let restore_selection = !self.canvas.engine.view().selection().nodes.is_empty();
            let policy = self.policy();
            match reveal_node_compacted(
                &self.store,
                &mut self.canvas.engine,
                &policy,
                &mut self.layout_scratch,
                node,
                RevealOptions::default().with_restore_selection(restore_selection),
                Some(ViewportTransition::FAST),
            ) {
                Ok(Some((plan, _)))
                    if plan.moved
                        || !plan.unfolded_ancestors.is_empty()
                        || plan.exit_focus_root =>
                {
                    self.reveal_return.push_merged(plan.restore);
                }
                Err(error) => self.status = error.to_string(),
                _ => {}
            }
            return;
        }
        let engine = &self.canvas.engine;
        let Some(rect) = engine.view().node_rect(&self.store, node) else {
            return;
        };
        let viewport = engine.viewport();
        let visible = engine
            .safe_viewport_rect(self.viewport_size)
            .to_canvas_rect(viewport)
            .is_some_and(|bounds| bounds.contains_rect(rect));
        let zoom_in = editing && self.lod() != NodeLod::Full;
        if (!visible || zoom_in)
            && let Some(center) = rect.center()
        {
            let zoom = if zoom_in { 1.0 } else { viewport.zoom };
            self.canvas
                .center_on(center, zoom, Some(ViewportTransition::FAST));
        }
    }

    pub(super) fn cancel_peek(&mut self) {
        if self.peek.is_none() {
            return;
        }
        let transition = Some(ViewportTransition::FAST);
        if self.layout_mode == StudyLayoutMode::Shoal {
            self.canvas.end_peek_reveal(&self.store, transition);
            self.peek = None;
            return;
        }
        let policy = self.policy();
        self.canvas
            .engine
            .set_reduce_motion(self.canvas.reduce_motion);
        match end_peek_reveal_compacted(
            &self.store,
            &mut self.canvas.engine,
            &policy,
            &mut self.layout_scratch,
            CompactionOptions::new(!self.canvas.reduce_motion),
            transition,
        ) {
            Ok(_) => self.peek = None,
            Err(error) => self.status = error.to_string(),
        }
    }
    pub(super) fn preview_result(&mut self, id: NodeId) {
        if self.peek == Some(id) {
            return;
        }
        let target = jellyflow::RevealTarget::Node(id);
        let reveal = RevealOptions::default().with_restore_selection(true);
        let transition = Some(ViewportTransition::FAST);
        let previewed = if self.layout_mode == StudyLayoutMode::Shoal {
            self.canvas
                .begin_peek_reveal(&self.store, target, reveal, transition)
                .is_some()
        } else {
            let policy = self.policy();
            self.canvas
                .engine
                .set_reduce_motion(self.canvas.reduce_motion);
            match begin_peek_reveal_compacted(
                &self.store,
                &mut self.canvas.engine,
                &policy,
                &mut self.layout_scratch,
                target,
                reveal,
                CompactionOptions::new(!self.canvas.reduce_motion),
                transition,
            ) {
                Ok(plan) => plan.is_some(),
                Err(error) => {
                    self.status = error.to_string();
                    return;
                }
            }
        };
        if previewed {
            self.canvas.select_node(&self.store, Some(id));
            self.peek = Some(id);
        }
    }
    pub(super) fn accept_peek(&mut self) {
        if let Some(restore) = self.canvas.commit_peek_reveal() {
            self.reveal_return.push_merged(restore);
        }
        self.peek = None;
    }
    pub(crate) fn search_box(&mut self, ui: &mut Ui) {
        let resp = ui.add(
            TextEdit::singleline(&mut self.search_query)
                .desired_width(130.0)
                .hint_text(if self.topics {
                    "Search topics…"
                } else {
                    "Filter cards…"
                }),
        );
        let blocked = jellyflow_egui::ime_state(ui.ctx()).blocked;
        if !blocked && ui.input(|i| i.modifiers.command && i.key_pressed(Key::F)) {
            resp.request_focus();
        }
        if resp.changed() {
            self.refresh_emphasis();
        }
        if !blocked
            && self.peek.is_some()
            && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape))
        {
            self.cancel_peek();
        }
        if !self.search_query.trim().is_empty() && !self.matches.is_empty() {
            let current = self
                .peek
                .and_then(|id| self.matches.iter().position(|n| *n == id));
            let count = self.matches.len();
            let input = |key| {
                !blocked
                    && (resp.has_focus() || resp.lost_focus())
                    && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, key))
            };
            let prev = input(Key::ArrowUp);
            let next = input(Key::ArrowDown);
            let enter = input(Key::Enter);
            if ui
                .small_button("‹")
                .on_hover_text("Preview previous match")
                .clicked()
                || prev
            {
                self.preview_result(
                    self.matches[current.unwrap_or(0).checked_sub(1).unwrap_or(count - 1)],
                );
            }
            if ui
                .small_button("›")
                .on_hover_text("Preview next match")
                .clicked()
                || next
            {
                self.preview_result(self.matches[current.map_or(0, |i| (i + 1) % count)]);
            }
            if ui.small_button("Go").clicked() || enter {
                self.preview_result(self.peek.unwrap_or(self.matches[0]));
                self.accept_peek();
                resp.surrender_focus();
            }
        }
        if (!self.search_query.is_empty() || self.active_tag.is_some())
            && ui.button("Clear").clicked()
        {
            self.search_query.clear();
            self.active_tag = None;
            self.refresh_emphasis();
        }
    }
}
