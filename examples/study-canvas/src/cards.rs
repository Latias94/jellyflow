//! Custom spatial study card renderer supporting 3-tier semantic LOD (`Full`, `Compact`,
//! `Overview`), spatial container frames, interactive clickable tags/fold/copy controls via
//! `ctx.nodrag(...)`, selectable/copyable excerpt text via `ctx.selectable_text(...)`, and
//! rounded-corner-safe inset accent styling.

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::base::input::{Input, InputState};
use gpui_kit::{
    AnyElement, App, ClipboardItem, Div, ElementId, Entity, Font, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, TextRun, Window, WindowTextSystem, div, hsla,
    prelude::FluentBuilder as _, px,
};
use jellyflow::{CanvasSize, DropIntent, Node, NodeId, NodeLod};
use jellyflow_gpui_kit::{ExternalDragPayload, NodeRenderContext, NodeRenderer, node_renderer};

use crate::model::{AccentColor, StudyCard, StudyStore};

/// Shared dark-mode flag read by the card renderer so theme switches update every card live.
pub type ThemeModeCell = Rc<std::cell::Cell<bool>>;

/// Shared active tag filter highlighted across cards when the user clicks a `#tag` pill.
pub type ActiveTagCell = Rc<RefCell<Option<String>>>;

/// Callback taking a string argument from inside a rendered card.
pub type StringAction = Rc<dyn Fn(String, &mut Window, &mut App)>;

/// Callback taking a [`NodeId`] from inside a rendered card.
pub type NodeAction = Rc<dyn Fn(NodeId, &mut Window, &mut App)>;

/// Callbacks wired from interactive controls inside rendered cards back into the host workspace.
#[derive(Clone)]
pub struct CardInteractions {
    pub active_tag: ActiveTagCell,
    pub on_tag_click: StringAction,
    pub on_toggle_fold: NodeAction,
    pub on_citation_click: NodeAction,
    pub on_copied: StringAction,
}

/// Shapes newly written text at canvas scale so a merge or excerpt can lay out before it renders.
pub struct StudyCardMeasurer {
    text: Rc<WindowTextSystem>,
    font: Font,
}

impl StudyCardMeasurer {
    pub fn new(window: &Window) -> Self {
        Self {
            text: window.text_system().clone(),
            font: window.text_style().font(),
        }
    }

    pub fn measure(&self, node: &Node<StudyCard>) -> CanvasSize {
        let card = &node.data;
        let size = node.sizing.resolve(None, CanvasSize::new(256.0, 120.0));
        let content_width = (size.width - 29.0).max(1.0);
        let citation_width = card.citation_label().map_or(0.0, |citation| {
            self.text_size(&citation, FontWeight::MEDIUM, 9.5, 13.0, None)
                .width
                + 17.0
        });
        let header = self.text_size(
            &card.title,
            FontWeight::SEMIBOLD,
            13.0,
            17.0,
            Some(content_width - citation_width),
        );
        let mut height = 38.0 + header.height.max(17.0);
        if !card.excerpt.is_empty() {
            height += 16.0
                + self
                    .text_size(
                        &card.excerpt,
                        FontWeight::NORMAL,
                        11.5,
                        15.5,
                        Some(content_width - 24.0),
                    )
                    .height;
        }
        if !card.note.is_empty() {
            height += 6.0
                + self
                    .text_size(
                        &card.note,
                        FontWeight::NORMAL,
                        11.0,
                        14.5,
                        Some(content_width),
                    )
                    .height;
        }

        // Reserve room for the fold badge, card flags, and Copy alongside the wrapping tags.
        let mut row_width = 0.0;
        height += 22.0;
        for tag in &card.tags {
            let tag_width = self
                .text_size(tag, FontWeight::SEMIBOLD, 9.5, 12.0, None)
                .width
                + 22.0;
            if row_width > 0.0 && row_width + tag_width > content_width {
                height += 16.0;
                row_width = 0.0;
            }
            row_width += tag_width;
        }
        if row_width + 140.0 > content_width {
            height += 16.0;
        }
        node.sizing
            .resolve(Some(CanvasSize::new(size.width, height)), size)
    }

