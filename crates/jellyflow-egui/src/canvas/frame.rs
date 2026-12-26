use super::*;

use super::{
    cards::CardRenderer,
    overlays::{OverlayPainter, paint_drag_ghost},
};
use crate::MiniMapOverlayPainter;

impl FlowCanvasState {
    /// Run after applying host-side document or camera changes following [`Self::show`].
    /// Returns whether the current pass needed a discard. If egui declines it, schedules a
    /// repaint instead. Also schedules a repaint while the focused canvas needs to tick.
    /// For unversioned sources, detects changes to core geometry or scene state. Call
    /// [`Self::request_resync_discard`] after payload-only changes to an unversioned source.
    pub fn sync_host_mutations<S: GraphSource + ?Sized>(
        &mut self,
        ctx: &egui::Context,
        source: &S,
        discard_reason: &'static str,
    ) -> bool {
        let discard = self.rendered_in_pass(ctx).is_some_and(|rendered| {
            let revisions = source.revisions();
            let source_changed =
                rendered.document != source.document_key() || rendered.revisions != revisions;
            if source_changed || revisions.is_none() {
                self.engine.sync(source);
                self.input.reconcile_editor(&self.engine);
            }

            source_changed
                || self.engine.view().scene_rev() != rendered.scene_rev
                || self.engine.hit_plan().is_none()
        });
        if discard {
            discard_or_repaint(ctx, discard_reason);
        } else {
            self.request_repaint_if_needed(ctx);
        }
        discard
    }

    /// Refresh the canvas after a host edit that has no revision or scene change to detect.
    /// Call after showing the canvas in the current pass. Returns whether a refresh was requested.
    pub fn request_resync_discard(&mut self, ctx: &egui::Context, reason: &'static str) -> bool {
        if self.rendered_in_pass(ctx).is_none() {
            return false;
        }
        discard_or_repaint(ctx, reason);
        true
    }

    fn rendered_in_pass(&self, ctx: &egui::Context) -> Option<RenderedFrame> {
        self.last_rendered.filter(|rendered| {
            rendered.viewport_id == ctx.viewport_id()
                && rendered.frame_nr == ctx.cumulative_frame_nr()
                && rendered.pass_nr == ctx.cumulative_pass_nr()
        })
    }

    /// Request a repaint while the focused window's canvas has active motion.
    pub fn request_repaint_if_needed(&self, ctx: &egui::Context) -> bool {
        let wake = self.wake_demand();
        let should_repaint = (wake.redraw || wake.needs_visual_frame())
            && ctx.input(|i| i.focused && input::window_focused(&i.raw));
        if should_repaint {
            ctx.request_repaint();
        }
        should_repaint
    }

