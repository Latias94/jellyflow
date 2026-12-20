//! Custom spatial study card renderer supporting 3-tier semantic LOD (`Full`, `Compact`,
//! `Overview`), spatial container frames, interactive clickable tags/fold/copy controls via
//! `ctx.nodrag(...)`, selectable/copyable excerpt text via `ctx.selectable_text(...)`, and
//! rounded-corner-safe inset accent styling.

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::base::input::{Input, InputState};
use gpui_kit::{
    AnyElement, App, Div, ElementId, Entity, Font, FontWeight, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, TextRun, Window, WindowTextSystem, div, hsla, prelude::FluentBuilder as _, px,
};
use jellyflow::{CanvasSize, DropIntent, Node, NodeId, NodeLod};
use jellyflow_gpui_kit::{ExternalDragPayload, NodeRenderContext, NodeRenderer, node_renderer};

use crate::model::{AccentColor, StudyCard, StudyLayout, StudyStore, color};
use jellyflow_mindmap::{NodeShape, ResolvedNodeTheme};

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
    pub revealed: Rc<std::cell::Cell<Option<NodeId>>>,
    pub on_tag_click: StringAction,
    pub on_toggle_fold: NodeAction,
    pub on_citation_click: StringAction,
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

    pub fn measure(&self, node: &Node<StudyCard>, style: ResolvedNodeTheme) -> CanvasSize {
        let root = node.branch_parent.is_none()
            && node.container.is_none()
            && node.branch_summary.is_none();
        self.measure_at_depth(node, style, root)
    }

    pub fn measure_excerpt(&self, node: &Node<StudyCard>, style: ResolvedNodeTheme) -> CanvasSize {
        // The uncommitted card has no parent yet. Use the branch typography of its ghost slot.
        self.measure_at_depth(node, style, false)
    }

    fn measure_at_depth(
        &self,
        node: &Node<StudyCard>,
        style: ResolvedNodeTheme,
        root: bool,
    ) -> CanvasSize {
        let card = &node.data;
        let size = node.sizing.resolve(None, CanvasSize::new(272., 74.));
        let (pad_x, pad_y, title_px, border, weight) = if style.shape == NodeShape::Card {
            if root {
                (16., 12., 14.5, 1.25, style.font_weight)
            } else {
                (12., 9., 12.5, 1., 600)
            }
        } else {
            (
                style.padding_x_px,
                style.padding_y_px,
                style.font_size_px,
                style.border_width_px,
                style.font_weight,
            )
        };
        let content_width = (size.width - 2. * (pad_x + border)).max(1.);
        let line_height = title_px * 1.28;
        let badge_width = card.tags.first().map_or(0., |badge| {
            self.text_size(badge, FontWeight::MEDIUM, 9.5, 13., None)
                .width
                + 21.
        });
        let header = self.text_size(
            &card.title,
            FontWeight(f32::from(weight)),
            title_px,
            line_height,
            Some((content_width - badge_width).max(60.0)),
        );
        let mut height = 2.0 * (pad_y + border)
            + header
                .height
                .max(if badge_width > 0. { 17. } else { line_height });
        if !card.excerpt.is_empty() {
            height += 5.0
                + self
                    .text_size(
                        &card.excerpt,
                        FontWeight::NORMAL,
                        11.0,
                        15.5,
                        Some(content_width),
                    )
                    .height;
        }
        if !card.note.is_empty() {
            height += 5.0
                + self
                    .text_size(
                        &card.note,
                        FontWeight::NORMAL,
                        10.5,
                        14.5,
                        Some(content_width),
                    )
                    .height;
        }
        // Wrap each source independently, including merged cards with several pages.
        let mut row_width = 0.;
        for label in card
            .sources
            .iter()
            .map(|s| &s.citation)
            .chain(card.tags.iter().skip(1))
        {
            let width = self
                .text_size(label, FontWeight::MEDIUM, 9.5, 13., None)
                .width
                + 10.;
            if row_width == 0. || row_width + width > content_width {
                height += 21.;
                row_width = 0.;
            }
            row_width += width + 5.;
        }
        node.sizing
            .resolve(Some(CanvasSize::new(size.width, height.ceil())), size)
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
    layout: Rc<RefCell<StudyLayout>>,
    interactions: CardInteractions,
    title_input: Entity<InputState>,
    note_input: Entity<InputState>,
) -> NodeRenderer<StudyStore> {
    node_renderer(
        move |store: &Entity<StudyStore>, ctx: &NodeRenderContext, _window, cx| {
            let theme = &layout.borrow().preset.theme;
            let dark = theme.palette.surface.dark;
            let item = ctx.item;
            // Keep Full-LOD typography strictly proportional to actual `ctx.zoom` (no upper clamp)
            // so zooming up to 400% never alters canonical wrapped card height.
            let zoom = ctx.zoom.max(0.05);
            let store = store.read(cx);
            let Some(node) = store.graph().nodes.get(&item.id) else {
                return div().into_any_element();
            };
            let card = &node.data;
            let editor = ctx.is_editing().then_some(&title_input);

            if item.is_container || card.is_frame {
                return render_container_frame(card, ctx, dark, zoom, editor);
            }

            let is_study_root = node.branch_parent.is_none()
                && node.container.is_none()
                && node.branch_summary.is_none()
                && !node.is_container;
            let (mut style, underline) =
                theme.resolve_node_style_for_node(store, &mut store.palette.borrow_mut(), item.id);
            let is_study_cards = style.shape == NodeShape::Card
                && theme.skeleton.branch.color_mode == jellyflow_mindmap::BranchColorMode::ByDepth;
            if is_study_cards {
                let stripe = card.accent.stripe(dark).to_rgb();
                style.accent = jellyflow_mindmap::ThemeColor::rgba(
                    (stripe.r * 255.0).round() as u8,
                    (stripe.g * 255.0).round() as u8,
                    (stripe.b * 255.0).round() as u8,
                    255,
                );
                if is_study_root {
                    style.fill = if dark {
                        jellyflow_mindmap::ThemeColor::rgb(30, 36, 52)
                    } else {
                        jellyflow_mindmap::ThemeColor::rgb(255, 255, 255)
                    };
                    style.text = if dark {
                        jellyflow_mindmap::ThemeColor::rgb(241, 245, 249)
                    } else {
                        jellyflow_mindmap::ThemeColor::rgb(24, 33, 50)
                    };
                    style.border = if dark {
                        jellyflow_mindmap::ThemeColor::rgb(71, 85, 105)
                    } else {
                        jellyflow_mindmap::ThemeColor::rgb(203, 213, 225)
                    };
                    style.border_width_px = 1.25;
                    style.radius_px = 11.0;
                    style.padding_x_px = 16.0;
                    style.padding_y_px = 12.0;
                    style.font_size_px = 14.5;
                } else {
                    style.fill = if dark {
                        jellyflow_mindmap::ThemeColor::rgb(26, 31, 44)
                    } else {
                        jellyflow_mindmap::ThemeColor::rgb(255, 255, 255)
                    };
                    style.border = if dark {
                        jellyflow_mindmap::ThemeColor::rgb(52, 61, 82)
                    } else {
                        jellyflow_mindmap::ThemeColor::rgb(218, 224, 236)
                    };
                    style.border_width_px = 1.0;
                    style.radius_px = 8.5;
                    style.padding_x_px = 12.0;
                    style.padding_y_px = 9.0;
                    style.font_size_px = 12.5;
                    style.font_weight = 600;
                }
            }
            let active_tag = interactions.active_tag.borrow();
            let matches_tag = active_tag
                .as_ref()
                .is_some_and(|tag| card.tags.contains(tag));
            let dimmed = (ctx.emphasis() == jellyflow::NodeEmphasis::Dimmed
                || (active_tag.is_some() && !matches_tag))
                && !item.selected;
            let shell = card_shell(
                ctx,
                style,
                matches_tag || interactions.revealed.get() == Some(item.id),
                underline,
            )
            .opacity(card_opacity(ctx, dimmed));
            match item.lod {
                NodeLod::Full => render_full_card(
                    card,
                    ctx,
                    dark,
                    style,
                    is_study_root && is_study_cards,
                    shell,
                    &interactions,
                    editor.map(|title| (title, &note_input)),
                ),
                NodeLod::Compact | NodeLod::Overview => {
                    render_compact_card(card, ctx, style, dark, shell)
                }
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
    let bg = card.accent.frame_fill(dark);
    let border = if item.selected || ctx.is_drop_target() {
        accent
    } else {
        card.accent.frame_border(dark)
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
                        .gap(px((6.0 * zoom).max(2.0)))
                        .child(card_title(
                            card,
                            ctx,
                            editor,
                            accent,
                            FontWeight::BOLD,
                            (10.5 * zoom).max(4.5),
                            (14.5 * zoom).max(6.0),
                        ))
                        .children(state_badges(ctx, dark, (8.5 * zoom).max(4.5))),
                ),
        )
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

fn card_shell(
    ctx: &NodeRenderContext,
    style: ResolvedNodeTheme,
    matches_tag: bool,
    underline: Option<f32>,
) -> Div {
    let zoom = ctx.zoom.max(0.05);
    let flat = matches!(style.shape, NodeShape::Underline | NodeShape::Borderless);
    let emphasis = ctx.item.selected || ctx.is_drop_target() || matches_tag;
    let accent = color(style.accent);
    let border = if matches_tag {
        accent
    } else {
        card_border(accent, ctx, color(style.border))
    };
    let rounded = |element: Div| match style.shape {
        NodeShape::Pill => element.rounded_full(),
        _ => element.rounded(px(style.radius_px * zoom)),
    };

    // The structural path already paints the full bottom edge behind the node.
    rounded(div().relative().w_full().overflow_hidden())
        .when(!flat, |card| {
            card.bg(color(style.fill))
                .border(px(style.border_width_px * zoom))
                .border_color(border)
                .shadow_xs()
        })
        .when_some(underline, |card, width| {
            // Summary braces replace the incoming branch that normally draws this line.
            card.child(
                div()
                    .absolute()
                    .bottom_0()
                    .left_0()
                    .right_0()
                    .h(px(width))
                    .bg(accent),
            )
        })
        .when(flat && (emphasis || ctx.item.hovered), |card| {
            card.rounded(px(7.))
                .bg(Hsla {
                    a: if emphasis { 0.17 } else { 0.11 },
                    ..accent
                })
                .when(emphasis, |card| {
                    card.child(
                        div()
                            .absolute()
                            .inset_0()
                            .rounded(px(7.))
                            .border_1()
                            .border_color(Hsla { a: 0.48, ..accent }),
                    )
                })
        })
        .when(!flat && emphasis, |card| {
            card.child(
                rounded(div().absolute().inset_0())
                    .border_2()
                    .border_color(border),
            )
        })
}

#[allow(clippy::too_many_arguments)]
fn render_full_card(
    card: &StudyCard,
    ctx: &NodeRenderContext,
    dark: bool,
    style: ResolvedNodeTheme,
    centered_root: bool,
    shell: Div,
    interactions: &CardInteractions,
    editors: Option<(&Entity<InputState>, &Entity<InputState>)>,
) -> AnyElement {
    let item = ctx.item;
    let node_id = item.id;
    let zoom = ctx.zoom.max(0.05);
    let stripe = color(style.accent);
    let active_tag = interactions.active_tag.borrow();
    let title_color = color(style.text);
    let body_color = if dark {
        hsla(0.61, 0.14, 0.76, 1.0)
    } else {
        hsla(0.61, 0.14, 0.38, 1.0)
    };
    let muted_color = Hsla {
        a: 0.68,
        ..body_color
    };
    let pad_x = style.padding_x_px * zoom;
    let pad_y = style.padding_y_px * zoom;

    let primary_tag = card.tags.first().cloned();
    let on_citation = interactions.on_citation_click.clone();
    let on_fold = interactions.on_toggle_fold.clone();
    let on_tag_primary = interactions.on_tag_click.clone();

    let excerpt_el_id = ElementId::Name(SharedString::from(format!("study-excerpt-{node_id}")));
    let note_el_id = ElementId::Name(SharedString::from(format!("study-note-{node_id}")));

    let fold_el_id = ElementId::Name(SharedString::from(format!("study-fold-{node_id}")));

    // Keep citations together in the footer so each source has its own jump target.
    let header_tag = primary_tag.clone().filter(|_| editors.is_none());
    let extra_tags: Vec<(usize, String)> = card
        .tags
        .iter()
        .enumerate()
        .skip(usize::from(header_tag.is_some()))
        .map(|(ix, t)| (ix, t.clone()))
        .collect();
    let flags: Vec<_> = state_badges(ctx, dark, (9.0 * zoom).max(4.0)).collect();
    let show_fold = !centered_root && (ctx.has_branch_children() || item.collapsed);
    let visible_sources: Vec<_> = card
        .sources
        .iter()
        .enumerate()
        .filter(|(_, s)| !s.citation.trim().is_empty())
        .collect();
    let show_footer = !visible_sources.is_empty()
        || !extra_tags.is_empty()
        || !flags.is_empty()
        || item.is_focus_root
        || show_fold;

    shell
        .flex()
        .flex_col()
        .child(
            div()
                .px(px(pad_x))
                .py(px(pad_y))
                .flex()
                .flex_col()
                .gap(px((5.0 * zoom).max(1.5)))
                // Header row: crisp title + single delicate pastel category or page pill
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px((8.0 * zoom).max(2.0)))
                        .when(centered_root, |row| row.justify_center())
                        .child(
                            card_title(
                                card,
                                ctx,
                                editors.map(|(title, _)| title),
                                title_color,
                                FontWeight(f32::from(style.font_weight)),
                                style.font_size_px * zoom,
                                style.font_size_px * 1.28 * zoom,
                            )
                            .when(centered_root, |t| t.text_center()),
                        )
                        .when_some(header_tag, |row, tag| {
                            let is_active = active_tag.as_deref() == Some(tag.as_str());
                            let tag_owned = tag.clone();
                            let tag_id = ElementId::Name(SharedString::from(format!(
                                "study-tag-{node_id}-0"
                            )));
                            row.child(
                                ctx.nodrag(
                                    div()
                                        .id(tag_id)
                                        .flex_none()
                                        .px(px((6.5 * zoom).max(2.5)))
                                        .flex()
                                        .items_center()
                                        .h(px(17. * zoom))
                                        .rounded(px((5.0 * zoom).max(2.0)))
                                        .bg(if is_active {
                                            stripe
                                        } else {
                                            Hsla {
                                                a: if dark { 0.22 } else { 0.13 },
                                                ..stripe
                                            }
                                        })
                                        .text_size(px((9.5 * zoom).max(3.5)))
                                        .line_height(px((9.5 * zoom).max(3.5)))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(if is_active {
                                            hsla(0.0, 0.0, 1.0, 1.0)
                                        } else {
                                            stripe
                                        })
                                        .cursor_pointer()
                                        .on_click(move |_, window, cx| {
                                            on_tag_primary(tag_owned.clone(), window, cx);
                                        })
                                        .child(tag),
                                ),
                            )
                        }),
                )
                // Clean scannable bullet body (no nested box-in-box clutter)
                .when(!card.excerpt.is_empty(), |col| {
                    col.child(
                        div()
                            .min_w_0()
                            .text_size(px((11.0 * zoom).max(3.5)))
                            .line_height(px((15.5 * zoom).max(5.0)))
                            .text_color(body_color)
                            .child(ctx.selectable_text(excerpt_el_id, card.excerpt.clone())),
                    )
                })
                // Inline note editor or note text
                .when_some(editors, |col, (_, note)| {
                    col.child(
                        ctx.nodrag(
                            div()
                                .w_full()
                                .min_h(px(20.0))
                                .text_color(title_color)
                                .text_size(px((11.0 * zoom).max(10.0)))
                                .child(Input::new(note)),
                        ),
                    )
                })
                .when(editors.is_none() && !card.note.is_empty(), |col| {
                    col.child(
                        div()
                            .text_size(px((10.5 * zoom).max(3.5)))
                            .line_height(px((14.5 * zoom).max(4.5)))
                            .text_color(muted_color)
                            .child(ctx.selectable_text(note_el_id, card.note.clone())),
                    )
                })
                // Subtle footer only when needed (page link, extra tags, or fold pill)
                .when(show_footer, |col| {
                    col.child(
                        div()
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap(px((5.0 * zoom).max(1.5)))
                            .children(visible_sources.into_iter().map(|(ix, source)| {
                                let pid = source.passage_id.clone();
                                let on_cit = on_citation.clone();
                                ctx.nodrag(
                                    div()
                                        .id(SharedString::from(format!("study-cit-{node_id}-{ix}")))
                                        .px(px(5. * zoom))
                                        .flex()
                                        .items_center()
                                        .h(px(16. * zoom))
                                        .rounded_full()
                                        .bg(Hsla { a: 0.12, ..stripe })
                                        .text_size(px((9.5 * zoom).max(3.5)))
                                        .line_height(px((9.5 * zoom).max(3.5)))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(stripe)
                                        .cursor_pointer()
                                        .on_click(move |_, window, cx| {
                                            on_cit(pid.clone(), window, cx)
                                        })
                                        .child(source.citation.clone()),
                                )
                            }))
                            .children(flags)
                            .children(extra_tags.into_iter().map(|(ix, tag)| {
                                let is_active = active_tag.as_deref() == Some(tag.as_str());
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
                                        } else {
                                            Hsla {
                                                a: if dark { 0.18 } else { 0.10 },
                                                ..stripe
                                            }
                                        })
                                        .text_size(px((9.0 * zoom).max(3.5)))
                                        .line_height(px((9.0 * zoom).max(3.5)))
                                        .text_color(if is_active {
                                            hsla(0.0, 0.0, 1.0, 1.0)
                                        } else {
                                            stripe
                                        })
                                        .cursor_pointer()
                                        .on_click(move |_, window, cx| {
                                            on_tag(tag_owned.clone(), window, cx);
                                        })
                                        .child(tag),
                                )
                            }))
                            .when(item.is_focus_root, |row| {
                                row.child(
                                    div()
                                        .px(px((6.0 * zoom).max(2.0)))
                                        .py(px((1.5 * zoom).max(0.75)))
                                        .rounded(px(99.0))
                                        .bg(hsla(0.64, 0.70, 0.52, 1.0))
                                        .text_size(px((9.0 * zoom).max(3.5)))
                                        .line_height(px((9.0 * zoom).max(3.5)))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(hsla(0.0, 0.0, 1.0, 1.0))
                                        .child("FOCUSED"),
                                )
                            })
                            .when(show_fold, |row| {
                                row.child(
                                    div().ml_auto().child(
                                        ctx.nodrag(
                                            div()
                                                .id(fold_el_id)
                                                .px(px((5.5 * zoom).max(2.0)))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .min_w(px(20. * zoom))
                                                .h(px(16. * zoom))
                                                .line_height(px((9.5 * zoom).max(3.5)))
                                                .rounded_full()
                                                .bg(Hsla {
                                                    a: 0.12,
                                                    ..title_color
                                                })
                                                .text_size(px((9.5 * zoom).max(3.5)))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(muted_color)
                                                .cursor_pointer()
                                                .on_click(move |_, window, cx| {
                                                    on_fold(node_id, window, cx)
                                                })
                                                .when_else(
                                                    item.collapsed,
                                                    |d| {
                                                        d.child(format!(
                                                            "+{}",
                                                            item.collapsed_descendant_count.max(1)
                                                        ))
                                                    },
                                                    |d| {
                                                        d.child(
                                                            div()
                                                                .w(px(8. * zoom))
                                                                .h(px((1.5 * zoom).max(1.)))
                                                                .rounded_full()
                                                                .bg(muted_color),
                                                        )
                                                    },
                                                ),
                                        ),
                                    ),
                                )
                            }),
                    )
                }),
        )
        .into_any_element()
}

