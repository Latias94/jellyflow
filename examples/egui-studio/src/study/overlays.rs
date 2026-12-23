use super::*;
impl StudyScene {
    pub(super) fn show_overlays(&mut self, ctx: &Context, ui: &mut Ui, resp: &FlowCanvasResponse) {
        if self.canvas.is_content_offscreen(&self.store) {
            let center = pos2(
                resp.response.rect.center().x,
                resp.response.rect.top() + 18.0,
            );
            let clicked = egui::Area::new(ui.make_persistent_id("study-back-to-content"))
                .order(Order::Foreground)
                .fixed_pos(center)
                .pivot(Align2::CENTER_TOP)
                .constrain_to(resp.response.rect)
                .show(ctx, |ui| {
                    ui.add(egui::Button::new("Back to content").corner_radius(14))
                        .clicked()
                })
                .inner;
            if clicked {
                self.fit_layout(46.0, Some(ViewportTransition::FAST));
            }
        }
        if let Some(menu) = resp.context_menu() {
            let pos = resp.response.rect.min + vec2(menu.view_pos.x, menu.view_pos.y);
            let card = match menu.target {
                HitTarget::Node(id) | HitTarget::Resize(id, _) | HitTarget::Connect(id, _) => self
                    .store
                    .graph()
                    .nodes
                    .get(&id)
                    .map(|n| (id, n.data.title.clone())),
                _ => None,
            };
            self.context_menu = Some(StudyMenu {
                popup: crate::CanvasMenu { request: menu, pos },
                card,
            });
        }

        // Dismiss actions for a renamed card while allowing unrelated document edits.
        self.context_menu = self.context_menu.take().filter(|menu| {
            menu.popup.valid(&self.store)
                && menu.card.as_ref().is_none_or(|(id, title)| {
                    self.store
                        .graph()
                        .nodes
                        .get(id)
                        .is_some_and(|node| node.data.title == *title)
                })
        });
        if let Some(open) = &self.context_menu {
            let crate::CanvasMenu { request: menu, pos } = open.popup;
            let card_id = open.card.as_ref().map(|(id, _)| *id);
            let mut close = false;
            egui::Area::new(ui.make_persistent_id("study-context-menu"))
                .order(Order::Foreground)
                .fixed_pos(pos)
                .show(ctx, |ui| {
                    egui::Frame::popup(ui.style()).show(ui, |ui| {
                        ui.set_min_width(150.0);
                        match card_id {
                            Some(nid) => {
                                let Some(card) = self.store.graph().nodes.get(&nid) else {
                                    close = true;
                                    return;
                                };
                                let editable = !card.is_container && !card.data.is_frame;
                                if editable && ui.button("Connect (L)").clicked() {
                                    self.cancel_peek();
                                    if self.canvas.begin_connect_from_node(&self.store, nid, None) {
                                        self.status = "Connecting: click a target card to link, or press Esc to cancel.".into();
                                    }
                                    close = true;
                                }
                                if editable && ui.button("Rename (F2)").clicked() {
                                    self.start_rename(nid);
                                    close = true;
                                }
                                if editable
                                    && ui
                                        .button("Toggle Fold (F)")
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .clicked()
                                {
                                    self.toggle_fold(nid);
                                    close = true;
                                }
                                if editable && ui.button("Focus Subtree").clicked() {
                                    self.canvas.set_focus_root(&self.store, Some(nid));
                                    self.refresh_fold_layout();
                                    self.fit_layout(48.0, Some(ViewportTransition::millis(220)));
                                    close = true;
                                }
                                if ui.button("Exit Focus").clicked() {
                                    self.canvas.set_focus_root(&self.store, None);
                                    self.refresh_fold_layout();
                                    close = true;
                                }
                            }
                            None => {
                                if self.topics
                                    && self.canvas.engine.view().focus_root().is_none()
                                    && ui.button("Add Topic Here").clicked()
                                {
                                    let mut node = StudyCard::topic("New topic");
                                    node.pos = menu.canvas_pos;
                                    node.sizing = NodeSizing::fixed_size(self.note_size());
                                    if let Ok(id) = self.store.add_node(node) {
                                        self.canvas.select_node(&self.store, Some(id));
                                        self.start_rename(id);
                                    }
                                    close = true;
                                }
                                if !self.topics
                                    && self.canvas.engine.view().focus_root().is_none()
                                    && ui.button("Add Study Card Here").clicked()
                                {
                                    let node = Node::new(
                                        "note",
                                        menu.canvas_pos,
                                        StudyCard {
                                            title: "New Synthesis Card".to_owned(),
                                            citation: "Draft".to_owned(),
                                            excerpt:
                                                "Double-click or press F2 to rename this card."
                                                    .to_owned(),
                                            tags: vec!["Note".to_owned()],
                                            accent: StudyAccent::Cyan,
                                            is_frame: false,
                                        },
                                    )
                                    .with_sizing(NodeSizing::fixed_width(220.0));
                                    let _ = self.store.add_node(node);
                                    self.canvas.engine.sync(&self.store);
                                    close = true;
                                }
                                if ui.button("Fit View").clicked() {
                                    self.fit_layout(48.0, Some(ViewportTransition::millis(220)));
                                    close = true;
                                }
                            }
                        }
                        if ui.button("Close").clicked() {
                            close = true;
                        }
                    });
                });
            if close {
                self.context_menu = None;
            }
        }
    }
}