    fn text_size(
        &self,
        text: &str,
        weight: FontWeight,
        font_px: f32,
        line_px: f32,
        width: Option<f32>,
    ) -> CanvasSize {
        let mut font = self.font.clone();
        font.weight = weight;
        let run = TextRun {
            len: text.len(),
            font,
            ..TextRun::default()
        };
        let lines = self.text.shape_text(
            text.to_owned().into(),
            px(font_px),
            &[run],
            width.map(|width| px(width.max(1.0))),
            None,
        );
        let mut size = CanvasSize::default();
        if let Ok(lines) = lines {
            for line in lines {
                let bounds = line.size(px(line_px));
                size.width = size.width.max(bounds.width.into());
                size.height += f32::from(bounds.height);
            }
        }
        size
    }
}

/// Builds the study-card node renderer plugged into [`jellyflow_gpui_kit::FlowCanvas`].
#[must_use]
pub fn build_study_card_renderer(
    dark_mode: ThemeModeCell,
    interactions: CardInteractions,
    title_input: Entity<InputState>,
    note_input: Entity<InputState>,
) -> NodeRenderer<StudyStore> {
    node_renderer(
        move |store: &Entity<StudyStore>, ctx: &NodeRenderContext, _window, cx| {
            let dark = dark_mode.get();
            let item = ctx.item;
            // Keep Full-LOD typography strictly proportional to actual `ctx.zoom` (no upper clamp)
            // so zooming up to 400% never alters canonical wrapped card height.
            let zoom = ctx.zoom.max(0.05);
            let Some(node) = store.read(cx).graph().nodes.get(&item.id) else {
                return div().into_any_element();
            };
            let card = &node.data;
            let editor = ctx.is_editing().then_some(&title_input);

            if item.is_container || card.is_frame {
                return render_container_frame(card, ctx, dark, zoom, editor);
            }

            let active_tag = interactions.active_tag.borrow().clone();
            match item.lod {
                NodeLod::Full => render_full_card(
                    card,
                    ctx,
                    dark,
                    zoom,
                    active_tag.as_deref(),
                    &interactions,
                    editor.map(|title| (title, &note_input)),
                ),
                NodeLod::Compact => render_compact_card(card, ctx, dark, active_tag.as_deref()),
                NodeLod::Overview => render_overview_block(card, ctx, dark),
            }
        },
    )
}

