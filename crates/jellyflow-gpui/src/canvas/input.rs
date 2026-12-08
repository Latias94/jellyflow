use std::time::Instant;

use gpui_kit::base::TextSelection;
use gpui_kit::{
    App, Context, CursorStyle, DragMoveEvent, Modifiers, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, PinchEvent, Pixels, Point, ScrollEvent, Window,
};
use jellyflow::{
    CanvasEngine, CanvasEvent, CanvasHitTarget, CanvasInputSession, CanvasView, ChangeBatch,
    ChangeOrigin, ConnectionEndpoint, ConnectionValidator, CursorHint, DropIntent, EdgeAnchor,
    EdgeKind, GraphChange, InteractionConfig, MiniMapProjection, ModifiersState, PointerButton,
    PointerCaptureEffect, SessionEffects, ToolMode, ViewDelta, ViewPoint, ViewSize,
    ViewportTransform,
};

use crate::node::ExternalDragPayload;
use crate::paint::minimap_panel_rect;
use crate::source::CanvasDataSource;

use super::{FlowCanvas, FlowCanvasEvent};

impl<S: CanvasDataSource> FlowCanvas<S> {
    pub(super) fn cancel_all_gestures(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut needs_notify = self.minimap_drag.take().is_some();
        self.captured_button = None;
        self.pending_double_click = None;

        if self.active_external_drag.take().is_some() {
            let ext_effects = self.engine.borrow_mut().session.on_external_drag_cancel();
            self.apply_session_effects(ext_effects, window, cx);
            needs_notify = true;
        }
        let effects = self.engine.borrow_mut().session.on_cancel();
        if effects.needs_redraw || effects.capture == PointerCaptureEffect::Release {
            self.apply_session_effects(effects, window, cx);
        } else if needs_notify {
            self.cursor = {
                let engine = self.engine.borrow();
                resolve_cursor(&engine.session, engine.session.controller().cursor_hint())
            };
            cx.notify();
        }
    }

