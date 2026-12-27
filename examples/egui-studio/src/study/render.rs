use super::*;
impl StudyScene {
    pub fn ui_canvas(&mut self, ctx: &Context, ui: &mut Ui) {
        self.render_canvas(ctx, ui);
    }

    pub(crate) fn render_canvas(&mut self, ctx: &Context, ui: &mut Ui) -> FlowCanvasResponse {
        self.rename_banner(ui);
        if !self.theme_layout_pending {
            self.record();
        }
        let response = self.render_canvas_body(ctx, ui);
        self.record();
        response
    }

    pub(crate) fn render_canvas_body(&mut self, ctx: &Context, ui: &mut Ui) -> FlowCanvasResponse {
        if let Some(menu) = &self.context_menu
            && menu.popup.should_close(ctx, &self.store)
        {
            self.context_menu = None;
        }
        let available = ui.available_size();
        let size = ViewSize::new(available.x, available.y);
        let resized = self.viewport_size != size;
        self.viewport_size = size;
        self.refresh_emphasis();
        if self
            .reveal_return
            .peek()
            .is_some_and(|(restore, _)| restore.document_key() != self.store.document_key())
        {
            self.reveal_return.clear();
        }
        let (ime, keys) = self.route_keys(ctx, ui);

        let note_size = self.note_size();
        let theme = &self.theme;
        let dark = self.dark;
        let mut overlay_action = None;
        let policy = self.policy();
        let active_layout = policy.layout.branch_layout_mode();
        let mut events = cards::CardEvents::default();
        let mut cards = cards::CardRenderer {
            theme,
            dark,
            topics: self.topics,
            active_layout,
            palette: &self.palette,
            active_tag: self.active_tag.as_deref(),
            ime,
            rename: &mut self.rename,
        };
        let mut draw_node = |ui: &mut Ui, store: &StudyStore, nc: &mut NodeRenderContext<'_>| {
            cards.draw(ui, store, nc, &mut events);
        };

        let mut edge_style = |store: &StudyStore, target: EdgeStyleTarget| {
            styles::edge_style(&self.palette, theme, store, target)
        };
        let mut minimap_style = |store: &StudyStore, target: MiniMapNodeTarget| {
            let style = MiniMapNodeStyle::default();
            if target.is_container {
                let Some(node) = store.graph().nodes.get(&target.node) else {
                    return style;
                };
                let accent = node.data.accent.color(dark);
                style
                    .with_fill(accent.gamma_multiply(0.18))
                    .with_border(accent.gamma_multiply(0.40))
            } else {
                style.with_fill(color(
                    styles::node_style(&self.palette, theme, store, target.node, active_layout)
                        .accent,
                ))
            }
        };