fn render_container_frame(
    card: &StudyCard,
    ctx: &NodeRenderContext,
    dark: bool,
    zoom: f32,
    editor: Option<&Entity<InputState>>,
) -> AnyElement {
    let item = ctx.item;
    let accent = card.accent.stripe(dark);
    let bg = if dark {
        hsla(accent.h, 0.28, 0.16, 0.52)
    } else {
        hsla(accent.h, 0.40, 0.94, 0.56)
    };
    let border = if item.selected || ctx.is_drop_target() {
        accent
    } else if dark {
        hsla(accent.h, 0.36, 0.38, 0.65)
    } else {
        hsla(accent.h, 0.42, 0.72, 0.72)
    };
    let title_color = if dark {
        hsla(0.0, 0.0, 0.92, 0.95)
    } else {
        hsla(0.62, 0.26, 0.22, 0.95)
    };
    let sub_color = if dark {
        hsla(0.0, 0.0, 0.80, 0.90)
    } else {
        hsla(0.62, 0.14, 0.42, 0.85)
    };
    let radius = (14.0 * zoom).max(4.0);

    div()
        .relative()
        .size_full()
        .rounded(px(radius))
        .bg(bg)
        .border_1()
        .border_color(border)
        .overflow_hidden()
        .opacity(card_opacity(ctx, false))
        .px(px((14.0 * zoom).max(4.0)))
        .py(px((10.0 * zoom).max(3.0)))
        .flex()
        .flex_col()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .overflow_hidden()
                .gap(px((8.0 * zoom).max(3.0)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px((7.0 * zoom).max(2.5)))
                        .child(
                            div()
                                .flex_none()
                                .w(px((8.0 * zoom).max(3.0)))
                                .h(px((8.0 * zoom).max(3.0)))
                                .rounded_full()
                                .bg(accent),
                        )
                        .child(card_title(
                            card,
                            ctx,
                            editor,
                            title_color,
                            (12.5 * zoom).max(5.0),
                            (17.0 * zoom).max(6.0),
                        ))
                        .children(state_badges(ctx, dark, (9.0 * zoom).max(5.0))),
                )
                .when(
                    !card.note.is_empty() && item.lod == NodeLod::Full && editor.is_none(),
                    |d| {
                        d.child(
                            div()
                                .flex_none()
                                .overflow_hidden()
                                .text_size(px((10.0 * zoom).max(4.5)))
                                .text_color(sub_color)
                                .child(card.note.clone()),
                        )
                    },
                ),
        )
        // Non-layout selection/drop emphasis ring so frame border thickness stays constant.
        .when(item.selected || ctx.is_drop_target(), |d| {
            d.child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(radius))
                    .border_2()
                    .border_color(border),
            )
        })
        .into_any_element()
}

fn format_card_clipboard_text(card: &StudyCard) -> String {
    let mut out = card.title.clone();
    if let Some(cit) = card.citation_label() {
        out.push_str(" (");
        out.push_str(&cit);
        out.push(')');
    }
    if !card.excerpt.is_empty() {
        out.push_str("\n\n");
        out.push_str(&card.excerpt);
    }
    if !card.note.is_empty() {
        out.push_str("\n\n");
        out.push_str(&card.note);
    }
    out
}