    pub(super) fn show_frame<T: GraphCommandTarget + ?Sized>(
        &mut self,
        ui: &mut Ui,
        id: Option<Id>,
        target: &mut T,
        callbacks: &mut FlowCanvasCallbacks<'_, T>,
        minimap_overlay: Option<&mut MiniMapOverlayPainter<'_, T>>,
    ) -> FlowCanvasResponse {
        let available = ui.available_size().max(Vec2::splat(1.0));
        let sense = Sense::focusable_noninteractive();
        let widget = id.unwrap_or_else(|| ui.next_auto_id());
        // egui resolves Tab when the widget registers, remembering the previous
        // focusable widget for Shift+Tab. Let core decide before that registration.
        let pending_tab = self.engine.profile().bindings.tab_navigation
            == jellyflow::TabNavigationPolicy::ExitAtBoundary
            && self.engine.tool_mode() != jellyflow::ToolMode::Passthrough
            && !self.engine.is_text_editing()
            && ui.is_enabled()
            && ui.memory(|m| m.has_focus(widget) && m.allows_interaction(ui.layer_id()))
            && ui.input(|input| input.key_pressed(egui::Key::Tab));
        let prior = pending_tab
            .then(|| ui.ctx().read_response(widget))
            .flatten();
        let defer_focus = prior.is_some();
        let (rect, response) = if let Some(response) = prior {
            // The focus lock may not yet be installed on a newly focused pane.
            ui.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
            let (_, rect) = ui.allocate_space(available);
            (rect, response)
        } else if let Some(id) = id {
            let (_, rect) = ui.allocate_space(available);
            (rect, ui.interact(rect, id, sense))
        } else {
            ui.allocate_exact_size(available, sense)
        };
        self.canvas_id = Some(response.id);
        if rect.is_finite() && rect.is_positive() {
            self.last_viewport_rect = Some(rect);
        }
        let document = target.document_key();
        let canvas_id = response.id.with((ui.ctx().viewport_id(), document));
        self.engine.sync(target);
        if self.repaint_target.is_none()
            && self.pending_motion_events.iter().any(|(key, event)| {
                *key == Some(document) && matches!(event, CanvasEvent::ClipboardCopied)
            })
        {
            input::mark_graph_copy(ui.ctx(), document);
        }
        let previous = self.last_rendered.map(|frame| frame.document);
        if previous.is_some_and(|last| last != document) {
            self.input.end_edit();
            self.input.reset_document(&response);
        }
        self.sync_reduce_motion();
        let projection = Projection {
            rect,
            viewport: self.engine.viewport(),
        };
        if previous != Some(document) {
            self.viewport_settle_deadline = None;
        }
        self.sync_scene_settings(projection.size());
        let was_minimap_dragging = self.engine.is_minimap_dragging();
        self.input.reconcile_editor(&self.engine);
        let mut input = self.input.handle(
            &response,
            projection,
            &mut self.engine,
            target,
            callbacks,
            self.key_resolver.as_deref(),
        );
        if was_minimap_dragging && !self.engine.is_minimap_dragging() {
            self.sync_scene_settings(projection.size());
        }
        let response = if defer_focus {
            ui.interact(rect, widget, sense)
        } else {
            response
        };
        let pending = self
            .pending_motion_events
            .drain(..)
            .filter_map(|(key, event)| key.is_none_or(|key| key == document).then_some(event));
        self.input.reconcile_editor(&self.engine);
        input.events.splice(..0, pending);
        self.reconcile_viewport_settle(document, input.now, &mut input.events);
        let viewport_moving = self.is_viewport_moving();
        let motion_kind = self.engine.viewport_motion_kind();
        let settled_zoom = self.engine.settled_zoom();

        let formatter = self.a11y_formatter.clone();
        let formatter = formatter
            .as_deref()
            .unwrap_or(&|_: jellyflow::CanvasA11yElement<'_>| None);
        let accessibility = a11y::Accessibility {
            formatter,
            titles: RefCell::default(),
        };
        let editor = std::cell::Cell::new(None);
        let mut buffers = self.frame_buffers.take().unwrap_or_default();
        let FrameBuffers {
            mount,
            frame,
            measurements,
            hits,
            galleys,
            hull_scratch,
            labels,
            label_scratch,
            edges,
            interaction,
            drop_preview,
            crossings,
            indicator_buffers,
            placement,
            memory,
        } = &mut *buffers;
        hits.get_mut().clear();
        self.engine
            .begin_frame_into(target, projection.size(), mount);
        let mut measurement_delta = jellyflow::MeasurementDelta::default();
        macro_rules! finish_mount {
            () => {
                if self
                    .engine
                    .finish_frame_measurements_into(target, mount, measurements, frame)
                    != jellyflow::FinishFrameStatus::Accepted
                {
                    self.frame_buffers = Some(buffers);
                    self.hovered_part = None;
                    discard_or_repaint(ui.ctx(), "canvas mount superseded");
                    return self.complete_response(
                        response,
                        document,
                        input,
                        Default::default(),
                        measurement_delta,
                        false,
                    );
                }
            };
        }
        let projection = Projection {
            rect,
            viewport: mount.viewport,
        };
        let card_painter = CardRenderer {
            hits,
            lock_simplified: self.appearance.lock_simplified_lod_size,
            accessibility: &accessibility,
            editor: &editor,
            engine: &self.engine,
            presentation: &mount.presentation,
            projection,
            is_viewport_moving: viewport_moving,
            motion_kind,
            settled_zoom,
            suppress_text: input.suppress_text,
            canvas_id,
        };
        // Measure intrinsic anchored cards before mounting their widgets at the final top-left.
        // Offscreen measurements can also bring a card into the viewport on this pass.
        let anchored_cards = mount
            .backdrop_nodes
            .iter()
            .chain(&mount.foreground_nodes)
            .filter(|item| {
                item.accepts_canonical_measurement()
                    && item.origin != (0.0, 0.0)
                    && item.explicit_size.is_none()
            });
        measurements.clear();
        measurements.extend(anchored_cards.filter_map(|item| {
            let measurement = card_painter.render(ui, target, item, callbacks, None)?;
            let size = item.sizing.resolve(Some(measurement.size), item.known_size);
            (size != item.known_size).then_some(measurement)
        }));
        measurements.extend(
            mount
                .measure_only_nodes
                .iter()
                .filter_map(|item| card_painter.render(ui, target, item, callbacks, None)),
        );
        if !measurements.is_empty() {
            finish_mount!();
            measurement_delta = std::mem::take(&mut frame.measurement_delta);
            // This sizing-only pass deliberately mounted no native label or widget hits.
            if self
                .engine
                .publish_frame_hits_reusing(frame, hits.get_mut())
                != jellyflow::PublishHitsOutcome::Published
            {
                discard_or_repaint(ui.ctx(), "canvas sizing hits superseded");
            }
            self.engine
                .begin_frame_into(target, projection.size(), mount);
        }
        let card_painter = CardRenderer {
            hits,
            lock_simplified: self.appearance.lock_simplified_lod_size,
            accessibility: &accessibility,
            editor: &editor,
            engine: &self.engine,
            presentation: &mount.presentation,
            projection,
            is_viewport_moving: viewport_moving,
            motion_kind,
            settled_zoom,
            suppress_text: input.suppress_text,
            canvas_id,
        };
        let mut widgets = WidgetRegions::default();
        measurements.clear();
        let painter = ui.painter_at(rect);
        let lod = mount.lod;
        let paint_layer = |callbacks: &mut FlowCanvasCallbacks<'_, T>,
                           layer,
                           projection: Projection,
                           frame: &FramePlan| {
            if let Some(paint) = &mut callbacks.paint_layer {
                paint(
                    &painter,
                    target,
                    &CanvasPaintContext {
                        layer,
                        hull_scratch,
                        frame,
                        hits,
                        host_part_min_hit_size: {
                            let size = self.appearance.min_hit_sizes.host_part;
                            vec2(size.width, size.height)
                        },
                        clip: painter.clip_rect(),
                        rect,
                        viewport: projection.viewport,
                        viewport_size: projection.size(),
                        lod,
                        visible_canvas: projection
                            .local_rect(rect)
                            .to_canvas_rect(projection.viewport),
                    },
                );
            }
        };
        paint::background(&painter, projection, &self.appearance);
        let behind_backdrop_slot = painter.add(Shape::Noop);
        for item in &mount.backdrop_nodes {
            measurements.extend(card_painter.render(
                ui,
                target,
                item,
                callbacks,
                Some(&mut widgets),
            ));
        }
        let backdrop_art_slot = painter.add(Shape::Noop);
        let exit_slot = painter.add(Shape::Noop);
        let edge_slot = painter.add(Shape::Noop);
        for item in &mount.foreground_nodes {
            measurements.extend(card_painter.render(
                ui,
                target,
                item,
                callbacks,
                Some(&mut widgets),
            ));
        }
        if self.engine.editing_node().is_some()
            && let Some(id) = editor.get()
        {
            self.input.claim_editor(ui.ctx(), id);
        }
        finish_mount!();
        merge_ids(
            &mut measurement_delta.nodes,
            std::mem::take(&mut frame.measurement_delta.nodes),
        );
        merge_ids(
            &mut measurement_delta.ports,
            std::mem::take(&mut frame.measurement_delta.ports),
        );
        frame.measurement_delta = measurement_delta;
        frame.geometry_measured |= !frame.measurement_delta.is_empty();
        let projection = Projection {
            rect,
            viewport: frame.viewport,
        };
        self.visible_node_ids.clear();
        self.visible_node_ids.extend(
            frame
                .backdrop_nodes
                .iter()
                .chain(&frame.foreground_nodes)
                .map(|item| item.id),
        );
        let first_behind = painter
            .ctx()
            .graphics_mut(|graphics| graphics.entry(painter.layer_id()).next_idx());
        paint_layer(
            callbacks,
            CanvasPaintLayer::BehindBackdrop,
            projection,
            frame,
        );
        if self.appearance.hull_style.is_some() || callbacks.hull_style.is_some() {
            for node in frame
                .backdrop_nodes
                .iter()
                .chain(&frame.foreground_nodes)
                .filter(|n| n.is_container)
            {
                let Some(hull) = frame.container_hull(node.id) else {
                    continue;
                };
                let local = callbacks
                    .hull_style
                    .as_mut()
                    .map_or(jellyflow::ContainerHullOverride::Inherit, |resolve| {
                        resolve(target, node.id)
                    });
                if let Some(style) =
                    jellyflow::resolve_container_hull(self.appearance.hull_style.as_ref(), local)
                {
                    hull_scratch.borrow_mut().paint(
                        &painter,
                        projection,
                        hull.path(),
                        style.fill,
                        style
                            .stroke
                            .map(|color| Stroke::new(style.stroke_width, color)),
                        style.dash.map(|[on, off]| (on, off)),
                    );
                }
            }
        }
        insert_backdrop_art(&painter, behind_backdrop_slot, first_behind);
        let debug_layers = match self.debug_overlay {
            jellyflow::DebugOverlayOptions::Active(layers) => Some(layers),
            _ => None,
        };
        let mut edge_painter = EdgePainter {
            batch: edges,
            crossings: self.engine.profile().scene.edge_crossings,
            debug_knockouts: debug_layers
                .filter(|layers| layers.label_obstacles)
                .map(|_| Vec::new()),
            projection,
            clip: painter.clip_rect(),
            reduce_motion: self.engine.is_motion_disabled(),
            appearance: &self.appearance,
            time: input.now,
            pixels_per_point: painter.pixels_per_point(),
        };
        let first_art = painter
            .ctx()
            .graphics_mut(|g| g.entry(painter.layer_id()).next_idx());
        paint_layer(
            callbacks,
            CanvasPaintLayer::AboveBackdrop,
            projection,
            frame,
        );
        let (backdrop, foreground) = cards::adornments(
            target,
            frame,
            projection,
            callbacks,
            &mut hits.borrow_mut(),
            painter.clip_rect(),
            {
                let size = self.appearance.min_hit_sizes.adornment;
                vec2(size.width, size.height)
            },
        );
        painter.extend(backdrop);
        jellyflow::paint::build_interaction_overlay_primitives(
            frame,
            &self.appearance.chrome,
            interaction,
        );
        paint::interaction(
            &painter,
            projection,
            &self.appearance.theme,
            interaction,
            &hits.borrow(),
            crossings,
            true,
            || {},
        );
        insert_backdrop_art(&painter, backdrop_art_slot, first_art);
        painter.extend(foreground);
        let mut overlays = OverlayPainter {
            ui,
            canvas_id,
            projection,
            engine: &mut self.engine,
            appearance: &self.appearance,
            galleys,
            widgets: &mut widgets,
        };
        let attach_rect = overlays.paint_edge_labels(
            target,
            frame,
            callbacks,
            &mut hits.borrow_mut(),
            labels,
            label_scratch,
        );
        paint_layer(
            callbacks,
            CanvasPaintLayer::AboveForeground,
            projection,
            frame,
        );
        // Resolve ink once so overlay placement uses the painted corridor widths.
        let exit_shapes = edge_painter.exits(target, frame, callbacks);
        let (edge_shapes, mut animated) = edge_painter.edges(
            target,
            overlays.engine.view(),
            &frame.edge_plan,
            &frame.presentation,
            callbacks,
            label_scratch,
        );
        placement.set_clearances(
            edge_painter.batch.corridor_half_width,
            self.appearance.chrome.bend_handle_radius,
        );
        let chrome = overlays.measure_and_place_chrome(
            target,
            frame,
            callbacks,
            hits.get_mut(),
            memory,
            placement,
        );
        let indicators = paint::indicators(
            &painter,
            projection,
            frame,
            projection.screen_rect(overlays.engine.safe_viewport_rect(frame.viewport_size)),
            &self.appearance.indicator_style,
            &mut hits.borrow_mut(),
            chrome.pending.placed(),
            indicator_buffers,
        );
        if !frame.exiting_nodes.is_empty() || !exit_shapes.is_empty() {
            painter.set(
                exit_slot,
                paint::exiting(projection, &self.appearance.theme, frame, exit_shapes),
            );
        }
        painter.set(edge_slot, Shape::Vec(edge_shapes));

        animated |= edge_painter.wire(&painter, target, &frame.presentation, callbacks);
        paint::interaction(
            &painter,
            projection,
            &self.appearance.theme,
            interaction,
            &hits.borrow(),
            crossings,
            false,
            || {
                paint::drop_preview(
                    &painter,
                    projection,
                    &self.appearance,
                    frame,
                    target,
                    attach_rect,
                    drop_preview,
                    callbacks,
                )
            },
        );
        // Rings consume frame-local corner hints before publication exchanges the hit buffers.
        let accepted = overlays
            .engine
            .publish_frame_hits_reusing(frame, hits.get_mut())
            == jellyflow::PublishHitsOutcome::Published;
        if accepted {
            *memory = chrome.pending.published(frame);
        } else {
            discard_or_repaint(overlays.ui.ctx(), "canvas hits superseded");
        }
        let pick_hover = |engine: &CanvasEngine| {
            input.hover_pos.map(|pos| {
                engine
                    .hit_plan()
                    .unwrap_or(&frame.hit_plan)
                    .pick_detail(engine.view(), target, projection.local(pos))
                    .part
            })
        };
        self.hovered_part = pick_hover(overlays.engine);
        let hovered = self
            .hovered_part
            .map_or(HitTarget::Background, CanvasPart::target);
        for indicator in indicators.filter(|_| accepted) {
            if let Some((item, id)) = indicator.paint(
                overlays.ui,
                &painter,
                canvas_id,
                &self.appearance.theme,
                hovered,
                formatter,
            ) {
                // egui reports Enter, Space and AccessKit Click as synthetic clicks.
                if input.keyboard_blocked
                    && !overlays.ui.input(|i| {
                        i.has_accesskit_action_request(id, egui::accesskit::Action::Click)
                    })
                {
                    continue;
                }
                let policy = overlays
                    .engine
                    .profile()
                    .interaction
                    .offscreen_indicator_click_policy;
                if policy != jellyflow::OffscreenIndicatorClickPolicy::Focus {
                    input.events.push(CanvasEvent::OffscreenIndicatorClicked {
                        representative: item.representative,
                        count: item.count,
                        includes_selected: item.includes_selected,
                    });
                }
                if policy != jellyflow::OffscreenIndicatorClickPolicy::EmitEvent {
                    let options = jellyflow::FocusOptions::default()
                        .with_transition(overlays.engine.effective_motion().camera);
                    let effects =
                        overlays
                            .engine
                            .focus_node_with(target, item.representative, options);
                    input.events.extend(effects.events);
                    if effects.redraw {
                        overlays.ui.ctx().request_repaint();
                    }
                }
            }
        }
        if accepted {
            overlays.paint_chrome(target, frame, callbacks, chrome);
        }
        // Native chrome registers its overlays after interaction paint.
        if callbacks.selection_overlay.is_some()
            || callbacks.node_hover_chrome.is_some()
            || callbacks.edge_hover_action.is_some()
        {
            self.hovered_part = pick_hover(overlays.engine);
        }

        let debug_knockouts = edge_painter.debug_knockouts;
        self.input.finish_frame(widgets);
        self.paint_minimap(
            &painter,
            target,
            frame,
            projection,
            callbacks,
            minimap_overlay,
        );
        if let (Some(payload), Some(pos)) = (self.active_external_drag(), input.hover_pos)
            && !matches!(
                self.hovered_part,
                Some(CanvasPart::Occluder | CanvasPart::Overlay(_))
            )
        {
            paint_drag_ghost(ui, &response, payload, pos, &self.appearance);
        }

        if let Some(layers) = debug_layers {
            paint::debug::paint(
                &painter,
                projection,
                &self.engine,
                target,
                frame,
                frame
                    .edge_labels()
                    .iter()
                    .map(|item| item.edge)
                    .collect::<rustc_hash::FxHashSet<_>>()
                    .into_iter()
                    .flat_map(|id| label_scratch.knockouts_for_edge(id))
                    .chain(debug_knockouts.iter().flatten())
                    .copied(),
                layers,
            );
        }
        accessibility.describe_canvas(
            ui,
            &response,
            canvas_id,
            frame,
            projection,
            self.engine.view(),
        );
        let cursor = input.cursor.unwrap_or(frame.presentation.cursor);
        let over_hud = matches!(
            self.hovered_part,
            Some(CanvasPart::Occluder | CanvasPart::Overlay(_))
        );
        if self.engine.captured_button().is_some()
            || (self.active_external_drag().is_some() && !over_hud)
            || (response.contains_pointer()
                && input.hover_pos.is_some()
                && !over_hud
                && !input.yields_cursor
                && ui.ctx().dragged_id().is_none())
        {
            ui.ctx().set_cursor_icon(input::cursor_icon(cursor));
        }
        self.engine.set_animated_edges_visible(animated);
        let pending = self.engine.take_pending_effects();
        input
            .committed_receipts
            .extend(pending.committed_receipts().cloned());
        input.events.extend(pending.events);
        self.reconcile_viewport_settle(document, input.now, &mut input.events);
        let wake = self.wake_demand();
        if input.focused && (wake.redraw || wake.needs_visual_frame()) {
            ui.ctx().request_repaint();
        }
        if input.focused
            && let Some((_, deadline)) = self.viewport_settle_deadline
        {
            let remaining = (deadline - input.now).max(0.001);
            ui.ctx().request_repaint_after(
                Duration::try_from_secs_f32(remaining as f32).unwrap_or(Duration::MAX),
            );
        }
        self.last_rendered = Some(RenderedFrame {
            frame_nr: ui.ctx().cumulative_frame_nr(),
            pass_nr: ui.ctx().cumulative_pass_nr(),
            viewport_id: ui.ctx().viewport_id(),
            document: target.document_key(),
            revisions: target.revisions(),
            scene_rev: self.engine.view().scene_rev(),
        });
        let stats = frame.stats;
        let measurement_delta = std::mem::take(&mut frame.measurement_delta);
        self.frame_buffers = Some(buffers);
        self.complete_response(
            response,
            document,
            input,
            stats,
            measurement_delta,
            animated,
        )
    }

    fn complete_response(
        &mut self,
        response: Response,
        document: DocumentKey,
        mut input: input::FrameInputEffects,
        stats: jellyflow::FrameStats,
        measurement_delta: jellyflow::MeasurementDelta,
        animated: bool,
    ) -> FlowCanvasResponse {
        let viewport_settled = input.events.iter().rev().find_map(|event| match event {
            CanvasEvent::ViewportSettled(snapshot) => Some(*snapshot),
            _ => None,
        });
        let mut paste_requests = input.paste_requests.into_iter();
        input.committed_receipts.splice(
            ..0,
            self.pending_receipts
                .drain(..)
                .filter_map(|(key, receipt)| (key == document).then_some(receipt)),
        );
        FlowCanvasResponse {
            stats,
            response,
            events: input.events,
            changed: !input.committed_receipts.is_empty(),
            committed_receipts: input.committed_receipts,
            measurement_delta,
            paste_request: paste_requests.next(),
            paste_images: input.paste_images,
            additional_paste_requests: paste_requests.collect(),
            drop_handled: input.drop_handled,
            animated,
            hovered_part: self.hovered_part,
            viewport_settled,
            external_release: input.external_release,
        }
    }
}

fn merge_ids(ids: &mut Vec<NodeId>, more: Vec<NodeId>) {
    if ids.is_empty() {
        *ids = more;
    } else if !more.is_empty() {
        let mut seen: rustc_hash::FxHashSet<_> = ids.iter().copied().collect();
        ids.extend(more.into_iter().filter(|id| seen.insert(*id)));
    }
}

fn discard_or_repaint(ctx: &egui::Context, reason: &'static str) {
    ctx.request_discard(reason);
    if !ctx.will_discard() {
        ctx.request_repaint();
    }
}

// Only FullOutput is free of live ShapeIdx references. Move multi-clip art
// there, after egui has finished updating foreground widgets and text ranges.
#[derive(Default)]
struct BackdropOrder;

struct BackdropRange {
    offset: usize,
    count: usize,
}

impl egui::Plugin for BackdropOrder {
    fn debug_name(&self) -> &'static str {
        "Jellyflow backdrop order"
    }

