use super::rename::EditorState;
use super::*;

trait FoldBadgeVisibility {
    fn shows_fold_badge(&self) -> bool;
}

impl FoldBadgeVisibility for jellyflow::NodeLayoutItem {
    fn shows_fold_badge(&self) -> bool {
        self.accepts_adornments() && self.fold_badge_count().is_some()
    }
}

#[derive(Default)]
pub(super) struct CardEvents {
    pub clicked_tag: Option<String>,
    pub hovered_fold: Option<(NodeId, Rect)>,
    pub clicked_fold: Option<NodeId>,
    pub editor: EditorState,
}

pub(super) struct CardRenderer<'a> {
    pub theme: &'a MindmapTheme,
    pub palette: &'a RefCell<BranchPaletteCache>,
    pub dark: bool,
    pub topics: bool,
    pub active_layout: BranchLayoutMode,
    pub active_tag: Option<&'a str>,
    pub ime: ImeState,
    pub rename: &'a mut Option<Rename>,
}
impl CardRenderer<'_> {
    pub(super) fn draw(
        &mut self,
        ui: &mut Ui,
        store: &StudyStore,
        nc: &mut NodeRenderContext<'_>,
        events: &mut CardEvents,
    ) {
        let ime = self.ime;
        let composing = ime.blocked;
        let theme = self.theme;
        let dark = self.dark;
        let rename = &mut self.rename;
        let Some(node) = store.graph().nodes.get(&nc.item.id) else {
            return;
        };
        let card = &node.data;
        nc.set_accessible_label(if card.citation.is_empty() {
            card.title.clone()
        } else {
            format!("{} ({})", card.title, card.citation)
        });
        let zoom = nc.zoom;
        let dimmed = nc.emphasis() == NodeEmphasis::Dimmed && !nc.item.selected;
        let alpha = if nc.is_editing() {
            1.0
        } else if dimmed {
            0.36
        } else if nc.is_muted() {
            0.48
        } else {
            1.0
        };

        if card.is_frame || nc.item.is_container {
            let accent = card.accent.color(dark);
            let size = vec2(
                nc.item.screen_size.width.max(60.0),
                nc.item.screen_size.height.max(40.0),
            );
            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
            let fill = card.accent.tint(dark).gamma_multiply(alpha);
            let stroke = Stroke::new(
                if nc.item.selected { 2.0 } else { 1.0 },
                accent.gamma_multiply(alpha * 0.72),
            );
            ui.painter().rect(
                rect,
                nc.scale_clamped(12.0, 4.0, 16.0) as u8,
                fill,
                stroke,
                StrokeKind::Inside,
            );
            ui.painter()
                .with_clip_rect(rect.shrink2(vec2(4.0, 0.0)))
                .text(
                    rect.left_top() + vec2(12.0 * zoom, 10.0 * zoom),
                    Align2::LEFT_TOP,
                    &card.title,
                    FontId::proportional((12.0 * zoom).max(7.0)),
                    accent.gamma_multiply(alpha),
                );
            return;
        }

        let style = styles::node_style(self.palette, theme, store, node.id, self.active_layout);
        let accent = color(style.accent);
        let surface = color(style.fill).gamma_multiply(alpha);
        let text_col = color(style.text).gamma_multiply(alpha);
        let muted_col = if style.fill == theme.palette.root_fill {
            text_col.gamma_multiply(0.85)
        } else {
            color(theme.palette.text_secondary).gamma_multiply(alpha)
        };
        let border_col = if nc.item.selected || nc.item.hovered {
            accent
        } else {
            color(style.border)
        }
        .gamma_multiply(alpha);
        let title_size = (style.font_size_px * zoom).max(5.0);
        let mut edit_title = |ui: &mut Ui, nc: &mut NodeRenderContext<'_>, rect: Rect| {
            let Some(session) = rename.as_mut().filter(|s| s.edit.target() == nc.id()) else {
                return;
            };
            // Removing the recovery banner changes auto IDs on the next frame.
            let id = egui::Id::unique(("study-rename", session.edit.document(), nc.id()));
            if ime.active && session.before_preedit.is_none() {
                session.before_preedit = Some(session.edit.draft().clone());
            }
            let edit = ui.put(
                rect,
                TextEdit::singleline(session.edit.draft_mut())
                    .id(id)
                    .font(FontId::proportional(title_size.max(10.0)))
                    .desired_width(rect.width()),
            );
            nc.nodrag_response(&edit);
            if !ui.is_sizing_pass() {
                events.editor = EditorState::Mounted;
                session.finish_ime(ui.ctx(), id, ime);
                if session.needs_focus {
                    edit.request_focus();
                    session.needs_focus = false;
                } else if composing && !edit.has_focus() {
                    if ui.input(|i| {
                        i.focused && (i.key_pressed(Key::Enter) || i.key_pressed(Key::Escape))
                    }) {
                        edit.request_focus();
                        session.needs_focus = true;
                    } else {
                        events.editor = EditorState::Blurred;
                    }
                } else if !edit.has_focus() && !composing {
                    events.editor = if ui.input(|i| i.key_pressed(Key::Escape)) {
                        EditorState::Cancel
                    } else {
                        EditorState::Blurred
                    };
                } else if !composing && ui.input(|i| i.key_pressed(Key::Escape)) {
                    events.editor = EditorState::Cancel;
                }
            }
        };

        if self.topics || style.shape != NodeShape::Card {
            let width = nc.item.screen_size.width;
            let pad = vec2(style.padding_x_px, style.padding_y_px) * zoom;
            let badge_width = if nc.item.collapsed { 30.0 } else { 20.0 } * zoom;
            let fold = nc.item.shows_fold_badge() && width > 2.0 * pad.x + badge_width;
            let badge = if fold { badge_width } else { 0.0 };
            let available = (width - 2.0 * pad.x - badge).max(1.0);
            let title = ui.painter().layout(
                card.title.clone(),
                FontId::proportional(title_size),
                text_col,
                available,
            );
            let height = if nc.item.accepts_canonical_measurement()
                && node.sizing.height.fixed_value().is_none()
            {
                title.size().y + 2.0 * pad.y
            } else {
                nc.item.screen_size.height
            };
            let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
            if !matches!(style.shape, NodeShape::Underline | NodeShape::Borderless) {
                let radius = if style.shape == NodeShape::Pill {
                    height * 0.5
                } else {
                    style.radius_px * zoom
                };
                nc.chrome_hint.corner_radius = Some(radius.round());
                let stroke = if nc.item.selected {
                    2.0
                } else {
                    style.border_width_px * zoom
                };
                ui.painter().rect(
                    rect,
                    radius.round() as u8,
                    surface,
                    Stroke::new(stroke, border_col),
                    StrokeKind::Inside,
                );
                if style.shape == NodeShape::Card {
                    let inset = style.padding_x_px * zoom;
                    ui.painter().hline(
                        rect.left() + inset..=rect.right() - inset,
                        rect.top() + 4.0 * zoom,
                        Stroke::new(2.5 * zoom, accent.gamma_multiply(alpha)),
                    );
                }
            } else {
                let highlighted = nc.item.selected || nc.item.hovered || nc.is_drop_target();
                let underline = theme.resolve_fallback_underline(
                    &style,
                    nc.item.has_structural_underline,
                    jellyflow::ViewRect::new(
                        jellyflow::ViewPoint::new(rect.left(), rect.top()),
                        ViewSize::new(rect.width(), rect.height()),
                    ),
                    zoom,
                    node.branch_connector.and_then(|c| c.attachment),
                );
                styles::paint_flat_card(
                    ui.painter(),
                    rect,
                    nc.item.lod,
                    accent,
                    highlighted,
                    underline,
                    alpha,
                );
            }
            if nc.item.lod == NodeLod::Overview {
                return;
            }
            let content = Rect::from_min_size(
                rect.min + pad,
                vec2(available, (height - 2.0 * pad.y).max(1.0)),
            );
            if nc.is_editing() {
                edit_title(ui, nc, content);
            } else {
                ui.painter().with_clip_rect(content).galley(
                    content.center() - title.size() * 0.5,
                    title,
                    text_col,
                );
            }
            if fold {
                let hidden = nc
                    .item
                    .collapsed
                    .then_some(nc.item.collapsed_descendant_count);
                let width = if hidden.is_some() { 26. } else { 17. };
                let center = pos2(rect.right() - pad.x - badge * 0.5, rect.center().y);
                let hit = Rect::from_center_size(center, vec2(width, 17.) * zoom);
                let response = ui
                    .interact(fold_hit(hit), ui.scope_id().with("fold"), Sense::click())
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                nc.nodrag_response(&response);
                if response.hovered() {
                    events.hovered_fold = Some((nc.id(), hit));
                }
                ui.painter().add(crate::fold_mark(
                    ui.painter(),
                    hit,
                    accent,
                    hidden,
                    response.hovered(),
                ));
                if response.clicked() {
                    events.clicked_fold = Some(nc.id());
                }
            }
            return;
        }

        match nc.item.lod {
            NodeLod::Overview => {
                let size = vec2(
                    nc.item.screen_size.width.max(10.0),
                    nc.item.screen_size.height.max(8.0),
                );
                let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                ui.painter()
                    .rect_filled(rect, 3, accent.gamma_multiply(alpha * 0.9));
            }
            NodeLod::Compact => {
                let size = vec2(
                    nc.item.screen_size.width.max(40.0),
                    nc.item.screen_size.height.max(18.0),
                );
                let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                ui.painter().rect(
                    rect,
                    5,
                    surface,
                    Stroke::new(if nc.item.selected { 1.8 } else { 1.0 }, border_col),
                    StrokeKind::Inside,
                );
                ui.painter()
                    .with_clip_rect(rect.shrink2(vec2(4.0, 0.0)))
                    .text(
                        pos2(rect.left() + 11.0, rect.center().y),
                        Align2::LEFT_CENTER,
                        &card.title,
                        FontId::proportional((rect.height() * 0.34).clamp(7.0, 10.5)),
                        text_col,
                    );
            }
            NodeLod::Full => {
                let w = nc.item.screen_size.width.max(120.0 * zoom);
                let pad_x = (style.padding_x_px * zoom).round().max(3.0);
                let pad_y = (style.padding_y_px * zoom).round().max(3.0);
                let radius = (style.radius_px * zoom).round() as u8;
                nc.chrome_hint.corner_radius = Some(f32::from(radius));
                egui::Frame::new()
                    .fill(surface)
                    .stroke(Stroke::new(
                        if nc.item.selected { 2.0 } else { 1.0 },
                        border_col,
                    ))
                    .corner_radius(radius)
                    .inner_margin(egui::Margin::symmetric(pad_x as i8, pad_y as i8))
                    .show(ui, |ui| {
                        ui.set_width((w - (pad_x + 1.0) * 2.0).max(40.0));
                        // Inset rounded accent pill (zero corner bleed).
                        let (bar_rect, _) = ui.allocate_exact_size(
                            vec2(ui.available_width(), (3.5 * zoom).max(2.0)),
                            Sense::hover(),
                        );
                        ui.painter()
                            .rect_filled(bar_rect, 2, accent.gamma_multiply(alpha));
                        ui.add_space((4.0 * zoom).max(1.5));

                        if nc.is_editing() {
                            let (rect, _) = ui.allocate_exact_size(
                                vec2(ui.available_width(), title_size * 1.5),
                                Sense::hover(),
                            );
                            edit_title(ui, nc, rect);
                        } else {
                            ui.horizontal_wrapped(|ui| {
                                nc.label(
                                    ui,
                                    RichText::new(&card.title)
                                        .size(title_size)
                                        .strong()
                                        .color(text_col),
                                );
                                if !card.citation.is_empty() {
                                    nc.label(
                                        ui,
                                        RichText::new(&card.citation)
                                            .size((9.0 * zoom).max(4.5))
                                            .color(muted_col),
                                    );
                                }
                            });
                        }

                        if !card.excerpt.is_empty() {
                            ui.add_space((3.0 * zoom).max(1.0));
                            egui::Frame::new()
                                .fill(accent.gamma_multiply(alpha * 0.10))
                                .corner_radius((5.0 * zoom).clamp(2.0, 8.0) as u8)
                                .inner_margin((6.0 * zoom).max(2.0))
                                .show(ui, |ui| {
                                    nc.selectable_text(
                                        ui,
                                        RichText::new(&card.excerpt)
                                            .size((10.5 * zoom).max(4.5))
                                            .color(muted_col),
                                    );
                                });
                        }

                        ui.add_space((4.0 * zoom).max(1.5));
                        ui.horizontal_wrapped(|ui| {
                            if nc.is_muted() {
                                nc.label(
                                    ui,
                                    RichText::new("MUTED")
                                        .size((8.5 * zoom).max(5.0))
                                        .strong()
                                        .color(Color32::from_rgb(245, 170, 68)),
                                );
                            }
                            if nc.is_locked() {
                                nc.label(
                                    ui,
                                    RichText::new("LOCKED")
                                        .size((8.5 * zoom).max(5.0))
                                        .strong()
                                        .color(Color32::from_rgb(122, 166, 255)),
                                );
                            }
                            for tag in &card.tags {
                                let is_on = self.active_tag == Some(tag.as_str());
                                let btn = egui::Button::new(
                                    RichText::new(format!("#{tag}"))
                                        .size((9.0 * zoom).max(5.0))
                                        .color(if is_on {
                                            if accent.intensity() > 0.55 {
                                                Color32::from_rgb(16, 20, 28)
                                            } else {
                                                Color32::WHITE
                                            }
                                        } else {
                                            color(theme.palette.text_secondary)
                                        }),
                                )
                                .corner_radius(10)
                                .fill(if is_on {
                                    accent
                                } else if dark {
                                    Color32::from_rgb(46, 52, 66)
                                } else {
                                    Color32::from_rgb(236, 240, 248)
                                });
                                let tag_resp = ui.add(btn);
                                nc.nodrag_response(&tag_resp);
                                if tag_resp.clicked() {
                                    events.clicked_tag = Some(tag.clone());
                                }
                            }
                            if nc.item.shows_fold_badge() {
                                let hidden = nc
                                    .item
                                    .collapsed
                                    .then_some(nc.item.collapsed_descendant_count);
                                let width = if hidden.is_some() { 32. } else { 18. };
                                let (hit, _) =
                                    ui.allocate_exact_size(vec2(width, 18.) * zoom, Sense::hover());
                                let fold_resp = ui
                                    .interact(
                                        fold_hit(hit),
                                        ui.scope_id().with("fold"),
                                        Sense::click(),
                                    )
                                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                                nc.nodrag_response(&fold_resp);
                                if fold_resp.hovered() {
                                    events.hovered_fold = Some((nc.id(), hit));
                                }
                                ui.painter().add(crate::fold_mark(
                                    ui.painter(),
                                    hit,
                                    accent,
                                    hidden,
                                    fold_resp.hovered(),
                                ));
                                if fold_resp.clicked() {
                                    events.clicked_fold = Some(nc.item.id);
                                }
                            }
                        });
                    });
            }
        }
    }
}
fn fold_hit(rect: Rect) -> Rect {
    Rect::from_center_size(rect.center(), rect.size().max(vec2(28., 28.)))
}