fn render_full_card(
    card: &StudyCard,
    ctx: &NodeRenderContext,
    dark: bool,
    zoom: f32,
    active_tag: Option<&str>,
    interactions: &CardInteractions,
    editors: Option<(&Entity<InputState>, &Entity<InputState>)>,
) -> AnyElement {
    let item = ctx.item;
    let node_id = item.id;
    let stripe = card.accent.stripe(dark);
    let matches_tag = active_tag.is_some_and(|t| card.tags.iter().any(|ct| ct == t));
    let dimmed_by_filter = (ctx.emphasis() == jellyflow::NodeEmphasis::Dimmed
        || (active_tag.is_some() && !matches_tag))
        && !item.selected;
    let surface = card_surface(dark, item.selected);
    let border = if matches_tag {
        stripe
    } else {
        card_border(stripe, ctx, dark)
    };
    let title_color = if dark {
        hsla(0.0, 0.0, 0.95, 1.0)
    } else {
        hsla(0.62, 0.28, 0.16, 1.0)
    };
    let body_color = if dark {
        hsla(0.60, 0.10, 0.86, 1.0)
    } else {
        hsla(0.62, 0.16, 0.28, 1.0)
    };
    let muted_color = if dark {
        hsla(0.60, 0.10, 0.74, 1.0)
    } else {
        hsla(0.62, 0.12, 0.46, 1.0)
    };

    // Scale typography and spacing strictly proportionally with `zoom` while in `Full` LOD so
    // wrapped text height remains invariant relative to canonical canvas bounds across zooms.
    let pad_x = (12.0 * zoom).max(2.0);
    let pad_y = (9.5 * zoom).max(2.0);
    let radius = (10.0 * zoom).max(3.0);
    let citation = card.citation_label();
    let copy_payload = format_card_clipboard_text(card);
    let copy_title = card.title.clone();
    let on_copied = interactions.on_copied.clone();
    let on_citation = interactions.on_citation_click.clone();
    let on_fold = interactions.on_toggle_fold.clone();

    let excerpt_el_id = ElementId::Name(SharedString::from(format!("study-excerpt-{node_id}")));
    let note_el_id = ElementId::Name(SharedString::from(format!("study-note-{node_id}")));
    let copy_el_id = ElementId::Name(SharedString::from(format!("study-copy-{node_id}")));
    let cit_el_id = ElementId::Name(SharedString::from(format!("study-cit-{node_id}")));
    let fold_el_id = ElementId::Name(SharedString::from(format!("study-fold-{node_id}")));

    div()
        .relative()
        .w_full()
        .rounded(px(radius))
        .bg(surface)
        // Keep layout border width invariant (`border_1()`) so selecting or hovering a card never
        // alters its canonical measured height; render emphasis via a zero-layout overlay ring.
        .border_1()
        .border_color(border)
        .overflow_hidden()
        .opacity(card_opacity(ctx, dimmed_by_filter))
        .flex()
        .flex_col()
        // Inset rounded accent pill — stays cleanly inside rounded card corners at every zoom
        // level without bleeding outside GPUI's rectangular `overflow_hidden` clip.
        .child(
            div()
                .mx(px(pad_x))
                .mt(px((7.5 * zoom).max(2.0)))
                .h(px((3.5 * zoom).max(1.8)))
                .rounded_full()
                .bg(stripe),
        )
        // Main card body
        .child(
            div()
                .px(px(pad_x))
                .pt(px((7.5 * zoom).max(1.5)))
                .pb(px(pad_y))
                .flex()
                .flex_col()
                .gap(px((6.0 * zoom).max(1.5)))
                // Header row: draggable title + clickable source citation badge
                .child(
                    div()
                        .flex()
                        .items_start()
                        .justify_between()
                        .gap(px((6.0 * zoom).max(2.0)))
                        .child(card_title(
                            card,
                            ctx,
                            editors.map(|(title, _)| title),
                            title_color,
                            (13.0 * zoom).max(4.0),
                            (17.0 * zoom).max(5.5),
                        ))
                        .when_some(citation.filter(|_| editors.is_none()), |row, cit| {
                            row.child(
                                ctx.nodrag(
                                    div()
                                        .id(cit_el_id)
                                        .flex_none()
                                        .px(px((5.5 * zoom).max(2.0)))
                                        .py(px((2.0 * zoom).max(1.0)))
                                        .rounded(px((5.0 * zoom).max(2.0)))
                                        .bg(card.accent.pill_bg(dark))
                                        .text_size(px((9.5 * zoom).max(3.5)))
                                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                                        .text_color(stripe)
                                        .cursor_pointer()
                                        .on_click(move |_, window, cx| {
                                            on_citation(node_id, window, cx);
                                        })
                                        .child(cit),
                                ),
                            )
                        }),
                )
                // Selectable & copyable excerpt block with inset rounded left quote bar
                .when(!card.excerpt.is_empty(), |col| {
                    col.child(
                        div()
                            .px(px((7.0 * zoom).max(2.0)))
                            .py(px((5.0 * zoom).max(1.5)))
                            .rounded(px((6.0 * zoom).max(2.0)))
                            .bg(card.accent.tint(dark))
                            .flex()
                            .items_stretch()
                            .gap(px((7.0 * zoom).max(2.0)))
                            .child(
                                div()
                                    .flex_none()
                                    .w(px((2.5 * zoom).max(1.5)))
                                    .rounded_full()
                                    .bg(stripe),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .cursor_text()
                                    .text_size(px((11.5 * zoom).max(3.5)))
                                    .line_height(px((15.5 * zoom).max(5.0)))
                                    .text_color(body_color)
                                    .child(
                                        ctx.selectable_text(excerpt_el_id, card.excerpt.clone()),
                                    ),
                            ),
                    )
                })
                // Selectable study comment / note line
                .when_some(editors, |col, (_, note)| {
                    col.child(
                        ctx.nodrag(
                            div()
                                .w_full()
                                .min_h(px(20.0))
                                .text_color(body_color)
                                .text_size(px((11.0 * zoom).max(10.0)))
                                .child(Input::new(note)),
                        ),
                    )
                })
                .when(editors.is_none() && !card.note.is_empty(), |col| {
                    col.child(
                        div()
                            .cursor_text()
                            .text_size(px((11.0 * zoom).max(3.5)))
                            .line_height(px((14.5 * zoom).max(4.5)))
                            .text_color(muted_color)
                            .child(ctx.selectable_text(note_el_id, card.note.clone())),
                    )
                })
                // Footer row: clickable #tags + focus indicator + clickable fold badge + quick Copy
                .child(
                    div()
                        .flex()
                        .items_center()
                        .flex_wrap()
                        .gap(px((4.0 * zoom).max(1.5)))
                        .children(state_badges(ctx, dark, (9.0 * zoom).max(4.0)))
                        .children(card.tags.iter().enumerate().map(|(ix, tag)| {
                            let is_active = active_tag == Some(tag.as_str());
                            let tag_owned = tag.clone();
                            let on_tag = interactions.on_tag_click.clone();
                            let tag_id = ElementId::Name(SharedString::from(format!(
                                "study-tag-{node_id}-{ix}"
                            )));
                            ctx.nodrag(
                                div()
                                    .id(tag_id)
                                    .px(px((5.5 * zoom).max(2.0)))
                                    .py(px((1.5 * zoom).max(0.75)))
                                    .rounded(px((4.5 * zoom).max(1.5)))
                                    .bg(if is_active {
                                        stripe
                                    } else if dark {
                                        hsla(0.62, 0.18, 0.27, 1.0)
                                    } else {
                                        hsla(0.60, 0.18, 0.94, 1.0)
                                    })
                                    .text_size(px((9.5 * zoom).max(3.5)))
                                    .font_weight(if is_active {
                                        gpui_kit::FontWeight::SEMIBOLD
                                    } else {
                                        gpui_kit::FontWeight::NORMAL
                                    })
                                    .text_color(if is_active {
                                        hsla(0.0, 0.0, 1.0, 1.0)
                                    } else {
                                        muted_color
                                    })
                                    .cursor_pointer()
                                    .on_click(move |_, window, cx| {
                                        on_tag(tag_owned.clone(), window, cx);
                                    })
                                    .child(format!("#{tag}")),
                            )
                        }))
                        .when(item.is_focus_root, |row| {
                            row.child(
                                div()
                                    .px(px((6.0 * zoom).max(2.0)))
                                    .py(px((1.5 * zoom).max(0.75)))
                                    .rounded(px(99.0))
                                    .bg(hsla(0.64, 0.78, 0.52, 1.0))
                                    .text_size(px((9.5 * zoom).max(3.5)))
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                    .text_color(hsla(0.0, 0.0, 1.0, 1.0))
                                    .child("FOCUSED"),
                            )
                        })
                        .when(item.collapsed_descendant_count > 0, |row| {
                            let on_fold_collapsed = on_fold.clone();
                            row.child(
                                ctx.nodrag(
                                    div()
                                        .id(fold_el_id.clone())
                                        .px(px((7.0 * zoom).max(2.5)))
                                        .py(px((1.5 * zoom).max(0.75)))
                                        .rounded(px(99.0))
                                        .bg(hsla(0.08, 0.86, 0.50, 1.0))
                                        .text_size(px((10.0 * zoom).max(3.5)))
                                        .font_weight(gpui_kit::FontWeight::BOLD)
                                        .text_color(hsla(0.0, 0.0, 1.0, 1.0))
                                        .cursor_pointer()
                                        .on_click(move |_, window, cx| {
                                            on_fold_collapsed(node_id, window, cx);
                                        })
                                        .child(format!(
                                            "+{} folded",
                                            item.collapsed_descendant_count
                                        )),
                                ),
                            )
                        })
                        .when(
                            ctx.has_branch_children() && item.collapsed_descendant_count == 0,
                            |row| {
                                let on_fold_open = on_fold.clone();
                                row.child(
                                    ctx.nodrag(
                                        div()
                                            .id(fold_el_id)
                                            .px(px((5.5 * zoom).max(2.0)))
                                            .py(px((1.5 * zoom).max(0.75)))
                                            .rounded(px(99.0))
                                            .bg(if dark {
                                                hsla(0.62, 0.16, 0.24, 0.92)
                                            } else {
                                                hsla(0.60, 0.14, 0.94, 1.0)
                                            })
                                            .text_size(px((9.0 * zoom).max(3.2)))
                                            .font_weight(gpui_kit::FontWeight::MEDIUM)
                                            .text_color(muted_color)
                                            .cursor_pointer()
                                            .on_click(move |_, window, cx| {
                                                on_fold_open(node_id, window, cx);
                                            })
                                            .child("− Fold"),
                                    ),
                                )
                            },
                        )
                        .child(
                            div().ml_auto().child(
                                ctx.nodrag(
                                    div()
                                        .id(copy_el_id)
                                        .px(px((5.5 * zoom).max(2.0)))
                                        .py(px((1.5 * zoom).max(0.75)))
                                        .rounded(px((4.5 * zoom).max(1.5)))
                                        .bg(if dark {
                                            hsla(0.62, 0.18, 0.26, 0.96)
                                        } else {
                                            hsla(0.60, 0.16, 0.95, 1.0)
                                        })
                                        .text_size(px((9.0 * zoom).max(3.2)))
                                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                                        .text_color(if dark {
                                            hsla(0.60, 0.12, 0.80, 1.0)
                                        } else {
                                            muted_color
                                        })
                                        .cursor_pointer()
                                        .on_click(move |_, window, cx| {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                copy_payload.clone(),
                                            ));
                                            on_copied(copy_title.clone(), window, cx);
                                        })
                                        .child("Copy"),
                                ),
                            ),
                        ),
                ),
        )
        .when(item.selected || ctx.is_drop_target() || matches_tag, |d| {
            d.child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(radius))
                    .border_2()
                    .border_color(border),
            )
        })
        .into_any_element()
}