    pub(super) fn cancel_external_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_external_drag.take().is_some() {
            let effects = self.engine.borrow_mut().session.on_external_drag_cancel();
            self.apply_session_effects(effects, window, cx);
        }
    }

    fn local_point(&self, window_pos: Point<Pixels>) -> ViewPoint {
        let origin = self.viewport_bounds.get().origin;
        ViewPoint::new(
            (window_pos.x - origin.x).as_f32(),
            (window_pos.y - origin.y).as_f32(),
        )
    }

    pub(super) fn apply_session_effects(
        &mut self,
        effects: SessionEffects,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match effects.capture {
            PointerCaptureEffect::Capture(button) => self.captured_button = Some(button),
            PointerCaptureEffect::Release => self.captured_button = None,
            PointerCaptureEffect::NoChange => {}
        }
        self.cursor = {
            let engine = self.engine.borrow();
            resolve_cursor(&engine.session, effects.cursor)
        };

        let mut batch = effects.batch.clone();
        // If a single dragged node was dropped onto an edge (`DropIntent::SpliceEdge`) and a
        // host `EdgeSpliceResolver` is installed, append `GraphChange::SpliceNodeOntoEdge` into
        // the exact same `ChangeBatch` so node movement + edge splice execute in ONE atomic Undo!
        if let Some(resolver) = self.edge_splice_resolver.clone() {
            for ev in &effects.events {
                if let CanvasEvent::DropCommitted {
                    preview,
                    dragged_nodes,
                    external_payload_id: None,
                } = ev
                    && let DropIntent::SpliceEdge { edge, .. } = preview.intent
                    && dragged_nodes.len() == 1
                    && let Some((in_anchor, out_anchor)) =
                        resolver(&self.source, edge, dragged_nodes[0], cx)
                {
                    batch.changes.push(GraphChange::SpliceNodeOntoEdge {
                        edge,
                        node: dragged_nodes[0],
                        in_anchor,
                        out_anchor,
                    });
                }
            }
        }

        let mut mutation_applied = true;
        let mut pruned_selection = None;
        if !batch.is_empty() {
            let report = self.source.update(cx, |src, src_cx| {
                let report = src.apply_change_batch(&batch);
                if report.applied {
                    src_cx.notify();
                }
                report
            });
            {
                let mut engine = self.engine.borrow_mut();
                let src = self.source.read(cx);
                let prev = engine.view.selection.clone();
                engine.sync(src);
                if engine.view.selection != prev {
                    pruned_selection = Some(engine.view.selection.clone());
                }
            }
            mutation_applied = report.applied;
            if report.applied {
                cx.emit(FlowCanvasEvent::GraphMutated);
            } else {
                cx.emit(FlowCanvasEvent::MutationRejected(report));
            }
        }

        self.prune_editing_node();
        let mut emitted_selection = false;
        for ev in effects.events {
            if !mutation_applied
                && matches!(
                    ev,
                    CanvasEvent::DropCommitted {
                        external_payload_id: None,
                        ..
                    } | CanvasEvent::EdgesCut { .. }
                )
            {
                continue;
            }
            if matches!(ev, CanvasEvent::SelectionChanged { .. }) {
                emitted_selection = true;
            }
            cx.emit(FlowCanvasEvent::Engine(ev));
        }
        if !emitted_selection && let Some(selection) = pruned_selection {
            cx.emit(FlowCanvasEvent::Engine(CanvasEvent::SelectionChanged {
                selection,
                origin: ChangeOrigin::User,
            }));
        }
        if let Some(wire) = effects.dropped_wire {
            cx.emit(FlowCanvasEvent::WireDropped(wire));
        }
        if let Some(menu) = effects.context_menu {
            cx.emit(FlowCanvasEvent::ContextMenu(menu));
        }
        if effects.needs_tick {
            self.ensure_tick_scheduled(window, cx);
        }
        if effects.needs_redraw || !batch.is_empty() {
            cx.notify();
        }
    }

    pub(super) fn ensure_tick_scheduled(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tick_scheduled.get() || !self.engine.borrow().session.needs_tick() {
            return;
        }
        self.tick_scheduled.set(true);
        if self.last_tick_at.is_none() {
            self.last_tick_at = Some(Instant::now());
        }
        let weak = cx.entity().downgrade();
        let flag = self.tick_scheduled.clone();
        window.on_next_frame(move |window, cx| {
            flag.set(false);
            let _ = weak.update(cx, |this, cx| {
                this.on_animation_frame(window, cx);
            });
        });
    }

    fn on_animation_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_external_drag.is_some() && !cx.has_active_drag() {
            self.cancel_external_drag(window, cx);
            if !self.engine.borrow().session.needs_tick() {
                self.last_tick_at = None;
                return;
            }
        }

        let now = Instant::now();
        let dt_secs = self
            .last_tick_at
            .map_or(1.0 / 60.0, |prev| {
                now.saturating_duration_since(prev).as_secs_f32()
            })
            .clamp(0.001, 0.05);
        self.last_tick_at = Some(now);

        let vp_size = self.viewport_size();
        let effects = {
            let mut engine = self.engine.borrow_mut();
            let src = self.source.read(cx);
            let policy = self.effective_policy(src);
            let validate = |from: ConnectionEndpoint, to: ConnectionEndpoint, kind: EdgeKind| {
                src.validate_custom_connection(from, to, kind)
            };
            let validator: Option<ConnectionValidator<'_>> = Some(&validate);
            let CanvasEngine { view, session } = &mut *engine;
            session.on_tick(src, view, dt_secs, vp_size, &policy, validator)
        };
        if !effects.needs_tick {
            self.last_tick_at = None;
        }
        self.apply_session_effects(effects, window, cx);
    }

    fn hit_test_layer(
        &self,
        src: &S,
        view: &mut CanvasView,
        config: InteractionConfig,
        pos: ViewPoint,
    ) -> CanvasHitTarget {
        let port_radius = config.connection_acquire_radius_px * 0.7;
        let edge_radius = config.edge_pick_radius_px;

        let pres = self.last_presentation.borrow();
        if pres.node_visual_overrides.is_empty() {
            return view.pick_layer(src, pos, port_radius, edge_radius);
        }

        // During active layout animation, test moving nodes against their live painted frame
        // rectangles and mask out their stale canonical index entries.
        let plan = self.last_layout_plan.borrow();
        if let Some(pid) = view.pick_port(src, pos, port_radius, |port| {
            !pres.node_visual_overrides.contains_key(&port.node)
        }) {
            return CanvasHitTarget::Port(pid);
        }
        for item in plan.foreground_nodes.iter().rev() {
            if pres.node_visual_overrides.contains_key(&item.id)
                && rect_contains_view_point(item.screen_rect(), pos)
            {
                return CanvasHitTarget::ForegroundNode(item.id);
            }
        }
        let static_hit = view.pick_layer(src, pos, port_radius, edge_radius);
        match static_hit {
            CanvasHitTarget::ForegroundNode(nid) | CanvasHitTarget::BackdropNode(nid)
                if pres.node_visual_overrides.contains_key(&nid) =>
            {
                // The node visually moved elsewhere; fall through to edge, animated backdrop, or
                // background.
                if let Some(eid) = view.pick_edge(src, pos, edge_radius) {
                    return CanvasHitTarget::Edge(eid);
                }
                for item in plan.backdrop_nodes.iter().rev() {
                    if pres.node_visual_overrides.contains_key(&item.id)
                        && rect_contains_view_point(item.screen_rect(), pos)
                    {
                        return CanvasHitTarget::BackdropNode(item.id);
                    }
                }
                CanvasHitTarget::Background
            }
            other => {
                if other == CanvasHitTarget::Background {
                    for item in plan.backdrop_nodes.iter().rev() {
                        if pres.node_visual_overrides.contains_key(&item.id)
                            && rect_contains_view_point(item.screen_rect(), pos)
                        {
                            return CanvasHitTarget::BackdropNode(item.id);
                        }
                    }
                }
                other
            }
        }
    }

    pub(super) fn handle_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pending_double_click = None;
        let prev_focus = self.focus_before_press.borrow_mut().take();
        let now_focus = window.focused(cx);
        if now_focus.is_some()
            && now_focus != prev_focus
            && now_focus.as_ref() != Some(&self.focus_handle)
            && self.focus_handle.contains_focused(window, cx)
        {
            // An embedded focusable child inside a card claimed focus on this press.
            return;
        }
        if self.tool_mode() == ToolMode::Passthrough {
            return;
        }

        window.focus(&self.focus_handle, cx);
        let pos = self.local_point(event.position);
        let modifiers = convert_modifiers(event.modifiers, cx);
        let button = convert_mouse_button(event.button);

        // 1. MiniMap click / drag takes priority on left button.
        if button == PointerButton::Left {
            let vp_size = self.viewport_size();
            if let Some(panel_rect) = minimap_panel_rect(vp_size, &self.appearance)
                && rect_contains_view_point(panel_rect, pos)
            {
                let proj_opt = {
                    let engine = self.engine.borrow();
                    let src = self.source.read(cx);
                    let pres = self.last_presentation.borrow();
                    MiniMapProjection::world_bounds(src, &engine.view, &pres, vp_size)
                        .and_then(|world| MiniMapProjection::build(world, panel_rect, 8.0))
                };
                if let Some(proj) = proj_opt {
                    self.minimap_drag = Some(proj);
                    self.pan_viewport_from_minimap(proj, pos, vp_size, window, cx);
                    cx.notify();
                    return;
                }
            }
        }

        // 2. Hit-test post-flush resize handles, bend handles, and reconnect knobs on left click.
        if button == PointerButton::Left {
            let plan = self.last_layout_plan.borrow().clone();
            if self.appearance.show_resize_handles
                && let Some(handle) = plan
                    .resize_handles
                    .iter()
                    .find(|h| h.screen_pos.distance_to(pos) <= 9.0)
            {
                let effects = {
                    let mut engine = self.engine.borrow_mut();
                    let src = self.source.read(cx);
                    let policy = self.effective_policy(src);
                    let CanvasEngine { view, session } = &mut *engine;
                    session.on_resize_handle_down(
                        src,
                        view,
                        handle.node,
                        handle.handle,
                        pos,
                        &policy,
                    )
                };
                self.apply_session_effects(effects, window, cx);
                return;
            }
            if self.appearance.show_bend_handles
                && let Some(bend) = plan
                    .bend_handles
                    .iter()
                    .find(|b| b.screen_pos.distance_to(pos) <= 9.0)
            {
                // Double-clicking a customized orthogonal/smooth-step bend handle resets it to auto.
                if event.click_count >= 2 && bend.has_custom_center {
                    let reset_route =
                        self.source
                            .read(cx)
                            .edge(bend.edge)
                            .and_then(|e| match e.route {
                                jellyflow::EdgeRoute::Orthogonal {
                                    offset,
                                    step_position,
                                    ..
                                } => Some(jellyflow::EdgeRoute::Orthogonal {
                                    offset,
                                    step_position,
                                    center: None,
                                }),
                                jellyflow::EdgeRoute::SmoothStep {
                                    offset,
                                    border_radius,
                                    step_position,
                                    ..
                                } => Some(jellyflow::EdgeRoute::SmoothStep {
                                    offset,
                                    border_radius,
                                    step_position,
                                    center: None,
                                }),
                                _ => None,
                            });
                    if let Some(route) = reset_route {
                        let batch = ChangeBatch::new(
                            vec![GraphChange::SetEdgeRoute {
                                edge: bend.edge,
                                route,
                                waypoints: None,
                            }],
                            None,
                        );
                        let report = self.source.update(cx, |src, src_cx| {
                            let r = src.apply_change_batch(&batch);
                            if r.applied {
                                src_cx.notify();
                            }
                            r
                        });
                        self.sync_now(cx);
                        if report.applied {
                            cx.emit(FlowCanvasEvent::GraphMutated);
                        } else {
                            cx.emit(FlowCanvasEvent::MutationRejected(report));
                        }
                        return;
                    }
                }
                let effects = {
                    let mut engine = self.engine.borrow_mut();
                    let src = self.source.read(cx);
                    let policy = self.effective_policy(src);
                    let CanvasEngine { view, session } = &mut *engine;
                    session.on_edge_bend_down(src, view, bend.edge, pos, &policy)
                };
                self.apply_session_effects(effects, window, cx);
                return;
            }
            if self.appearance.show_reconnect_knobs
                && let Some(knob) = plan
                    .reconnect_knobs
                    .iter()
                    .find(|k| k.screen_pos.distance_to(pos) <= 9.0)
            {
                let effects = {
                    let mut engine = self.engine.borrow_mut();
                    let src = self.source.read(cx);
                    let policy = self.effective_policy(src);
                    let CanvasEngine { view, session } = &mut *engine;
                    session.on_edge_reconnect_down(
                        src,
                        view,
                        knob.edge,
                        knob.endpoint,
                        pos,
                        &policy,
                    )
                };
                self.apply_session_effects(effects, window, cx);
                return;
            }
        }

        // 2.5. Yield left-button gestures over selectable card text (from `ctx.selectable_text`)
        // to GPUI's window text selection unless a canvas-wide pan/lasso/cut tool is active.
        let intercept = if button == PointerButton::Left {
            let eng = self.engine.borrow();
            eng.session.should_intercept_canvas_left_down()
                || matches!(eng.session.tool_mode(), ToolMode::Lasso | ToolMode::Cut)
        } else {
            false
        };
        if button == PointerButton::Left {
            if intercept {
                TextSelection::end(window, cx);
            } else if TextSelection::is_selectable_at(event.position, window, cx) {
                return;
            }
        }

        // 3. Arm deferred double-click so it fires on button release ONLY after confirming
        // the pointer did not transition into a drag (preventing accidental triggers during
        // rapid click-then-drag gestures).
        self.pending_double_click = None;
        if button == PointerButton::Left && event.click_count >= 2 && !intercept && !modifiers.any()
        {
            self.pending_double_click = Some(pos);
        }

        // 4. Unified layered hit testing (Port -> ForegroundNode -> Edge -> BackdropNode -> Background).
        if button == PointerButton::Left && !intercept {
            let hit = {
                let mut engine = self.engine.borrow_mut();
                let src = self.source.read(cx);
                let config = engine.session.controller().config;
                self.hit_test_layer(src, &mut engine.view, config, pos)
            };
            match hit {
                CanvasHitTarget::Port(port_id) => {
                    let effects = {
                        let mut engine = self.engine.borrow_mut();
                        let src = self.source.read(cx);
                        let policy = self.effective_policy(src);
                        let validate =
                            |from: ConnectionEndpoint, to: ConnectionEndpoint, kind: EdgeKind| {
                                src.validate_custom_connection(from, to, kind)
                            };
                        let validator: Option<ConnectionValidator<'_>> = Some(&validate);
                        let CanvasEngine { view, session } = &mut *engine;
                        session.on_port_pointer_down(src, view, port_id, pos, &policy, validator)
                    };
                    self.apply_session_effects(effects, window, cx);
                    return;
                }
                CanvasHitTarget::ForegroundNode(node_id)
                | CanvasHitTarget::BackdropNode(node_id) => {
                    let effects = {
                        let mut engine = self.engine.borrow_mut();
                        let src = self.source.read(cx);
                        let policy = self.effective_policy(src);
                        let CanvasEngine { view, session } = &mut *engine;
                        if session.tool_mode() == ToolMode::Connect {
                            let kind = session.controller().config.default_node_edge_kind;
                            let validate =
                                |from: ConnectionEndpoint, to: ConnectionEndpoint, k: EdgeKind| {
                                    src.validate_custom_connection(from, to, k)
                                };
                            let validator: Option<ConnectionValidator<'_>> = Some(&validate);
                            session.on_node_connect_down(
                                src,
                                view,
                                node_id,
                                EdgeAnchor::default(),
                                kind,
                                pos,
                                &policy,
                                validator,
                            )
                        } else {
                            session.on_node_drag_down(src, view, node_id, pos, modifiers, &policy)
                        }
                    };
                    self.apply_session_effects(effects, window, cx);
                    return;
                }
                CanvasHitTarget::Edge(_) | CanvasHitTarget::Background => {}
            }
        }

        // 5. Fallback to canvas background / edge hit.
        let effects = {
            let mut engine = self.engine.borrow_mut();
            let src = self.source.read(cx);
            let policy = self.effective_policy(src);
            let CanvasEngine { view, session } = &mut *engine;
            session.on_canvas_pointer_down(src, view, button, pos, modifiers, &policy)
        };
        self.apply_session_effects(effects, window, cx);
    }

    pub(super) fn handle_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pos = self.local_point(event.position);
        let vp_size = self.viewport_size();
        if let Some(proj) = self.minimap_drag {
            if event.pressed_button != Some(MouseButton::Left) {
                self.minimap_drag = None;
                cx.notify();
                return;
            }
            self.pan_viewport_from_minimap(proj, pos, vp_size, window, cx);
            return;
        }
        if let Some(captured) = self.captured_button {
            let expected = pointer_to_mouse_button(captured);
            if event.pressed_button != Some(expected) {
                // Button was released outside OS delivery; finish gesture cleanly.
                self.pending_double_click = None;
                let effects = {
                    let mut engine = self.engine.borrow_mut();
                    let src = self.source.read(cx);
                    let policy = self.effective_policy(src);
                    let validate =
                        |from: ConnectionEndpoint, to: ConnectionEndpoint, kind: EdgeKind| {
                            src.validate_custom_connection(from, to, kind)
                        };
                    let validator: Option<ConnectionValidator<'_>> = Some(&validate);
                    let CanvasEngine { view, session } = &mut *engine;
                    session.on_pointer_up(src, view, Some(captured), pos, &policy, validator)
                };
                self.apply_session_effects(effects, window, cx);
                return;
            }
        }
        let modifiers = convert_modifiers(event.modifiers, cx);
        let effects = {
            let mut engine = self.engine.borrow_mut();
            let src = self.source.read(cx);
            let policy = self.effective_policy(src);
            let validate = |from: ConnectionEndpoint, to: ConnectionEndpoint, kind: EdgeKind| {
                src.validate_custom_connection(from, to, kind)
            };
            let validator: Option<ConnectionValidator<'_>> = Some(&validate);
            let CanvasEngine { view, session } = &mut *engine;
            let eff = session.on_pointer_move_with_modifiers(
                src, view, pos, vp_size, modifiers, &policy, validator,
            );
            if let Some(down_pos) = self.pending_double_click {
                let threshold = session.controller().config.node_drag_threshold_px.max(4.0);
                if down_pos.distance_to(pos) >= threshold
                    || !session.controller().is_pending_click_or_idle()
                {
                    self.pending_double_click = None;
                }
            }
            eff
        };
        self.apply_session_effects(effects, window, cx);

        // Provide immediate hover cursor affordances over interactive chrome (minimap, resize
        // handles, edge bend handles, and reconnect knobs) when no gesture is captured.
        if self.captured_button.is_none() && self.minimap_drag.is_none() {
            let chrome_cursor = self.hover_chrome_cursor(pos, vp_size);
            if let Some(hint) = chrome_cursor
                && self.cursor != hint
            {
                self.cursor = hint;
                cx.notify();
            }
        }
    }

    fn hover_chrome_cursor(&self, pos: ViewPoint, vp_size: ViewSize) -> Option<CursorHint> {
        if let Some(panel_rect) = minimap_panel_rect(vp_size, &self.appearance)
            && rect_contains_view_point(panel_rect, pos)
        {
            return Some(CursorHint::Grab);
        }
        let plan = self.last_layout_plan.borrow();
        if self.appearance.show_resize_handles
            && let Some(handle) = plan
                .resize_handles
                .iter()
                .find(|h| h.screen_pos.distance_to(pos) <= 9.0)
        {
            return Some(handle.handle.cursor_hint());
        }
        if self.appearance.show_bend_handles
            && plan
                .bend_handles
                .iter()
                .any(|b| b.screen_pos.distance_to(pos) <= 9.0)
        {
            return Some(CursorHint::Move);
        }
        if self.appearance.show_reconnect_knobs
            && plan
                .reconnect_knobs
                .iter()
                .any(|k| k.screen_pos.distance_to(pos) <= 9.0)
        {
            return Some(CursorHint::Crosshair);
        }
        None
    }

    pub(super) fn handle_mouse_up(
        &mut self,
        event: &MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let button = convert_mouse_button(event.button);
        if button == PointerButton::Left && self.minimap_drag.take().is_some() {
            self.pending_double_click = None;
            cx.notify();
            return;
        }
        let pos = self.local_point(event.position);
        let pending_dbl = if button == PointerButton::Left {
            self.pending_double_click.take()
        } else {
            None
        };
        let (effects, fire_dbl) = {
            let mut engine = self.engine.borrow_mut();
            let src = self.source.read(cx);
            let policy = self.effective_policy(src);
            let validate = |from: ConnectionEndpoint, to: ConnectionEndpoint, kind: EdgeKind| {
                src.validate_custom_connection(from, to, kind)
            };
            let validator: Option<ConnectionValidator<'_>> = Some(&validate);
            let CanvasEngine { view, session } = &mut *engine;
            let threshold = session.controller().config.node_drag_threshold_px.max(4.0);
            let was_click = session.controller().is_pending_click_or_idle();
            let effects = session.on_pointer_up(src, view, Some(button), pos, &policy, validator);
            let fire_dbl = was_click
                && effects.batch.is_empty()
                && pending_dbl.is_some_and(|down| down.distance_to(pos) < threshold);
            (effects, fire_dbl)
        };
        self.apply_session_effects(effects, window, cx);
        if fire_dbl {
            let dbl_effects = {
                let mut engine = self.engine.borrow_mut();
                let src = self.source.read(cx);
                let CanvasEngine { view, session } = &mut *engine;
                session.on_double_click(src, view, pos)
            };
            self.apply_session_effects(dbl_effects, window, cx);
        }
    }

    pub(super) fn handle_mouse_up_out(
        &mut self,
        event: &MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pending_double_click = None;
        self.cancel_external_drag(window, cx);
        self.handle_mouse_up(event, window, cx);
    }

    pub(super) fn handle_hover(
        &mut self,
        hovered: &bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !*hovered {
            self.pending_double_click = None;
            let effects = self.engine.borrow_mut().session.on_pointer_leave();
            self.apply_session_effects(effects, window, cx);
        }
    }

    pub(super) fn handle_scroll(
        &mut self,
        event: &ScrollEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pos = self.local_point(event.position);
        let delta_px = event.delta.pixel_delta(window.line_height());
        let modifiers = convert_modifiers(event.modifiers, cx);
        let effects = {
            let mut engine = self.engine.borrow_mut();
            let CanvasEngine { view, session } = &mut *engine;
            session.on_wheel(
                view,
                ViewDelta::new(delta_px.x.as_f32(), delta_px.y.as_f32()),
                pos,
                modifiers,
            )
        };
        self.apply_session_effects(effects, window, cx);
    }

    pub(super) fn handle_pinch(
        &mut self,
        event: &PinchEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let scale = 1.0 + event.delta;
        if !scale.is_finite() || scale <= 0.0 {
            return;
        }
        let pos = self.local_point(event.position);
        let effects = {
            let mut engine = self.engine.borrow_mut();
            let CanvasEngine { view, session } = &mut *engine;
            session.on_pinch(view, scale, pos)
        };
        self.apply_session_effects(effects, window, cx);
    }

    pub(super) fn handle_external_drag_move(
        &mut self,
        event: &DragMoveEvent<ExternalDragPayload>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // GPUI delivers `DragMoveEvent` in capture phase even while the pointer is still inside a
        // sibling pane (e.g. Document Reader). Gate strictly on `event.bounds`.
        if !event.bounds.contains(&event.event.position) {
            self.cancel_external_drag(window, cx);
            return;
        }

        let payload = event.drag(cx).clone();
        let pos = ViewPoint::new(
            (event.event.position.x - event.bounds.origin.x).as_f32(),
            (event.event.position.y - event.bounds.origin.y).as_f32(),
        );
        let vp_size = ViewSize::new(
            event.bounds.size.width.as_f32(),
            event.bounds.size.height.as_f32(),
        );
        let entering = self
            .active_external_drag
            .as_ref()
            .is_none_or(|prev| prev.id != payload.id);
        self.active_external_drag = Some(payload.clone());

        let modifiers = convert_modifiers(event.event.modifiers, cx);
        let effects = {
            let mut engine = self.engine.borrow_mut();
            let src = self.source.read(cx);
            let CanvasEngine { view, session } = &mut *engine;
            if entering {
                let _ = session.on_external_drag_enter(src, view, pos, Some(payload.id));
            }
            session.on_external_drag_move_with_modifiers(src, view, pos, vp_size, modifiers)
        };
        self.apply_session_effects(effects, window, cx);
    }

    pub(super) fn handle_external_drop(
        &mut self,
        payload: &ExternalDragPayload,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mouse_pos = window.mouse_position();
        let bounds = self.viewport_bounds.get();
        if !bounds.contains(&mouse_pos) {
            self.cancel_external_drag(window, cx);
            return;
        }

        let pos = self.local_point(mouse_pos);
        let had_active = self
            .active_external_drag
            .as_ref()
            .is_some_and(|p| p.id == payload.id);
        self.active_external_drag = None;
        let modifiers = convert_modifiers(window.modifiers(), cx);

        let (effects, canvas_pos) = {
            let mut engine = self.engine.borrow_mut();
            let src = self.source.read(cx);
            let CanvasEngine { view, session } = &mut *engine;
            if !had_active {
                let _ = session.on_external_drag_enter(src, view, pos, Some(payload.id.clone()));
            }
            let canvas_pos = pos.to_canvas_point(view.viewport).unwrap_or_default();
            (
                session.on_external_drag_drop_with_modifiers(src, view, pos, modifiers),
                canvas_pos,
            )
        };

        // Derive `ExternalDrop` strictly from the authoritative `DropCommitted` emitted by
        // `on_external_drag_drop` at the actual release coordinates.
        let committed = effects.events.iter().find_map(|ev| match ev {
            CanvasEvent::DropCommitted {
                preview,
                external_payload_id: Some(_),
                ..
            } => Some(*preview),
            _ => None,
        });

        self.apply_session_effects(effects, window, cx);
        if let Some(preview) = committed {
            let final_canvas_pos = match preview.intent {
                DropIntent::Canvas { pos: p } => p,
                _ => canvas_pos,
            };
            cx.emit(FlowCanvasEvent::ExternalDrop {
                payload: payload.clone(),
                intent: preview.intent,
                canvas_pos: final_canvas_pos,
            });
        }
    }

    fn pan_viewport_from_minimap(
        &mut self,
        proj: MiniMapProjection,
        pos: ViewPoint,
        vp_size: ViewSize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let canvas_center = proj.minimap_to_canvas(pos);
        let target = {
            let engine = self.engine.borrow();
            let pan = proj.viewport_pan_for_center(canvas_center, engine.view.viewport, vp_size);
            ViewportTransform::new(pan, engine.view.viewport.zoom)
        };
        if let Some(target) = target {
            self.set_or_animate_viewport(target, None, window, cx);
        }
    }
}

