use super::*;
pub(super) fn render_card(kind: WorkspaceKind, card: &Card, ctx: &NodeRenderContext) -> Div {
    let z = ctx.zoom;
    let u = |v: f32| px(v * z);
    let (face, c, id) = (card.face, card.color, ctx.item.id);
    let mut base = div()
        .w_full()
        .when(face != Face::Letters, |d| d.h_full())
        .relative()
        .flex()
        .flex_col()
        .rounded(u(11.))
        .text_color(rgb(INK));
    if face == Face::Zone {
        return base;
    }
    if face == Face::Lane {
        return base
            .bg(tint(c, 11))
            .border_1()
            .border_color(tint(c, 46))
            .overflow_hidden()
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(u(40.))
                    .bg(rgb(c))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(u(17.))
                    .line_height(u(17.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(0xffffff))
                    .child(card.body.clone()),
            )
            .child(
                div()
                    .ml(u(56.))
                    .when_else(c == TEAL, |d| d.absolute().bottom(u(8.)), |d| d.mt(u(9.)))
                    .text_size(u(14.))
                    .line_height(u(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(tint(c, 185))
                    .child(card.title),
            );
    }
    let large = kind == ArgumentFlow;
    if face == Face::Panel {
        return base
            .bg(tint(c, 13))
            .border_1()
            .border_color(tint(c, 56))
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .items_center()
                    .px(u(14.))
                    .h(u(36.))
                    .bg(rgb(c))
                    .text_size(u(if large { 16. } else { 13. }))
                    .line_height(u(if large { 16. } else { 13. }))
                    .text_color(rgb(0xffffff))
                    .font_weight(FontWeight::BOLD)
                    .child(card.title),
            );
    }
    let halo = matches!(face, Face::Hub | Face::Gold | Face::Breakthrough);
    let year = matches!(face, Face::Milestone | Face::Breakthrough);
    let edge = if face == Face::Gold { 0xd39520 } else { c };
    let glow = |blur, spread, alpha| gpui_kit::BoxShadow {
        inset: false,
        color: tint(edge, alpha),
        offset: gpui_kit::point(px(0.), u(2.)),
        blur_radius: u(blur),
        spread_radius: u(spread),
    };
    base = base
        .opacity(if ctx.emphasis() == NodeEmphasis::Dimmed {
            0.3
        } else {
            1.
        })
        .bg(rgb(if face == Face::Gold {
            0xfffaeb
        } else {
            0xffffff
        }))
        .border(u(if halo { 1.5 } else { 1. }))
        .border_color(tint(edge, if halo { 220 } else { 65 }))
        .shadow_2xs()
        .when(halo, |d| {
            d.shadow(vec![glow(8., 1., 48), glow(24., 3., 42)])
        })
        .when(matches!(face, Face::Gold | Face::Breakthrough), |d| {
            d.child(
                div()
                    .absolute()
                    .inset(u(3.))
                    .rounded(u(8.))
                    .border(u(1.))
                    .border_color(tint(edge, 195)),
            )
        })
        .when(matches!(face, Face::Topic | Face::Claim), |d| {
            d.rounded_full()
                .bg(rgb(0xffffff))
                .border_color(tint(c, 125))
                .child(div().absolute().inset_0().rounded_full().bg(tint(c, 25)))
        })
        .when(ctx.item.selected || ctx.item.hovered, |d| {
            d.border_color(rgb(c)).child(
                div()
                    .absolute()
                    .inset(u(-2.))
                    .when_else(
                        matches!(face, Face::Topic | Face::Claim),
                        |d| d.rounded_full(),
                        |d| d.rounded(u(13.)),
                    )
                    .border_1()
                    .border_color(tint(c, 175)),
            )
        });
    if face == Face::Paper {
        base = base.overflow_hidden().child(matrix::ribbon(c, z));
    }
    if year {
        base = base.child(
            div()
                .flex_none()
                .rounded_t(u(10.))
                .bg(rgb(c))
                .px(u(12.))
                .h(u(27.))
                .flex()
                .items_center()
                .text_color(rgb(0xffffff))
                .font_features(tabular())
                .text_size(u(15.))
                .line_height(u(15.))
                .font_weight(FontWeight::BOLD)
                .child(card.body.clone()),
        );
    }
    let text = |key: &str, value: String| {
        ctx.selectable_text(SharedString::from(format!("{key}-{id}")), value)
    };
    let tags = div()
        .flex()
        .gap(u(4.))
        .children(card.tags.iter().map(|&tag| {
            div()
                .rounded_full()
                .px(u(6.))
                .h(u(19.))
                .flex()
                .items_center()
                .bg(tint(c, 23))
                .text_color(rgb(c))
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(u(if large { 12. } else { 11. }))
                .line_height(u(if large { 12. } else { 11. }))
                .child(tag)
        }));
    let mut body = div().flex().flex_col().min_w_0().gap(u(6.));
    if !year && !card.body.is_empty() {
        body = body.child(
            div()
                .text_size(u(if large { 15. } else { 13. }))
                .line_height(u(if large { 19. } else { 17. }))
                .text_color(rgb(MUTED))
                .child(text("body", card.body.clone())),
        );
    }
    if !card.tags.is_empty() {
        body = body.child(tags);
    }
    let title = div()
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(u(if large {
            18.
        } else if halo || face == Face::Chapter {
            17.
        } else {
            15.
        }))
        .line_height(u(if matches!(face, Face::Topic | Face::Claim) {
            15.
        } else if large {
            22.
        } else {
            19.
        }))
        .text_color(rgb(if halo || face == Face::Topic { c } else { INK }))
        .child(text("title", card.title.to_owned()));
    let mut content = div()
        .w_full()
        .flex()
        .flex_col()
        .justify_center()
        .gap(u(6.))
        .px(u(if year { 9. } else { 14. }))
        .when_else(face == Face::Letters, |d| d.py(u(14.)), |d| d.flex_1());
    if face == Face::Chapter || face == Face::Paper {
        let cover = face == Face::Chapter;
        content = content.child(
            div()
                .flex()
                .items_center()
                .gap(u(9.))
                .child(
                    div()
                        .flex_none()
                        .w(u(if cover { 32. } else { 21. }))
                        .h(u(if cover { 40. } else { 26. }))
                        .rounded(u(3.))
                        .bg(rgb(c))
                        .border_l(u(3.))
                        .border_color(tint(INK, 95))
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(u(3.))
                        .when_else(
                            cover,
                            |d| d.text_size(u(15.)).text_color(rgb(0xffffff)).child("04"),
                            |d| {
                                d.children(
                                    [10., 10., 6.]
                                        .map(|w| div().w(u(w)).h(u(1.5)).bg(rgb(0xffffff))),
                                )
                            },
                        ),
                )
                .text_size(u(12.))
                .line_height(u(12.))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(c))
                .child(if cover {
                    "COGNITIVE SCIENCE"
                } else {
                    "SOURCE PAPER"
                }),
        );
    }
    content = content.child(title);
    if face == Face::Letters {
        content = content.child(
            div()
                .flex()
                .gap(u(10.))
                .items_center()
                .child(body.flex_1())
                .child(tree::letter_grid(z).flex_none()),
        );
    } else if (!year && !card.body.is_empty()) || !card.tags.is_empty() {
        content = content.child(body);
    }
    base.child(content)
}