        let view = self.canvas.engine.view();
        let folded: BTreeSet<_> = self
            .store
            .graph()
            .nodes
            .keys()
            .copied()
            .filter(|&node| view.is_collapsed(node))
            .collect();
        let mut sel_overlay = |ui: &mut Ui, store: &StudyStore, sc: SelectionOverlayContext| {
            let nodes = sc.selected_nodes;
            let any_muted = nodes
                .iter()
                .any(|id| store.graph().nodes.get(id).is_some_and(|n| n.muted));
            let any_locked = nodes.iter().any(|id| {
                store
                    .graph()
                    .nodes
                    .get(id)
                    .is_some_and(|n| n.draggable == Some(false))
            });
            egui::Frame::new()
                .fill(if dark {
                    Color32::from_rgb(26, 30, 40)
                } else {
                    Color32::from_rgb(255, 255, 255)
                })
                .stroke(Stroke::new(1.0, Color32::from_rgb(90, 110, 150)))
                .corner_radius(7)
                .inner_margin(4.0)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if ui
                            .small_button(if any_muted { "Unmute" } else { "Mute" })
                            .clicked()
                        {
                            overlay_action =
                                Some(StudyOverlayAction::Mute(nodes.clone(), !any_muted));
                        }
                        if ui
                            .small_button(if any_locked { "Unlock" } else { "Lock" })
                            .clicked()
                        {
                            overlay_action =
                                Some(StudyOverlayAction::Lock(nodes.clone(), !any_locked));
                        }
                        if let [node] = nodes.as_slice() {
                            let is_card = store
                                .graph()
                                .nodes
                                .get(node)
                                .is_some_and(|n| !n.is_container && !n.data.is_frame);
                            if is_card
                                && ui
                                    .small_button("Connect")
                                    .on_hover_text("Start an elastic link from this card (L)")
                                    .clicked()
                            {
                                overlay_action = Some(StudyOverlayAction::Connect(*node));
                            }
                            if ui.small_button("Rename").clicked() {
                                overlay_action = Some(StudyOverlayAction::Rename(*node));
                            }
                            let mut has_children = false;
                            store.for_each_branch_child(Some(*node), &mut |_| has_children = true);
                            let label = if folded.contains(node) {
                                "Unfold"
                            } else {
                                "Fold"
                            };
                            if has_children
                                && ui
                                    .small_button(label)
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .clicked()
                            {
                                overlay_action = Some(StudyOverlayAction::Fold(*node));
                            }
                        }
                    });
                });
        };

        let mut callbacks = FlowCanvasCallbacks::new(&mut draw_node);
        let mut label_size =
            |p: &egui::Painter, store: &StudyStore, ctx: &jellyflow_egui::EdgeLabelContext| {
                let text = if ctx.text.is_empty() {
                    if store
                        .notes(ctx.item.edge, ctx.item.label_index)
                        .next()
                        .is_none()
                    {
                        return egui::Vec2::ZERO;
                    }
                    "Note"
                } else {
                    &ctx.text
                };
                p.layout_no_wrap(
                    text.into(),
                    FontId::proportional(11.5 * ctx.zoom),
                    Color32::WHITE,
                )
                .size()
                    + vec2(14., 6.) * ctx.zoom
            };
        let mut label = |ui: &mut Ui, store: &StudyStore, ctx: jellyflow_egui::EdgeLabelContext| {
            let mut notes = store.notes(ctx.item.edge, ctx.item.label_index).peekable();
            let attached = notes.peek().is_some();
            ui.painter().rect_filled(
                ctx.rect,
                40,
                if attached {
                    Color32::from_rgb(18, 128, 100)
                } else {
                    Color32::from_rgb(105, 85, 165)
                },
            );
            ui.painter().text(
                ctx.rect.center(),
                Align2::CENTER_CENTER,
                if ctx.text.is_empty() {
                    "Note"
                } else {
                    &ctx.text
                },
                FontId::proportional(11.5 * ctx.zoom),
                Color32::WHITE,
            );
            if attached && ctx.item.hovered {
                let titles = notes
                    .map(|a| {
                        a.card
                            .and_then(|id| store.graph().nodes.get(&id))
                            .map_or(a.title.as_str(), |n| n.data.title.as_str())
                    })
                    .collect::<Vec<_>>()
                    .join(" · ");
                egui::Tooltip::always_open(
                    ui.ctx().clone(),
                    ui.layer_id(),
                    ui.make_persistent_id((
                        "attachment-titles",
                        ctx.item.edge,
                        ctx.item.label_index,
                    )),
                    ctx.rect,
                )
                .show(|ui| {
                    ui.label(titles);
                });
            }
        };
        if !self.topics {
            callbacks.edge_label = Some(ScreenOverlay::with_size_resolver(
                &mut label_size,
                &mut label,
            ));
        }
        callbacks.edge_style = Some(&mut edge_style);
        callbacks.minimap_style = Some(&mut minimap_style);
        if !self.topics {
            callbacks.selection_overlay =
                Some(ScreenOverlay::new(vec2(332.0, 34.0), &mut sel_overlay));
        }

        let release = ctx.input(|i| i.pointer.button_released(egui::PointerButton::Primary));
        let before = release.then(|| self.canvas.capture_layout_rect_snapshot(&self.store));
        let mut added = None;
        let painter = ui.painter().clone();
        let mut handler = |store: &mut StudyStore, view: &CanvasView, request: DropRequest| {
            let focus = view.focus_root();
            let outside_parent = focus
                .and_then(|id| store.node(id))
                .and_then(|node| node.hierarchy_parent());
            let external = request.external_payload_id.is_some();
            if focus.is_some()
                && match request.preview.intent {
                    DropIntent::DetachBranch { .. } => true,
                    DropIntent::InsertSibling { parent, .. } => {
                        parent.is_none() || parent == outside_parent
                    }
                    DropIntent::Canvas { .. } | DropIntent::InsideContainer { .. } => external,
                    _ => false,
                }
            {
                return DropCommitOutcome::Rejected(jellyflow::CommitError::Validation(
                    "Exit focus to drop outside this branch.".into(),
                ));
            }
            let geometry = LayoutGeometry::sizes_from_view(view);
            let outcome = commit_drop(
                store,
                &policy,
                &geometry,
                request,
                self.spawn_counter + 1,
                note_size,
                |store, card| {
                    let style =
                        styles::node_style(&self.palette, theme, store, card.id, active_layout);
                    if self.topics {
                        styles::topic_size(&painter, &card.data.title, style, true)
                    } else {
                        styles::measure_card(&painter, card, style, &geometry)
                    }
                },
            );
            if external && let DropCommitOutcome::Committed { receipt, .. } = &outcome {
                self.spawn_counter += 1;
                added = receipt.delta.added_nodes.first().copied();
            }
            outcome
        };
        let mut preview =
            |store: &StudyStore, view: &CanvasView, drop: &DropPreview, roots: &[NodeId]| {
                let external = roots.is_empty().then(|| {
                    let mut spec =
                        jellyflow_mindmap::PendingNodeSpec::new(NodeId::new(), note_size);
                    spec.sizing = drop::excerpt_sizing(note_size);
                    spec
                });
                plan_ghost_slot_with_spec(
                    store,
                    view,
                    &policy,
                    drop,
                    roots,
                    external.as_ref(),
                    &mut self.layout_scratch,
                )
            };
        callbacks
            .on_drop_handler(&mut handler)
            .on_drag_preview(&mut preview);
        // Measure the new theme at native scale, then start the fit from the visible camera.
        let theme_viewport = self.theme_layout_pending.then(|| {
            let viewport = self.canvas.engine.viewport();
            self.canvas
                .engine
                .set_viewport(jellyflow::ViewportTransform::default());
            viewport
        });
        let was_connecting = self.canvas.is_connecting();
        let mut resp = self.canvas.show(ui, &mut self.store, &mut callbacks);
        if was_connecting && !self.canvas.is_connecting() && self.status.starts_with("Connecting:")
        {
            self.status = if resp.changed {
                "Connected cards."
            } else {
                "Connection cancelled."
            }
            .to_owned();
        }
        self.finish_keys(keys, &mut resp);
        if self.topics && resized && size.is_positive_finite() && self.rename.is_none() {
            self.fit_topics(None);
            ctx.request_discard("Fit topics to the resized canvas");
        }
        if let Some(id) = added {
            self.canvas.select_node(&self.store, Some(id));
            self.status = "Added a reading note.".into();
        }
        if let Some(viewport) = theme_viewport {
            self.canvas.engine.set_viewport(viewport);
            self.settle_pass = 2;
            self.apply_layout(self.layout_mode);

            ctx.request_discard("Apply measured theme layout");
        } else if self.settle_pass < 2 && resp.response.rect.width() > 64.0 {
            if self.settle_pass == 1 {
                // Re-run layout once frame-0 canonical card heights have been measured into the view.
                if !self.store.can_undo()
                    && !self.store.can_redo()
                    && apply_mindmap_layout(
                        &mut self.store,
                        Some(self.canvas.engine.view()),
                        self.layout_mode,
                    )
                    .unwrap_or(false)
                {
                    self.store.clear_history();
                    self.reset_history();
                    self.canvas.engine.sync(&self.store);
                }
                self.fit_layout(46., None);
                ctx.request_discard("Fit measured cards");
            } else {
                ctx.request_repaint();
            }
            self.settle_pass += 1;
        }

        self.finish_rename(ui, events.editor, ime.blocked);
        if let Some(tag) = events.clicked_tag {
            self.active_tag = if self.active_tag.as_deref() == Some(tag.as_str()) {
                None
            } else {
                Some(tag)
            };
            self.refresh_emphasis();
        }
        if let Some((id, rect)) = events.hovered_fold {
            crate::fold_tooltip(ui, self.canvas.engine.view(), id, rect);
        }
        if let Some(nid) = events.clicked_fold {
            self.toggle_fold(nid);
        }
        if let Some(action) = overlay_action {
            match action {
                StudyOverlayAction::Mute(nodes, muted) => {
                    self.canvas
                        .engine
                        .set_nodes_muted(&mut self.store, nodes, muted);
                }
                StudyOverlayAction::Lock(nodes, locked) => {
                    self.canvas
                        .engine
                        .set_nodes_locked(&mut self.store, nodes, locked);
                }
                StudyOverlayAction::Connect(node) => {
                    self.context_menu = None;
                    self.cancel_peek();
                    if self.canvas.begin_connect_from_node(&self.store, node, None) {
                        self.status =
                            "Connecting: click a target card to link, or press Esc to cancel."
                                .into();
                    }
                }
                StudyOverlayAction::Rename(node) => self.start_rename(node),
                StudyOverlayAction::Fold(node) => {
                    self.toggle_fold(node);
                }
            }
        }
        for event in &resp.events {
            match event {
                CanvasEvent::ViewportChanged {
                    origin: jellyflow::ChangeOrigin::User,
                    ..
                }
                | CanvasEvent::SelectionChanged {
                    origin: jellyflow::ChangeOrigin::User,
                    ..
                } => self.reveal_return.clear(),
                CanvasEvent::EditRequested(node) | CanvasEvent::NodeDoubleClicked { node, .. } => {
                    self.start_rename(*node);
                    ctx.request_discard("Mount inline editor");
                }
                CanvasEvent::NodeFoldToggled {
                    node,
                    view_local: true,
                    ..
                } if self.topics => {
                    self.changed_topic_folds.insert(*node);
                }
                CanvasEvent::DropCommitted { preview, .. } => {
                    if matches!(
                        preview.intent,
                        DropIntent::AsChild { .. }
                            | DropIntent::InsertSibling { .. }
                            | DropIntent::MergeInto { .. }
                    ) && let Some(before) = &before
                    {
                        self.reflow_from_snapshot(before);
                    }
                    if matches!(preview.intent, DropIntent::AttachToEdge { .. }) {
                        self.status = "Attached note to relation.".into();
                    }
                    if let DropIntent::MergeInto { target } = preview.intent {
                        self.canvas.select_node(&self.store, Some(target));
                    }
                }
                CanvasEvent::ConnectHandleClicked { node, side, .. } => {
                    let title = self
                        .store
                        .graph()
                        .nodes
                        .get(node)
                        .map_or("card", |n| n.data.title.as_str());
                    self.status = format!(
                        "Connect handle clicked ({side:?}) on \"{title}\" — drag to wire, or bind quick-create."
                    );
                }
                CanvasEvent::MutationRejected(error) => self.status = error.to_string(),
                _ => {}
            }
        }
        if resp.changed
            || resp.events.iter().any(|event| {
                matches!(
                    event,
                    CanvasEvent::NodeFoldToggled { .. } | CanvasEvent::FocusRootChanged { .. }
                )
            })
        {
            self.refresh_fold_layout();
        }
        self.show_overlays(ctx, ui, &resp);
        // egui clears widget focus at the start of an Escape pass, before dispatch.
        self.other_widget_focused =
            ctx.memory(|m| m.focused().is_some_and(|id| id != resp.response.id));
        self.refresh_emphasis();
        self.canvas
            .sync_host_mutations(ctx, &self.store, "Update study canvas");
        resp
    }
}

enum StudyOverlayAction {
    Connect(NodeId),
    Mute(Vec<NodeId>, bool),
    Lock(Vec<NodeId>, bool),
    Rename(NodeId),
    Fold(NodeId),
}