fn render_compact_card(
    card: &StudyCard,
    ctx: &NodeRenderContext,
    dark: bool,
    active_tag: Option<&str>,
) -> AnyElement {
    let item = ctx.item;
    let stripe = card.accent.stripe(dark);
    let matches_tag = active_tag.is_some_and(|t| card.tags.iter().any(|ct| ct == t));
    let dimmed_by_filter = (ctx.emphasis() == jellyflow::NodeEmphasis::Dimmed
        || (active_tag.is_some() && !matches_tag))
        && !item.selected;
    let surface = card_surface(dark, item.selected);
    let border = if matches_tag {
        stripe
    } else {
        card_border(stripe, ctx, dark)
    };
    let title_color = if dark {
        hsla(0.0, 0.0, 0.94, 1.0)
    } else {
        hsla(0.62, 0.28, 0.16, 1.0)
    };
    // Match `item.screen_size.height` strictly so visible card bounds, hit-testing, and edge
    // anchors stay 1:1 aligned across all zoom levels.
    let h = item.screen_size.height.max(1.0);
    let radius = (h * 0.18).clamp(2.0, 6.0);
    let font_px = (h * 0.23).clamp(7.0, 8.8);

    div()
        .relative()
        .w_full()
        .h(px(h))
        .rounded(px(radius))
        .bg(surface)
        .border_1()
        .border_color(border)
        .overflow_hidden()
        .opacity(card_opacity(ctx, dimmed_by_filter))
        .flex()
        .items_center()
        // Inset vertical accent pill stays cleanly inside compact card rounded corners.
        .child(
            div()
                .ml(px(4.5))
                .w(px(3.0))
                .h(px((h * 0.62).max(4.0)))
                .rounded_full()
                .flex_none()
                .bg(stripe),
        )
        .when(h >= 12.0, |d| {
            d.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .px(px((h * 0.14).clamp(3.0, 6.0)))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(4.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .text_size(px(font_px))
                            .line_height(px(font_px * 1.18))
                            .text_ellipsis()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(title_color)
                            .child(card.title.clone()),
                    )
                    .children(state_badges(ctx, dark, 6.0))
                    .when(item.collapsed_descendant_count > 0 && h >= 18.0, |row| {
                        row.child(
                            div()
                                .flex_none()
                                .px(px(4.0))
                                .py(px(1.0))
                                .rounded(px(99.0))
                                .bg(hsla(0.08, 0.86, 0.50, 1.0))
                                .text_size(px((font_px * 0.85).max(6.0)))
                                .font_weight(gpui_kit::FontWeight::BOLD)
                                .text_color(hsla(0.0, 0.0, 1.0, 1.0))
                                .child(format!("+{}", item.collapsed_descendant_count)),
                        )
                    }),
            )
        })
        .when(item.selected || ctx.is_drop_target() || matches_tag, |d| {
            d.child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(radius))
                    .border_2()
                    .border_color(border),
            )
        })
        .into_any_element()
}