pub(crate) fn zoom_symbol(plus: bool, ink: Hsla) -> Div {
    div()
        .relative()
        .size(px(12.))
        .flex()
        .items_center()
        .justify_center()
        .child(div().w_full().h(px(1.8)).rounded_full().bg(ink))
        .when(plus, |d| {
            d.child(div().absolute().w(px(1.8)).h_full().rounded_full().bg(ink))
        })
}

pub(crate) fn branch_tip(item: &jellyflow::NodeLayoutItem, visible: Option<usize>) -> Div {
    if !item.has_branch_children && !item.collapsed {
        return div();
    }
    let text = if item.collapsed {
        format!(
            "Expand branch · +{} hidden",
            item.collapsed_descendant_count.max(1)
        )
    } else if let Some(count) = visible {
        format!(
            "Collapse branch · {count} {}",
            if count == 1 { "item" } else { "items" }
        )
    } else {
        "Collapse branch".into()
    };
    div()
        .flex()
        .items_center()
        .h(px(30.))
        .px(px(11.))
        .rounded(px(8.))
        .bg(rgb(0x213a37))
        .shadow_sm()
        .text_color(rgb(0xffffff))
        .text_size(px(12.))
        .line_height(px(12.))
        .font_weight(FontWeight::SEMIBOLD)
        .whitespace_nowrap()
        .child(text)
}

