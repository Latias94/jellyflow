use super::chrome::{ChromePalette, chrome_button};
use super::*;
use gpui_kit::base::input::Input;
use gpui_kit::{Div, Focusable as _};
#[derive(Default)]
pub(super) struct CardSearch {
    hits: Vec<NodeId>,
    next: usize,
}

impl StudyCanvasWorkspace {
    pub(super) fn toggle_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_title_edit(EditExitMode::Suspend, window, cx);
        self.context_menu = None;
        self.cancel_peek(cx);
        if self.search.take().is_some() {
            self.canvas.update(cx, |canvas, cx| {
                canvas.set_emphasis_mode(EmphasisMode::None, cx);
                window.focus(&canvas.focus_handle(cx), cx);
            });
        } else {
            self.active_tag.borrow_mut().take();
            self.search = Some(CardSearch::default());
            self.search_input.update(cx, |input, cx| {
                input.set_value("", window, cx);
                input.focus(window, cx);
            });
            self.refresh_search(cx);
        }
        cx.notify();
    }

    pub(super) fn refresh_search(&mut self, cx: &mut Context<Self>) {
        if self.search.is_none() {
            return;
        }
        self.cancel_peek(cx);
        let Some(search) = self.search.as_mut() else {
            return;
        };
        let query = self.search_input.read(cx).value();
        let hits = search_cards(self.store.read(cx).graph(), &query);
        if search.hits != hits {
            search.next = 0;
            search.hits = hits;
        }
        let mode = if query.trim().is_empty() {
            EmphasisMode::None
        } else {
            EmphasisMode::custom_nodes(search.hits.iter().copied())
        };
        self.canvas
            .update(cx, |canvas, cx| canvas.set_emphasis_mode(mode, cx));
        cx.notify();
    }

    pub(super) fn step_search(&mut self, down: bool, cx: &mut Context<Self>) {
        let Some(search) = self.search.as_mut() else {
            return;
        };
        let len = search.hits.len();
        if len == 0 {
            return;
        }
        search.next = match (self.peek.is_some(), down) {
            (false, true) => 0,
            (false, false) => len - 1,
            (true, true) => (search.next + 1) % len,
            (true, false) => (search.next + len - 1) % len,
        };
        let node = search.hits[search.next];
        self.preview(node, cx);
    }

    pub(super) fn jump_to_search_hit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(&node) = self.search.as_ref().and_then(|s| s.hits.get(s.next)) else {
            return;
        };
        if self.preview(node, cx) && self.reveal(node, None, false, cx) {
            self.toggle_search(window, cx);
        }
    }

    pub(super) fn render_search(&self, search: &CardSearch, cx: &mut Context<Self>) -> Div {
        let dark = self.dark();
        let query = self.search_input.read(cx).value();
        let palette = ChromePalette::new(dark);
        let hit = search
            .hits
            .get(search.next)
            .and_then(|node| self.store.read(cx).graph().nodes.get(node));
        div()
            .absolute()
            .top(px(10.0))
            .right(px(10.0))
            .w(px(310.0))
            .max_w_full()
            .occlude()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .px(px(6.0))
            .py(px(5.0))
            .rounded(px(9.0))
            .border_1()
            .border_color(palette.border)
            .bg(palette.surface)
            .text_color(palette.text)
            .text_size(px(11.0))
            .shadow_md()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h(px(26.0))
                            .px(px(7.0))
                            .rounded(px(5.0))
                            .bg(palette.hover)
                            .line_height(px(16.0))
                            .child(Input::new(&self.search_input)),
                    )
                    .child(div().flex_none().whitespace_nowrap().child(
                        if query.trim().is_empty() {
                            "↑ ↓ · Enter".into()
                        } else {
                            format!(
                                "{} {}",
                                search.hits.len(),
                                if search.hits.len() == 1 {
                                    "match"
                                } else {
                                    "matches"
                                }
                            )
                        },
                    ))
                    .child(
                        chrome_button("close-search", "×", palette)
                            .flex_none()
                            .on_click(
                                cx.listener(|this, _, window, cx| this.toggle_search(window, cx)),
                            ),
                    ),
            )
            .when_some(hit, |d, card| {
                let node = card.id;
                let title = &card.data.title;
                d.child(
                    div()
                        .id("search-preview")
                        .px(px(6.))
                        .py(px(5.))
                        .rounded(px(5.))
                        .bg(palette.hover)
                        .cursor_pointer()
                        .child(format!("↑ ↓  {}  ·  {}  ↵", search.next + 1, title))
                        .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                            this.hover_preview(node, *hovered, cx)
                        }))
                        .on_click(
                            cx.listener(|this, _, window, cx| this.jump_to_search_hit(window, cx)),
                        ),
                )
            })
    }
}
pub(super) fn search_cards(graph: &StudyGraph, query: &str) -> Vec<NodeId> {
    let query = query.to_lowercase();
    let terms: Vec<_> = query
        .split_whitespace()
        .map(|term| term.trim_start_matches('#'))
        .filter(|term| !term.is_empty())
        .collect();
    if terms.is_empty() {
        return Vec::new();
    }
    graph
        .nodes
        .values()
        .filter(|node| {
            if node.hidden {
                return false;
            }
            let card = &node.data;
            let fields: Vec<_> = [&card.title, &card.excerpt, &card.note]
                .into_iter()
                .chain(&card.tags)
                .map(|text| text.to_lowercase())
                .collect();
            terms
                .iter()
                .all(|term| fields.iter().any(|text| text.contains(term)))
        })
        .map(|node| node.id)
        .collect()
}