fn render_overview_block(card: &StudyCard, ctx: &NodeRenderContext, dark: bool) -> AnyElement {
    let item = ctx.item;
    let stripe = card.accent.stripe(dark);
    let fill = Hsla {
        a: if item.selected { 0.96 } else { 0.88 },
        ..stripe
    };
    // Match `item.screen_size.height` strictly so overview boxes align cleanly with hit-testing
    // and edge anchors without over-expanding below canonical bounds.
    let h = item.screen_size.height.max(1.0);
    let radius = (h * 0.22).clamp(1.5, 5.0);

    div()
        .relative()
        .w_full()
        .h(px(h))
        .rounded(px(radius))
        .bg(fill)
        .opacity(card_opacity(
            ctx,
            ctx.emphasis() == jellyflow::NodeEmphasis::Dimmed,
        ))
        .border_1()
        .border_color(if item.selected {
            hsla(0.0, 0.0, 1.0, 0.95)
        } else {
            stripe
        })
        .px(px((h * 0.2).clamp(2.0, 4.0)))
        .flex()
        .items_center()
        .justify_start()
        .overflow_hidden()
        .when(h >= 12.0, |d| {
            d.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(px((h * 0.42).clamp(5.5, 8.0)))
                    .font_weight(gpui_kit::FontWeight::BOLD)
                    .text_color(hsla(0.0, 0.0, 1.0, 0.96))
                    .child(card.title.clone()),
            )
        })
        .into_any_element()
}