fn render_compact_card(
    card: &StudyCard,
    ctx: &NodeRenderContext,
    style: ResolvedNodeTheme,
    dark: bool,
    shell: Div,
) -> AnyElement {
    let item = ctx.item;

    // Abbreviated LODs use the exact screen bounds of the canonical card.
    let h = item.screen_size.height.max(1.0);
    let compact = item.lod == NodeLod::Compact;
    let font = if compact {
        (h * 0.23).clamp(7.0, 9.5)
    } else {
        (h * 0.42).clamp(5.5, 8.0)
    };
    let text = color(style.text);
    shell
        .h(px(h))
        .px(px((style.padding_x_px * ctx.zoom).max(4.0)))
        .flex()
        .items_center()
        .gap(px(4.0))
        .when(h >= 10.0, |row| {
            row.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_size(px(font))
                    .line_height(px(font * 1.18))
                    .font_weight(FontWeight(f32::from(style.font_weight)))
                    .text_color(text)
                    .child(card.title.clone()),
            )
            .when(compact, |row| row.children(state_badges(ctx, dark, 6.0)))
            .when(item.collapsed_descendant_count > 0 && h >= 18.0, |row| {
                row.child(
                    div()
                        .flex_none()
                        .px(px(4.0))
                        .rounded_full()
                        .bg(Hsla { a: 0.14, ..text })
                        .text_size(px(font))
                        .line_height(px(font))
                        .text_color(text)
                        .child(format!("+{}", item.collapsed_descendant_count)),
                )
            })
        })
        .into_any_element()
}

fn card_title(
    card: &StudyCard,
    ctx: &NodeRenderContext,
    editor: Option<&Entity<InputState>>,
    text: Hsla,
    weight: FontWeight,
    font: f32,
    line: f32,
) -> Div {
    div()
        .relative()
        .flex_1()
        .min_w_0()
        .text_size(px(font))
        .line_height(px(line))
        .font_weight(weight)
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
            .line_height(px(font))
            .font_weight(gpui_kit::FontWeight::BOLD)
            .whitespace_nowrap()
            .child(label)
    })
}

fn card_border(stripe: Hsla, ctx: &NodeRenderContext, default: Hsla) -> Hsla {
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
    } else {
        default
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