pub(super) fn resolve_cursor(session: &CanvasInputSession, base: CursorHint) -> CursorHint {
    if session.captured_button().is_none() && base == CursorHint::Default {
        if session.should_intercept_canvas_left_down() {
            return CursorHint::Grab;
        }
        if matches!(session.tool_mode(), ToolMode::Cut | ToolMode::Lasso) {
            return CursorHint::Crosshair;
        }
    }
    base
}

fn rect_contains_view_point(rect: jellyflow::ViewRect, pt: ViewPoint) -> bool {
    pt.x >= rect.origin.x
        && pt.x <= rect.origin.x + rect.size.width
        && pt.y >= rect.origin.y
        && pt.y <= rect.origin.y + rect.size.height
}

pub(super) fn convert_mouse_button(button: MouseButton) -> PointerButton {
    match button {
        MouseButton::Left => PointerButton::Left,
        MouseButton::Middle => PointerButton::Middle,
        MouseButton::Right | MouseButton::Navigate(_) => PointerButton::Right,
    }
}

fn pointer_to_mouse_button(button: PointerButton) -> MouseButton {
    match button {
        PointerButton::Left => MouseButton::Left,
        PointerButton::Middle => MouseButton::Middle,
        PointerButton::Right => MouseButton::Right,
    }
}

pub(super) fn convert_modifiers(m: Modifiers, cx: &App) -> ModifiersState {
    ModifiersState {
        shift: m.shift,
        alt: m.alt,
        control: m.control,
        meta: m.platform,
        secondary: m.secondary(cx),
    }
}

pub(super) fn convert_cursor_hint(hint: CursorHint) -> CursorStyle {
    match hint {
        CursorHint::Default => CursorStyle::Arrow,
        CursorHint::Pointer => CursorStyle::PointingHand,
        CursorHint::Grab => CursorStyle::OpenHand,
        CursorHint::Grabbing => CursorStyle::ClosedHand,
        CursorHint::Move => CursorStyle::ClosedHand,
        CursorHint::Crosshair => CursorStyle::Crosshair,
        CursorHint::ResizeNs => CursorStyle::ResizeUpDown,
        CursorHint::ResizeEw => CursorStyle::ResizeLeftRight,
        CursorHint::ResizeNwse => CursorStyle::ResizeUpLeftDownRight,
        CursorHint::ResizeNesw => CursorStyle::ResizeUpRightDownLeft,
        CursorHint::NotAllowed => CursorStyle::OperationNotAllowed,
    }
}