fn card_title(
    card: &StudyCard,
    ctx: &NodeRenderContext,
    editor: Option<&Entity<InputState>>,
    text: Hsla,
    font: f32,
    line: f32,
) -> Div {
    div()
        .relative()
        .flex_1()
        .min_w_0()
        .text_size(px(font))
        .line_height(px(line))
        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
        .text_color(text)
        .child(
            div()
                .opacity(if editor.is_some() { 0.0 } else { 1.0 })
                .child(card.title.clone()),
        )
        .when_some(editor, |title, editor| {
            title.child(
                div().absolute().top_0().left_0().right_0().child(
                    ctx.nodrag(
                        div()
                            .w_full()
                            .min_h(px((line + 4.0).max(18.0)))
                            .px(px(3.0))
                            .rounded(px(3.0))
                            .bg(hsla(0.63, 0.62, 0.58, 0.16))
                            .border_1()
                            .border_color(hsla(0.63, 0.65, 0.62, 1.0))
                            .text_size(px(font.max(10.0)))
                            .line_height(px(line.max(13.0)))
                            .child(Input::new(editor)),
                    ),
                ),
            )
        })
}

fn card_opacity(ctx: &NodeRenderContext, dimmed: bool) -> f32 {
    if ctx.is_editing() {
        1.0
    } else if dimmed {
        0.42
    } else if ctx.is_muted() {
        0.45
    } else {
        1.0
    }
}

