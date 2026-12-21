use super::*;
impl StudyScene {
    pub fn ui_toolbar(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 5.;
            let presets = egui::ComboBox::from_id_salt("study-preset")
                .selected_text(self.preset.label())
                .show_ui(ui, |ui| {
                    for preset in Preset::ALL {
                        if ui.selectable_label(self.preset == preset, preset.label()).clicked() {
                            self.set_preset(preset);
                        }
                    }
                });
            // Opening the popup blurs the editor one click before a preset is chosen.
            if presets.response.clicked() {
                self.suspend_rename();
            }
            for (label, mode) in StudyLayoutMode::tree_modes().into_iter()
                .chain([("Shoal DAG", StudyLayoutMode::Shoal)]) {
                if ui
                    .selectable_label(self.layout_mode == mode, label)
                    .clicked()
                {
                    self.apply_layout(mode);
                }
            }
            ui.separator();
            let card_resp = ui
                .add(egui::Button::new("+ Card").sense(Sense::click_and_drag()))
                .on_hover_text(
                    "Click to collect reading notes under the selected topic, or drag to place a note",
                );
            if card_resp.drag_started() {
                self.canvas.begin_external_drag(ExternalDragPayload::new(
                    EXCERPT,
                    "Reading note",
                ));
            } else if card_resp.clicked() {
                self.spawn_quick_card();
            }
            if ui
                .button("Add Summary")
                .on_hover_text("Summarize adjacent siblings (Ctrl/Cmd+Shift+S or Shift+S)")
                .clicked()
            {
                self.add_summary();
            }
            if ui.add_enabled(self.canvas.engine.view().focus_root().is_none(),egui::Button::new("Wrap Selection"))
                .on_hover_text("Create a shared parent for selected branches")
                .on_disabled_hover_text("Exit focus before creating a new root")
                .clicked()
            {
                self.wrap_selection();
            }
            if ui
                .button("Subtree Connector")
                .on_hover_text("Cycle subtree connectors (Ctrl/Cmd+Shift+B or Shift+C)")
                .clicked()
            {
                self.cycle_connector();
            }
            for (label, redo, enabled) in [("Undo", false, self.store.can_undo()), ("Redo", true, self.store.can_redo())] {
                let response = ui.add_enabled(enabled, egui::Button::new(label));
                if response.clicked() {
                    self.history(redo);
                } else if !enabled && response.contains_pointer() && ui.input(|i| i.pointer.primary_pressed()) {
                    // Keep a draft when the pointer press blurs the editor beside disabled history.
                    self.suspend_rename();
                }
            }
            if ui.button("Fit").clicked() {
                self.fit_layout(48.0, Some(ViewportTransition::millis(220)));
            }
            ui.add_enabled_ui(self.canvas.can_navigate_back(), |ui| {
                if ui
                    .button("Back")
                    .on_hover_text("Camera Back (Alt+Left)")
                    .clicked()
                {
                    self.reveal_return.clear();
                    self.canvas
                        .navigate_back(Some(ViewportTransition::millis(220)));
                }
            });
            ui.add_enabled_ui(self.canvas.can_navigate_forward(), |ui| {
                if ui
                    .button("Forward")
                    .on_hover_text("Camera Forward (Alt+Right)")
                    .clicked()
                {
                    self.reveal_return.clear();
                    self.canvas
                        .navigate_forward(Some(ViewportTransition::millis(220)));
                }
            });
            self.bookmark_controls(ui);
            ui.separator();
            self.search_box(ui);
            ui.separator();
            let zoom_pct = (self.canvas.engine.viewport().zoom * 100.0).round() as i32;
            ui.label(
                RichText::new(format!(
                    "{:?} · {zoom_pct}%",
                    self.lod()
                ))
                .monospace()
                .weak(),
            );
        });
    }

    fn bookmark_controls(&mut self, ui: &mut Ui) {
        if self.canvas.engine.document_key() != Some(self.store.document_key()) {
            self.canvas.engine.sync(&self.store);
        }
        if ui.button("+ Bookmark").clicked() {
            let mut idx = self.canvas.bookmarks().len() + 1;
            while self.canvas.bookmark(&format!("View {idx}")).is_some() {
                idx += 1;
            }
            self.canvas.save_bookmark(format!("View {idx}"));
            self.status = format!("Saved camera bookmark View {idx}.");
        }
        if !self.canvas.bookmarks().is_empty() {
            ui.menu_button("Bookmarks", |ui| {
                let mut action = None;
                for bookmark in self.canvas.bookmarks() {
                    ui.horizontal(|ui| {
                        if ui.button(format!("Jump {}", bookmark.name)).clicked() {
                            action = Some((bookmark.name.clone(), false));
                        }
                        if ui.small_button("Remove").clicked() {
                            action = Some((bookmark.name.clone(), true));
                        }
                    });
                }
                if let Some((name, remove)) = action {
                    if remove {
                        self.canvas.remove_bookmark(&name);
                    } else {
                        self.reveal_return.clear();
                        self.canvas.goto_bookmark(
                            &self.store,
                            &name,
                            Some(ViewportTransition::millis(220)),
                        );
                        self.refresh_fold_layout();
                    }
                    ui.close();
                }
            });
        }
    }
}
