use super::*;
impl ShaderScene {
    pub fn ui_toolbar(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            let mode = self.canvas.tool_mode();
            for (label, m) in [
                ("Select", ToolMode::Select),
                ("Hand", ToolMode::Hand),
                ("Cut", ToolMode::Cut),
                ("Lasso", ToolMode::Lasso),
            ] {
                if ui.selectable_label(mode == m, label).clicked() {
                    self.canvas.set_tool_mode(m);
                }
            }
            ui.separator();
            if ui
                .button("Auto Layout")
                .on_hover_text("Re-pack shader DAG & comment frames with port-aware Shoal layout")
                .clicked()
            {
                let _ = self.run_shoal_layout(true);
            }
            if ui
                .button("Scramble")
                .on_hover_text("Scatter shader nodes so you can preview Shoal DAG auto-layout")
                .clicked()
            {
                self.scramble_nodes();
            }
            let mul_resp = ui
                .add(egui::Button::new("+ Mul").sense(Sense::click_and_drag()))
                .on_hover_text(
                    "Click to spawn Multiply, or drag directly onto any f32 wire to splice",
                );
            if mul_resp.drag_started() {
                self.canvas
                    .begin_external_drag(ExternalDragPayload::new("mul", "Multiply (f32)"));
            } else if mul_resp.clicked() {
                self.spawn_math_node(ShaderKind::Multiply, "Multiply", None);
            }
            let inv_resp = ui
                .add(egui::Button::new("+ Inv").sense(Sense::click_and_drag()))
                .on_hover_text(
                    "Click to spawn One Minus, or drag directly onto any f32 wire to splice",
                );
            if inv_resp.drag_started() {
                self.canvas
                    .begin_external_drag(ExternalDragPayload::new("inv", "One Minus (f32)"));
            } else if inv_resp.clicked() {
                self.spawn_math_node(ShaderKind::Invert, "One Minus", None);
            }
            if ui.selectable_label(self.animate_flow, "Flow").clicked() {
                self.animate_flow = !self.animate_flow;
            }
            if ui.button("Mute Ramp").clicked() {
                let muted = self
                    .store
                    .graph()
                    .nodes
                    .get(&self.color_ramp_node)
                    .is_some_and(|n| n.muted);
                match self.canvas.engine.set_nodes_muted(
                    &mut self.store,
                    vec![self.color_ramp_node],
                    !muted,
                ) {
                    ApplyOutcome::Applied(_) => {
                        self.status = if !muted {
                            "Bypassed Color Ramp — PBR sphere & WGSL updated live!"
                        } else {
                            "Restored Color Ramp evaluation."
                        }
                        .to_owned();
                    }
                    ApplyOutcome::Rejected(error) => self.status = error.to_string(),
                    _ => {}
                }
            }
            ui.separator();
            if ui
                .add_enabled(self.store.can_undo(), egui::Button::new("Undo"))
                .clicked()
                && self.store.undo()
            {
                self.canvas.engine.sync(&self.store);
            }
            if ui
                .add_enabled(self.store.can_redo(), egui::Button::new("Redo"))
                .clicked()
                && self.store.redo()
            {
                self.canvas.engine.sync(&self.store);
            }
            if ui.button("Fit").clicked() {
                let _ =
                    self.canvas
                        .fit_view(&self.store, 42.0, Some(ViewportTransition::millis(220)));
            }
            ui.separator();
            ui.label("Find:");
            let search = ui.add(
                TextEdit::singleline(&mut self.search_query)
                    .id_salt("shader-find")
                    .desired_width(110.0)
                    .hint_text("Search nodes…"),
            );
            if std::mem::take(&mut self.search_focus_requested) {
                search.request_focus();
            }
            if search.changed() {
                self.refresh_search();
            }
        });
    }

    pub fn ui_inspector(&mut self, ctx: &Context, ui: &mut Ui) {
        self.refresh_outputs(ctx);
        ui.heading("Live PBR Preview");
        ui.label(
            RichText::new(format!(
                "{} nodes · {} wires",
                self.store.graph().nodes.len(),
                self.store.graph().edges.len()
            ))
            .weak()
            .small(),
        );
        ui.add_space(4.0);
        if let Some(tex) = &self.sphere_texture {
            ui.horizontal(|ui| {
                ui.image((tex.id(), vec2(176.0, 176.0)));
            });
        }
        ui.add_space(6.0);
        if let Some(node) = self.store.graph().nodes.get(&self.color_ramp_node) {
            let mut hue = node.data.param_a;
            let mut sat = node.data.param_b;
            let muted = node.muted;

            ui.horizontal(|ui| {
                ui.strong("Color Ramp");
                if muted {
                    ui.label(
                        RichText::new("BYPASSED")
                            .small()
                            .color(Color32::from_rgb(248, 178, 72)),
                    );
                }
            });
            let responses = [
                ui.add(egui::Slider::new(&mut hue, 0.0..=1.0).text("Hue Shift")),
                ui.add(egui::Slider::new(&mut sat, 0.1..=1.0).text("Saturation")),
            ];
            for (response, is_hue, value) in
                [(&responses[0], true, hue), (&responses[1], false, sat)]
            {
                if response.drag_started() {
                    self.store.seal_undo_group();
                }
                if response.changed() {
                    self.set_ramp_parameter(
                        is_hue,
                        value,
                        response.dragged() || response.drag_stopped(),
                    );
                }
                if response.drag_stopped() {
                    self.store.seal_undo_group();
                }
            }
        }
        ui.separator();
        ui.strong("Live WGSL Fragment Shader");
        ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
            ui.label(
                RichText::new(&self.cached_wgsl)
                    .monospace()
                    .size(11.0)
                    .color(Color32::from_rgb(174, 214, 248)),
            );
        });
    }

    pub fn ui_canvas(&mut self, ctx: &Context, ui: &mut Ui) {
        let composing = jellyflow_egui::ime_state(ctx).blocked;
        self.refresh_search();
        self.context_menu = self
            .context_menu
            .filter(|m| !m.should_close(ctx, &self.store));
        let (enter, escape) =
            ctx.input(|i| (i.key_pressed(Key::Enter), i.key_pressed(Key::Escape)));
        let animate_flow = self.animate_flow;
        let rename = &mut self.rename;
        let mut rename_commit: Option<bool> = None;
        let mut editor_mounted = false;
        let mut overlay_action: Option<ShaderOverlayAction> = None;
        let mut insert_reroute: Option<EdgeId> = None;

        let mut draw_node = |ui: &mut Ui, store: &ShaderStore, nc: &mut NodeRenderContext<'_>| {
            let g = store.graph();
            let Some(node) = g.nodes.get(&nc.item.id) else {
                return;
            };
            let data = &node.data;
            nc.set_accessible_label(if data.subtitle.is_empty() {
                data.title.clone()
            } else {
                format!("{} ({})", data.title, data.subtitle)
            });
            let zoom = nc.zoom;
            let dimmed = nc.emphasis() == NodeEmphasis::Dimmed && !nc.item.selected;
            let alpha = if nc.is_editing() {
                1.0
            } else if dimmed {
                0.32
            } else if nc.is_muted() {
                0.46
            } else {
                1.0
            };

            if data.kind == ShaderKind::CommentGroup {
                let size = vec2(
                    nc.item.screen_size.width.max(80.0),
                    nc.item.screen_size.height.max(50.0),
                );
                let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                let bg = Color32::from_rgba_unmultiplied(24, 30, 42, (112.0 * alpha) as u8);
                let border = data.accent().gamma_multiply(alpha * 0.52);
                ui.painter()
                    .rect(rect, 10, bg, Stroke::new(1.0, border), StrokeKind::Inside);
                ui.painter()
                    .with_clip_rect(rect.shrink2(vec2(4.0, 0.0)))
                    .text(
                        rect.left_top() + vec2(10.0 * zoom, 8.0 * zoom),
                        Align2::LEFT_TOP,
                        &data.title,
                        FontId::proportional((11.0 * zoom).max(7.0)),
                        Color32::from_rgb(212, 224, 244).gamma_multiply(alpha),
                    );
                return;
            }

            if let ShaderKind::Reroute(ty) = data.kind {
                let d = (18.0 * zoom).max(10.0);
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(d), Sense::hover());
                let reroute_id = nc.item.id;
                let ports: Vec<(PortId, HandlePosition)> = g
                    .ports
                    .values()
                    .filter(|p| p.node == reroute_id)
                    .map(|p| {
                        (
                            p.id,
                            if p.direction == PortDirection::In {
                                HandlePosition::Left
                            } else {
                                HandlePosition::Right
                            },
                        )
                    })
                    .collect();
                let mut hovered = false;
                for (pid, side) in ports {
                    hovered |= nc.is_port_hovered(pid);
                    nc.track_port(ui, pid, side, rect);
                }
                ui.painter().circle(
                    rect.center(),
                    d * if hovered { 0.5 } else { 0.45 },
                    ty.color().gamma_multiply(alpha),
                    Stroke::new(
                        if nc.item.selected || hovered {
                            2.0
                        } else {
                            1.2
                        },
                        Color32::WHITE.gamma_multiply(alpha),
                    ),
                );
                return;
            }

            match nc.item.lod {
                NodeLod::Overview => {
                    let size = vec2(
                        nc.item.screen_size.width.max(12.0),
                        nc.item.screen_size.height.max(10.0),
                    );
                    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                    ui.painter()
                        .rect_filled(rect, 3, data.header_color().gamma_multiply(alpha));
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
                        Color32::from_rgb(28, 33, 44).gamma_multiply(alpha),
                        Stroke::new(1.0, data.accent().gamma_multiply(alpha)),
                        StrokeKind::Inside,
                    );
                    let pill = Rect::from_min_size(
                        rect.left_top() + vec2(4.0, rect.height() * 0.2),
                        vec2(3.0, (rect.height() * 0.6).max(4.0)),
                    );
                    ui.painter()
                        .rect_filled(pill, 2, data.accent().gamma_multiply(alpha));
                    ui.painter()
                        .with_clip_rect(rect.shrink2(vec2(4.0, 0.0)))
                        .text(
                            pos2(rect.left() + 11.0, rect.center().y),
                            Align2::LEFT_CENTER,
                            &data.title,
                            FontId::proportional((rect.height() * 0.34).clamp(7.0, 10.0)),
                            Color32::from_rgb(230, 236, 246).gamma_multiply(alpha),
                        );
                }
                NodeLod::Full => {
                    let mut inputs: Vec<(u16, PortId, String, PortType)> = Vec::new();
                    let mut outputs: Vec<(u16, PortId, String, PortType)> = Vec::new();
                    for p in g.ports.values().filter(|p| p.node == nc.item.id) {
                        match p.direction {
                            PortDirection::In => {
                                inputs.push((p.data.slot, p.id, p.data.label.clone(), p.data.ty))
                            }
                            PortDirection::Out => {
                                outputs.push((p.data.slot, p.id, p.data.label.clone(), p.data.ty))
                            }
                        }
                    }
                    inputs.sort_by_key(|&(slot, pid, _, _)| (slot, pid));
                    outputs.sort_by_key(|&(slot, pid, _, _)| (slot, pid));

                    let w = nc.item.screen_size.width.max(150.0 * zoom);
                    let border = if nc.item.selected {
                        Color32::from_rgb(102, 184, 246)
                    } else if nc.item.hovered {
                        data.accent()
                    } else {
                        Color32::from_rgb(48, 55, 72)
                    }
                    .gamma_multiply(alpha);
                    let radius = (8.0 * zoom).clamp(3.0, 12.0) as u8;
                    let pad = (7.0 * zoom).max(2.5);

                    egui::Frame::new()
                        .fill(Color32::from_rgb(26, 30, 39).gamma_multiply(alpha))
                        .stroke(Stroke::new(
                            if nc.item.selected { 1.8 } else { 1.0 },
                            border,
                        ))
                        .shadow(egui::Shadow {
                            offset: [0, (4.0 * zoom).round() as i8],
                            blur: (14.0 * zoom).clamp(4.0, 22.0) as u8,
                            spread: 0,
                            color: Color32::from_black_alpha((84.0 * alpha) as u8),
                        })
                        .corner_radius(radius)
                        .inner_margin(pad)
                        .show(ui, |ui| {
                            ui.set_width((w - pad * 2.0).max(60.0));
                            egui::Frame::new()
                                .fill(data.header_color().gamma_multiply(alpha))
                                .corner_radius((5.0 * zoom).clamp(2.0, 8.0) as u8)
                                .inner_margin(vec2((6.0 * zoom).max(2.0), (4.0 * zoom).max(1.5)))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    if nc.is_editing()
                                        && let Some(session) =
                                            rename.as_mut().filter(|s| s.target() == nc.id())
                                    {
                                        let id = egui::Id::unique((
                                            "shader-rename",
                                            session.document(),
                                            nc.id(),
                                        ));
                                        let edit = ui.add(
                                            TextEdit::singleline(session.draft_mut())
                                                .id(id)
                                                .font(FontId::proportional((11.0 * zoom).max(9.5)))
                                                .desired_width(ui.available_width()),
                                        );
                                        nc.nodrag_response(&edit);
                                        if !ui.is_sizing_pass() {
                                            editor_mounted = true;
                                            if session.phase() == EditPhase::Pending {
                                                edit.request_focus();
                                                session.promote_active();
                                            } else if composing
                                                && edit.lost_focus()
                                                && (enter || escape)
                                            {
                                                edit.request_focus();
                                            } else if !composing && (escape || !edit.has_focus()) {
                                                rename_commit = Some(!escape);
                                            }
                                        }
                                    } else {
                                        ui.horizontal(|ui| {
                                            nc.label(
                                                ui,
                                                RichText::new(&data.title)
                                                    .size((11.0 * zoom).max(5.5))
                                                    .strong()
                                                    .color(Color32::WHITE.gamma_multiply(alpha)),
                                            );
                                            if nc.is_muted() {
                                                nc.label(
                                                    ui,
                                                    RichText::new("BYPASS")
                                                        .size((8.0 * zoom).max(5.0))
                                                        .strong()
                                                        .color(Color32::from_rgb(252, 190, 82)),
                                                );
                                            }
                                            if nc.is_locked() {
                                                nc.label(
                                                    ui,
                                                    RichText::new("LOCK")
                                                        .size((8.0 * zoom).max(5.0))
                                                        .strong()
                                                        .color(Color32::from_rgb(164, 190, 255)),
                                                );
                                            }
                                        });
                                    }
                                });

                            ui.add_space((4.0 * zoom).max(1.5));
                            let rows = inputs.len().max(outputs.len());
                            for row in 0..rows {
                                ui.horizontal(|ui| {
                                    if let Some(&(_, pid, ref lbl, ty)) = inputs.get(row) {
                                        paint_socket(
                                            ui,
                                            nc,
                                            pid,
                                            lbl,
                                            ty,
                                            HandlePosition::Left,
                                            zoom,
                                            alpha,
                                        );
                                    }
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if let Some(&(_, pid, ref lbl, ty)) = outputs.get(row) {
                                                paint_socket(
                                                    ui,
                                                    nc,
                                                    pid,
                                                    lbl,
                                                    ty,
                                                    HandlePosition::Right,
                                                    zoom,
                                                    alpha,
                                                );
                                            }
                                        },
                                    );
                                });
                            }

                            if data.kind == ShaderKind::ColorRamp {
                                ui.add_space((3.0 * zoom).max(1.0));
                                let (strip, _) = ui.allocate_exact_size(
                                    vec2(ui.available_width(), (11.0 * zoom).max(5.0)),
                                    Sense::hover(),
                                );
                                paint_ramp(ui.painter(), strip, data, alpha);
                            }
                        });
                }
            }
        };

        let mut edge_style = |store: &ShaderStore, target: EdgeStyleTarget| {
            let g = store.graph();
            match target {
                EdgeStyleTarget::Edge {
                    view_edge: jellyflow::ViewEdgeId::Authored(id),
                    selected,
                    hovered,
                    ..
                } => {
                    let Some(e) = g.edges.get(&id) else {
                        return EdgeStyle::default();
                    };
                    let s_ty = match e.source_anchor {
                        EdgeAnchor::Port(pid) => g.ports.get(&pid).map(|p| p.data.ty),
                        _ => None,
                    };
                    let t_ty = match e.target_anchor {
                        EdgeAnchor::Port(pid) => g.ports.get(&pid).map(|p| p.data.ty),
                        _ => None,
                    };
                    let mut st = match (s_ty, t_ty) {
                        (Some(s), Some(t)) if s != t => {
                            EdgeStyle::default().with_gradient(s.color(), t.color())
                        }
                        (Some(s), _) => EdgeStyle::default().with_color(s.color()),
                        (None, Some(t)) => EdgeStyle::default().with_color(t.color()),
                        _ => EdgeStyle::default(),
                    };
                    st = st.with_width(if selected {
                        2.8
                    } else if hovered {
                        2.6
                    } else {
                        2.2
                    });
                    if animate_flow {
                        st = st.with_dash(10.0, 6.0).with_animated(true).with_speed(46.0);
                    }
                    st
                }
                EdgeStyleTarget::ConnectionPreview(preview) => {
                    let mut st = EdgeStyle::default().with_width(2.6);
                    if let EdgeAnchor::Port(pid) = preview.from.anchor
                        && let Some(p) = g.ports.get(&pid)
                    {
                        st = st.with_color(p.data.ty.color());
                    }
                    st
                }
                _ => EdgeStyle::default(),
            }
        };

        let mut minimap_style = |store: &ShaderStore, target: MiniMapNodeTarget| {
            store
                .graph()
                .nodes
                .get(&target.node)
                .map(|n| {
                    let accent = n.data.accent();
                    let style = MiniMapNodeStyle::default();
                    if n.data.kind == ShaderKind::CommentGroup {
                        style
                            .with_fill(accent.gamma_multiply(0.18))
                            .with_border(accent.gamma_multiply(0.40))
                    } else {
                        style.with_fill(accent)
                    }
                })
                .unwrap_or_default()
        };

        let mut added = None;
        let mut handle_drop =
            |store: &mut ShaderStore, _view: &CanvasView, request: DropRequest| {
                let outcome = Self::handle_drop(store, request);
                if let DropCommitOutcome::Committed { receipt, .. } = &outcome {
                    added = receipt.delta.added_nodes.first().copied();
                }
                outcome
            };

        let mut sel_overlay = |ui: &mut Ui, store: &ShaderStore, sc: SelectionOverlayContext| {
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
                .fill(Color32::from_rgb(24, 28, 38))
                .stroke(Stroke::new(1.0, Color32::from_rgb(76, 128, 168)))
                .corner_radius(7)
                .inner_margin(4.0)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if ui
                            .small_button(if any_muted { "Unmute" } else { "Mute" })
                            .clicked()
                        {
                            overlay_action =
                                Some(ShaderOverlayAction::Mute(nodes.clone(), !any_muted));
                        }
                        if ui
                            .small_button(if any_locked { "Unlock" } else { "Lock" })
                            .clicked()
                        {
                            overlay_action =
                                Some(ShaderOverlayAction::Lock(nodes.clone(), !any_locked));
                        }
                        if nodes.len() == 1 && ui.small_button("Dissolve").clicked() {
                            overlay_action = Some(ShaderOverlayAction::Dissolve(nodes[0]));
                        }
                        if nodes.len() == 1 && ui.small_button("Rename").clicked() {
                            overlay_action = Some(ShaderOverlayAction::Rename(nodes[0]));
                        }
                    });
                });
        };

        let mut edge_hover = |ui: &mut Ui, _: &ShaderStore, ec: EdgeHoverActionContext| {
            if ui
                .add(
                    egui::Button::new(RichText::new("+").strong().color(Color32::WHITE))
                        .fill(Color32::from_rgb(28, 36, 54))
                        .stroke(Stroke::new(1.0, Color32::from_rgb(88, 178, 224)))
                        .corner_radius(11)
                        .min_size(vec2(22., 22.)),
                )
                .on_hover_text("Insert Reroute knot")
                .clicked()
            {
                insert_reroute = Some(ec.edge);
            }
        };

        let mut callbacks = FlowCanvasCallbacks::new(&mut draw_node);
        callbacks.edge_style = Some(&mut edge_style);
        callbacks.minimap_style = Some(&mut minimap_style);
        callbacks.on_drop_handler(&mut handle_drop);
        callbacks.selection_overlay = Some(ScreenOverlay::new(vec2(288.0, 34.0), &mut sel_overlay));
        callbacks.edge_hover_action = Some(ScreenOverlay::new(vec2(24.0, 24.0), &mut edge_hover));

        let resp = self.canvas.show(ui, &mut self.store, &mut callbacks);

        if self.settle_pass < 2 && resp.response.rect.width() > 64.0 {
            if self.settle_pass == 1 {
                // Start cleanly aligned with Shoal DAG using real measured node heights & ports
                // so clicking Auto Layout later is 100% idempotent with zero surprise frame jumps.
                if !self.store.can_undo() && !self.store.can_redo() && self.run_shoal_layout(false)
                {
                    self.store.clear_history();
                }
                let _ = self.canvas.fit_view(&self.store, 42.0, None);
            }
            self.settle_pass += 1;
            ctx.request_repaint();
        }

        if let Some(id) = added {
            self.canvas.select_node(&self.store, Some(id));
            self.status = format!("Added {}.", self.store.graph().nodes[&id].data.title);
        }
        let unmounted = !editor_mounted || self.canvas.editing_node().is_none();
        if let Some(commit) = rename_commit
            .or_else(|| (!composing && unmounted && self.rename.is_some()).then_some(!escape))
        {
            if commit && ctx.input(|i| i.pointer.any_down()) {
                self.canvas.set_editing_node(None);
            } else {
                self.commit_rename(commit);
                if escape || enter {
                    self.canvas.end_edit(ctx);
                }
            }
        }
        if let Some(eid) = insert_reroute {
            self.insert_reroute_on_edge(eid);
        }
        if let Some(act) = overlay_action {
            match act {
                ShaderOverlayAction::Mute(nodes, muted) => {
                    self.canvas
                        .engine
                        .set_nodes_muted(&mut self.store, nodes, muted);
                }
                ShaderOverlayAction::Lock(nodes, locked) => {
                    self.canvas
                        .engine
                        .set_nodes_locked(&mut self.store, nodes, locked);
                }
                ShaderOverlayAction::Dissolve(node) => {
                    if matches!(
                        self.canvas.engine.dissolve_node(&mut self.store, node),
                        ApplyOutcome::Applied(_)
                    ) {
                        self.status =
                            "Dissolved node and stitched upstream -> downstream (1 Undo)."
                                .to_owned();
                    }
                }
                ShaderOverlayAction::Rename(node) => self.start_rename(node),
            }
        }
        for ev in &resp.events {
            match ev {
                CanvasEvent::EditRequested(node) | CanvasEvent::NodeDoubleClicked { node, .. } => {
                    self.start_rename(*node);
                }
                CanvasEvent::EdgeDoubleClicked { edge, .. } => self.insert_reroute_on_edge(*edge),
                CanvasEvent::DropCommitted { preview, .. }
                    if matches!(preview.intent, DropIntent::SpliceEdge { .. }) =>
                {
                    self.status = "Spliced the node onto the wire.".to_owned();
                }
                CanvasEvent::ConnectHandleClicked { node, side, .. } => {
                    let title = self
                        .store
                        .graph()
                        .nodes
                        .get(node)
                        .map_or("node", |n| n.data.title.as_str());
                    self.status = format!(
                        "Connect handle clicked ({side:?}) on \"{title}\" — drag to wire, or bind quick-create."
                    );
                }
                CanvasEvent::MutationRejected(error) => self.status = error.to_string(),
                _ => {}
            }
        }
        if let Some(menu) = resp.context_menu() {
            let pos = resp.response.rect.min + vec2(menu.view_pos.x, menu.view_pos.y);
            self.context_menu = Some(crate::CanvasMenu { request: menu, pos });
        }

        self.context_menu = self.context_menu.filter(|m| m.valid(&self.store));
        if let Some(crate::CanvasMenu { request: menu, pos }) = self.context_menu {
            let mut close = false;
            let target = match menu.target {
                HitTarget::Port(port) => HitTarget::Node(self.store.graph().ports[&port].node),
                target => target,
            };
            egui::Area::new(ui.make_persistent_id("shader-context-menu"))
                .order(Order::Foreground)
                .fixed_pos(pos)
                .show(ctx, |ui| {
                    egui::Frame::popup(ui.style()).show(ui, |ui| {
                        ui.set_min_width(150.0);
                        match target {
                            HitTarget::Node(nid)
                            | HitTarget::Resize(nid, _)
                            | HitTarget::Connect(nid, _) => {
                                if ui.button("Rename (F2)").clicked() {
                                    self.start_rename(nid);
                                    close = true;
                                }
                                if ui.button("Toggle Mute / Bypass").clicked() {
                                    let muted =
                                        self.store.graph().nodes.get(&nid).is_some_and(|n| n.muted);
                                    if let ApplyOutcome::Rejected(error) = self
                                        .canvas
                                        .engine
                                        .set_nodes_muted(&mut self.store, vec![nid], !muted)
                                    {
                                        self.status = error.to_string();
                                    }
                                    close = true;
                                }
                                if ui.button("Dissolve Node").clicked() {
                                    if let ApplyOutcome::Rejected(error) =
                                        self.canvas.engine.dissolve_node(&mut self.store, nid)
                                    {
                                        self.status = error.to_string();
                                    }
                                    close = true;
                                }
                            }
                            HitTarget::Edge(eid)
                            | HitTarget::Bend(eid)
                            | HitTarget::Reconnect(eid, _) => {
                                if ui.button("Insert Reroute Knot").clicked() {
                                    self.insert_reroute_on_edge(eid);
                                    close = true;
                                }
                            }
                            _ => {
                                if ui.button("+ Multiply Node").clicked() {
                                    self.spawn_math_node(
                                        ShaderKind::Multiply,
                                        "Multiply",
                                        Some(menu.canvas_pos),
                                    );
                                    close = true;
                                }
                                if ui.button("+ One Minus Node").clicked() {
                                    self.spawn_math_node(
                                        ShaderKind::Invert,
                                        "One Minus",
                                        Some(menu.canvas_pos),
                                    );
                                    close = true;
                                }
                                if ui.button("Auto Layout (Shoal DAG)").clicked() {
                                    let _ = self.run_shoal_layout(true);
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
        self.refresh_search();
        self.canvas
            .sync_host_mutations(ctx, &self.store, "Update shader canvas");
        if self.refresh_outputs(ctx) {
            ctx.request_discard("Update shader inspector");
            ctx.request_repaint();
        }
    }
}

enum ShaderOverlayAction {
    Mute(Vec<NodeId>, bool),
    Lock(Vec<NodeId>, bool),
    Dissolve(NodeId),
    Rename(NodeId),
}

fn paint_ramp(p: &egui::Painter, rect: Rect, data: &ShaderNode, alpha: f32) {
    let radius = (rect.height() * 0.5)
        .min(rect.width() * 0.5)
        .min(4.0)
        .floor();
    let mut mesh = egui::Mesh::default();
    const SEGMENTS: u32 = 48;
    for i in 0..=SEGMENTS {
        let t = i as f32 / SEGMENTS as f32;
        let x = rect.left() + rect.width() * t;
        let distance = (x - rect.left()).min(rect.right() - x);
        let curve = (radius - distance).max(0.0);
        let inset = radius - (radius * radius - curve * curve).max(0.0).sqrt();
        let [r, g, b] = sample_ramp_rgb(t, data.param_a, data.param_b);
        let color = Color32::from_rgb((r * 255.) as u8, (g * 255.) as u8, (b * 255.) as u8)
            .gamma_multiply(alpha);
        mesh.colored_vertex(pos2(x, rect.top() + inset), color);
        mesh.colored_vertex(pos2(x, rect.bottom() - inset), color);
        if i > 0 {
            let current = 2 * i;
            mesh.add_triangle(current - 2, current, current - 1);
            mesh.add_triangle(current - 1, current, current + 1);
        }
    }
    p.add(egui::Shape::mesh(mesh));
    p.rect_stroke(
        rect,
        radius as u8,
        Stroke::new(1., Color32::from_black_alpha(75).gamma_multiply(alpha)),
        StrokeKind::Inside,
    );
}

#[allow(clippy::too_many_arguments)]
fn paint_socket(
    ui: &mut Ui,
    nc: &mut NodeRenderContext<'_>,
    port_id: PortId,
    label: &str,
    ty: PortType,
    side: HandlePosition,
    zoom: f32,
    alpha: f32,
) {
    let compat = nc.port_compatibility(port_id);
    let hovered = compat.is_none() && nc.is_port_hovered(port_id);
    let sock_alpha = if compat == Some(false) {
        alpha * 0.25
    } else {
        alpha
    };
    let d = (9.0 * zoom).max(5.0);
    let highlighted = compat == Some(true) || hovered;
    let dot_stroke = if compat == Some(true) {
        Stroke::new(1.8, Color32::WHITE)
    } else if hovered {
        Stroke::new(1.4, Color32::WHITE.gamma_multiply(0.8))
    } else {
        Stroke::new(1.0, Color32::from_rgb(16, 20, 28))
    };

    let (rect, _) = ui.allocate_exact_size(Vec2::splat(d), Sense::hover());
    ui.painter().circle(
        rect.center(),
        d * if highlighted { 0.56 } else { 0.45 },
        ty.color().gamma_multiply(sock_alpha),
        dot_stroke,
    );
    nc.track_port_labeled(ui, port_id, side, rect, format!("{label} ({})", ty.label()));

    nc.label(
        ui,
        RichText::new(format!("{label} {}", ty.label()))
            .size((9.0 * zoom).max(5.0))
            .color(Color32::from_rgb(206, 216, 232).gamma_multiply(sock_alpha)),
    );
}