fn state_badges(ctx: &NodeRenderContext, dark: bool, font: f32) -> impl Iterator<Item = Div> {
    [
        (ctx.is_muted(), "MUTED", 0.09),
        (ctx.is_locked(), "LOCKED", 0.64),
    ]
    .into_iter()
    .filter(|(visible, _, _)| *visible)
    .map(move |(_, label, hue)| {
        div()
            .flex_none()
            .px(px((font * 0.43).max(2.0)))
            .py(px(1.0))
            .rounded_full()
            .bg(hsla(hue, 0.45, if dark { 0.27 } else { 0.91 }, 1.0))
            .text_color(hsla(hue, 0.51, if dark { 0.87 } else { 0.27 }, 1.0))
            .text_size(px(font))
            .line_height(px(font * 1.2))
            .font_weight(gpui_kit::FontWeight::BOLD)
            .whitespace_nowrap()
            .child(label)
    })
}

fn card_surface(dark: bool, selected: bool) -> Hsla {
    match (dark, selected) {
        (false, false) => hsla(0.0, 0.0, 1.0, 0.98),
        (false, true) => hsla(0.61, 0.45, 0.985, 1.0),
        (true, false) => hsla(0.62, 0.18, 0.165, 0.98),
        (true, true) => hsla(0.62, 0.28, 0.21, 1.0),
    }
}

fn card_border(stripe: Hsla, ctx: &NodeRenderContext, dark: bool) -> Hsla {
    if let Some(intent) = ctx.drop_intent {
        return match intent {
            DropIntent::MergeInto { .. } => hsla(0.10, 0.92, 0.50, 1.0),
            DropIntent::AsChild { .. } => hsla(0.41, 0.80, 0.44, 1.0),
            _ => stripe,
        };
    }
    if ctx.item.selected {
        hsla(0.58, 0.88, 0.52, 1.0)
    } else if ctx.item.hovered {
        stripe
    } else if dark {
        hsla(0.62, 0.16, 0.28, 1.0)
    } else {
        hsla(0.60, 0.18, 0.86, 1.0)
    }
}

/// Floating drag ghost rendered under the pointer while dragging a passage out of the reader pane.
pub struct DragPassageGhost {
    payload: ExternalDragPayload,
    accent: AccentColor,
    dark: bool,
}

impl DragPassageGhost {
    #[must_use]
    pub fn new(payload: ExternalDragPayload, accent: AccentColor, dark: bool) -> Self {
        Self {
            payload,
            accent,
            dark,
        }
    }
}

impl Render for DragPassageGhost {
    fn render(
        &mut self,
        _window: &mut Window,
        _cx: &mut gpui_kit::Context<Self>,
    ) -> impl IntoElement {
        let stripe = self.accent.stripe(self.dark);
        div()
            .w(px(230.0))
            .px(px(10.0))
            .py(px(8.0))
            .rounded(px(9.0))
            .bg(if self.dark {
                hsla(0.62, 0.22, 0.18, 0.95)
            } else {
                hsla(0.0, 0.0, 1.0, 0.96)
            })
            .border_2()
            .border_color(stripe)
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(
                div()
                    .text_size(px(12.0))
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .text_color(stripe)
                    .child(format!("+ Excerpt: {}", self.payload.title)),
            )
            .child(
                div()
                    .text_size(px(10.5))
                    .text_color(if self.dark {
                        hsla(0.0, 0.0, 0.82, 1.0)
                    } else {
                        hsla(0.62, 0.14, 0.34, 1.0)
                    })
                    .child("Drop onto card edge, gap, center, or canvas"),
            )
    }
}