    fn output_hook(&mut self, _: &egui::Context, output: &mut egui::FullOutput) {
        let shapes = &mut output.shapes;
        let mut insertions = Vec::new();
        for i in 0..shapes.len() {
            if let Shape::Callback(marker) = &shapes[i].shape
                && let Some(&BackdropRange { offset, count }) = marker.callback.downcast_ref()
            {
                shapes[i].shape = Shape::Noop;
                if let Some(range) =
                    shapes.get_mut(i..i.saturating_add(offset).saturating_add(count))
                {
                    debug_assert_eq!(range.len(), offset + count);
                    // Extract every source before moving any slot. Two delayed layers may span
                    // each other's destination slots on the same paint list.
                    let art: Vec<_> = range[offset..]
                        .iter_mut()
                        .map(|entry| {
                            std::mem::replace(
                                entry,
                                egui::epaint::ClippedShape::new(Rect::NOTHING, Shape::Noop),
                            )
                        })
                        .collect();
                    insertions.push((i, art));
                }
            }
        }
        for (slot, art) in insertions.into_iter().rev() {
            shapes.splice(slot..=slot, art);
        }
    }
}

fn insert_backdrop_art(
    painter: &egui::Painter,
    slot: egui::layers::ShapeIdx,
    first: egui::layers::ShapeIdx,
) {
    use egui::layers::ShapeIdx;
    let range = painter.ctx().graphics_mut(|graphics| {
        let list = graphics.entry(painter.layer_id());
        let end = list.next_idx().0;
        {
            let mut entries = list.all_entries().skip(first.0);
            let first_entry = entries.next()?;
            if entries.any(|entry| {
                entry.clip_rect != first_entry.clip_rect
                    || entry.transform_after_tessellation
                        != first_entry.transform_after_tessellation
            }) {
                return Some(BackdropRange {
                    offset: first.0 - slot.0,
                    count: end - first.0,
                });
            }
        }
        // A single clip fits in the reserved slot, without a post-pass move.
        let mut art = Vec::with_capacity(end - first.0);
        for i in first.0..end {
            list.mutate_shape(ShapeIdx(i), |entry| {
                art.push(std::mem::replace(&mut entry.shape, Shape::Noop));
            });
        }
        let mut entry = egui::epaint::ClippedShape::new(Rect::NOTHING, Shape::Noop);
        list.mutate_shape(first, |source| std::mem::swap(source, &mut entry));
        entry.shape = if art.len() == 1 {
            art.pop().unwrap()
        } else {
            Shape::Vec(art)
        };
        list.mutate_shape(slot, |reserved| *reserved = entry);
        None
    });
    if let Some(range) = range {
        painter.ctx().plugin_or_default::<BackdropOrder>();
        painter.set(
            slot,
            Shape::Callback(egui::PaintCallback {
                rect: painter.clip_rect(),
                callback: std::sync::Arc::new(range),
            }),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{FullOutput, PaintCallback, Plugin, epaint::ClippedShape};
    use std::sync::Arc;

    fn marker(offset: usize, count: usize) -> ClippedShape {
        ClippedShape::new(
            Rect::EVERYTHING,
            Shape::Callback(PaintCallback {
                rect: Rect::EVERYTHING,
                callback: Arc::new(BackdropRange { offset, count }),
            }),
        )
    }

    fn circle(color: Color32, inset: f32) -> ClippedShape {
        ClippedShape::new(
            Rect::from_min_size(Pos2::ZERO, Vec2::splat(160.)).shrink(inset),
            Shape::circle_filled(Pos2::ZERO, 4., color),
        )
    }

    #[test]
    fn pruned_backdrop_output_and_overflowing_offsets_are_safe() {
        for (offset, count) in [(2, 1), (usize::MAX, 2), (1, usize::MAX)] {
            let mut output = FullOutput {
                shapes: vec![marker(offset, count), circle(Color32::BLUE, 0.)],
                ..FullOutput::default()
            };
            let card = output.shapes[1].clone();
            BackdropOrder.output_hook(&egui::Context::default(), &mut output);
            assert_eq!(output.shapes[0].shape, Shape::Noop);
            assert_eq!(output.shapes[1], card);
        }
    }

    #[test]
    fn delayed_layers_keep_their_own_clip_and_order_when_ranges_overlap() {
        let a = circle(Color32::RED, 0.);
        let b = circle(Color32::GREEN, 20.);
        let cards = [circle(Color32::BLUE, 0.), circle(Color32::GOLD, 0.)];
        let mut output = FullOutput {
            shapes: vec![
                marker(4, 1),
                cards[0].clone(),
                marker(3, 1),
                cards[1].clone(),
                a.clone(),
                b.clone(),
            ],
            ..FullOutput::default()
        };
        BackdropOrder.output_hook(&egui::Context::default(), &mut output);
        let ink: Vec<_> = output
            .shapes
            .into_iter()
            .filter(|shape| shape.shape != Shape::Noop)
            .collect();
        assert_eq!(ink, [a, cards[0].clone(), b, cards[1].clone()]);
    }
}