pub(super) fn star(zoom: f32) -> impl IntoElement {
    gpui_kit::canvas(
        |_, _, _| (),
        |b, _, window, _| {
            let mut path = PathBuilder::fill();
            let radius = b.size.width * 0.5;
            let center = b.center();
            for i in 0..10 {
                let angle = i as f32 * std::f32::consts::PI / 5.;
                let r = if i % 2 == 0 { radius } else { radius * 0.46 };
                let point = gpui_kit::point(center.x + r * angle.sin(), center.y - r * angle.cos());
                if i == 0 {
                    path.move_to(point);
                } else {
                    path.line_to(point);
                }
            }
            path.close();
            if let Ok(path) = path.build() {
                window.paint_path(path, rgb(0x74450a));
            }
        },
    )
    .size(px(21. * zoom))
}

pub(super) const FOLD_SLOT: u32 = 1;
pub(super) fn render_adornments(
    kind: WorkspaceKind,
    hovered: bool,
    card: &Card,
    item: &jellyflow::NodeLayoutItem,
    zoom: f32,
    hull_top_right: Option<ViewPoint>,
) -> Vec<NodeAdornment> {
    let c = card.color;
    let u = |n: f32| px(n * zoom);
    let badge = div()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .font_weight(FontWeight::BOLD)
        .shadow_xs();
    let (placement, layer, interactive, element) = if kind == ExtractionTree
        && (item.has_branch_children || item.collapsed)
    {
        if !item.accepts_adornments() {
            return Vec::new();
        }
        (
            AdornmentPlacement::right_center(),
            NodeLayer::Foreground,
            true,
            badge
                .relative()
                .border_1()
                .cursor_pointer()
                .when(hovered, |d| {
                    d.shadow(vec![gpui_kit::BoxShadow {
                        inset: false,
                        color: tint(c, 48),
                        offset: gpui_kit::point(px(0.), px(0.)),
                        blur_radius: px(0.),
                        spread_radius: px(3.),
                    }])
                })
                .when_else(
                    item.collapsed,
                    |d| {
                        d.min_w(px(26.))
                            .h(px(26.))
                            .px(px(6.))
                            .bg(rgb(c))
                            .border_color(rgb(if hovered { 0xffffff } else { c }))
                            .text_color(rgb(0xffffff))
                            .line_height(px(12.))
                            .text_size(px(12.))
                            .child(format!("+{}", item.collapsed_descendant_count.max(1)))
                    },
                    |d| {
                        d.size(px(26.))
                            .bg(rgb(0xffffff))
                            .border_color(tint(c, if hovered { 255 } else { 155 }))
                            .when(hovered, |d| {
                                d.child(div().absolute().inset_0().rounded_full().bg(tint(c, 28)))
                            })
                            .child(div().w(px(9.)).h(px(1.8)).rounded_full().bg(rgb(c)))
                    },
                ),
        )
    } else if card.face == Face::Zone {
        let placement = hull_top_right.map_or_else(
            || AdornmentPlacement::side((0.86, 0.), (0.5, 0.5)),
            |point| {
                let origin = item.screen_top_left;
                AdornmentPlacement::side((0., 0.), (0.5, 0.5))
                    .with_offset_px(ViewPoint::new(point.x - origin.x, point.y - origin.y))
            },
        );
        (
            placement,
            NodeLayer::Backdrop,
            false,
            badge
                .px(u(15.))
                .h(u(30.))
                .bg(rgb(c))
                .text_color(rgb(0xffffff))
                .text_size(u(14.))
                .line_height(u(14.))
                .child(card.title),
        )
    } else if card.face == Face::Breakthrough {
        (
            AdornmentPlacement::top_right(),
            NodeLayer::Foreground,
            false,
            badge
                .size(u(32.))
                .bg(rgb(0xffcf50))
                .border_2()
                .border_color(rgb(0xffffff))
                .child(star(zoom)),
        )
    } else {
        return vec![];
    };
    vec![NodeAdornment {
        role: Default::default(),
        slot: FOLD_SLOT,
        placement,
        layer,
        interactive,
        element: element.into_any_element(),
    }]
}
