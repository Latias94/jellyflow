use crate::interaction::GestureHits;
use crate::{
    ApplyOutcome, CanvasEffects, CanvasEvent, CanvasInput, CanvasKeyAction, ChangeOrigin,
    CommitError, CustomPointerEvent, CustomPointerPhase, ExternalDragInput, GraphCommandTarget,
    HostShortcut, InputContext, KeyBinding, KeyBindingOverride, KeySample, LogicalKey,
    ModifiersState, PointerCaptureEffect, ToolMode,
};
use crate::{CanvasPoint, CanvasView, DropCommitOutcome, DropPreview, DropRequest, NodeId};
use rustc_hash::FxHashMap;

use super::{CameraGestureOwner, CanvasEngine, DocumentStamp, HeldPointer};
use crate::GesturePhase;

const MAX_SIMULATION_DT_SECS: f32 = 0.05;

fn normalize_pan_key(key: LogicalKey) -> LogicalKey {
    match key {
        LogicalKey::Char(c) => LogicalKey::Char(c.to_lowercase().next().unwrap_or(c)),
        other => other,
    }
}

impl CanvasEngine {
    /// Routes a native input sample and applies any resulting graph command synchronously.
    /// This entry point uses the graph clipboard. Hosts with a system clipboard
    /// should route paste via [Self::dispatch_with_paste_handler].
    pub fn dispatch<T: GraphCommandTarget + ?Sized>(
        &mut self,
        target: &mut T,
        input: CanvasInput,
        context: InputContext,
    ) -> CanvasEffects {
        self.dispatch_with_drop_handler(target, input, context, |_, _, _| {
            DropCommitOutcome::Unhandled
        })
    }

    /// Dispatches a host-resolved command through the normal focus, editing and effect path.
    /// The host owns composition and repeat filtering for semantic commands.
    pub fn dispatch_key_binding<T: GraphCommandTarget + ?Sized>(
        &mut self,
        target: &mut T,
        binding: KeyBinding,
        ctx: InputContext,
    ) -> CanvasEffects {
        self.dispatch(target, CanvasInput::KeyBinding(binding), ctx)
    }

    /// Resolves a native key before consulting the pane's keymap and profile.
    /// Return [KeyBindingOverride::Inherit] for normal lookup. Composition, semantic
    /// commands and non-key inputs bypass the callback.
    pub fn dispatch_with_key_resolver<T: GraphCommandTarget + ?Sized>(
        &mut self,
        target: &mut T,
        input: CanvasInput,
        ctx: InputContext,
        resolver: impl FnMut(KeySample) -> KeyBindingOverride,
    ) -> CanvasEffects {
        self.dispatch_core(
            target,
            input,
            ctx,
            resolver,
            (
                None::<
                    fn(
                        &T,
                        &CanvasView,
                        &DropPreview,
                        &[NodeId],
                    ) -> Option<FxHashMap<NodeId, CanvasPoint>>,
                >,
                |_, _, _| DropCommitOutcome::Unhandled,
            ),
            CanvasEffects::default(),
        )
    }

    /// Handles a validated spatial drop once, synchronously, with exclusive access to the target.
    pub fn dispatch_with_drop_handler<T, F>(
        &mut self,
        target: &mut T,
        input: CanvasInput,
        context: InputContext,
        on_drop: F,
    ) -> CanvasEffects
    where
        T: GraphCommandTarget + ?Sized,
        F: FnMut(&mut T, &crate::CanvasView, DropRequest) -> DropCommitOutcome,
    {
        self.dispatch_core(
            target,
            input,
            context,
            |_| KeyBindingOverride::Inherit,
            (
                None::<
                    fn(
                        &T,
                        &CanvasView,
                        &DropPreview,
                        &[NodeId],
                    ) -> Option<FxHashMap<NodeId, CanvasPoint>>,
                >,
                on_drop,
            ),
            CanvasEffects::default(),
        )
    }

    /// The preview callback sees probe geometry before any speculative layout is applied.
    pub fn dispatch_with_handlers<T, P, F>(
        &mut self,
        target: &mut T,
        input: CanvasInput,
        context: InputContext,
        on_preview: P,
        on_drop: F,
    ) -> CanvasEffects
    where
        T: GraphCommandTarget + ?Sized,
        P: FnMut(
            &T,
            &CanvasView,
            &DropPreview,
            &[NodeId],
        ) -> Option<FxHashMap<NodeId, CanvasPoint>>,
        F: FnMut(&mut T, &crate::CanvasView, DropRequest) -> DropCommitOutcome,
    {
        self.dispatch_core(
            target,
            input,
            context,
            |_| KeyBindingOverride::Inherit,
            (Some(on_preview), on_drop),
            CanvasEffects::default(),
        )
    }
    fn dispatch_core<T, P, F>(
        &mut self,
        target: &mut T,
        input: CanvasInput,
        context: InputContext,
        resolver: impl FnMut(KeySample) -> KeyBindingOverride,
        (mut on_preview, mut on_drop): (Option<P>, F),
        mut effects: CanvasEffects,
    ) -> CanvasEffects
    where
        T: GraphCommandTarget + ?Sized,
        P: FnMut(
            &T,
            &CanvasView,
            &DropPreview,
            &[NodeId],
        ) -> Option<FxHashMap<NodeId, CanvasPoint>>,
        F: FnMut(&mut T, &crate::CanvasView, DropRequest) -> DropCommitOutcome,
    {
        if let CanvasInput::Tick { dt_secs } = input {
            let validator = |from, to, kind| target.validate_custom_connection(from, to, kind);
            return self.tick_core(target, dt_secs, Some(&validator), on_preview, effects);
        }
        let queued_before = self.pending_events.len();
        let previous_editor = self.editing_node();
        let entering = matches!(
            input,
            CanvasInput::ExternalDrag(ExternalDragInput::Enter { .. })
        );
        let camera_input = match &input {
            CanvasInput::Wheel(s) => Some(s.phase),
            CanvasInput::Pinch(s) => Some(s.phase),
            _ => None,
        };
        let dropping = self.controller.has_drop_preview();
        let previous_drop = self.controller.active_drop().map(|(preview, _)| preview);
        let syncing_gesture = self.pending_gesture_camera_sync;
        // Pending camera hover must see this sample's occlusion before synchronization.
        let was_blocked = self.over_overlay || self.over_occluder;
        if matches!(
            input,
            CanvasInput::PointerDown(_)
                | CanvasInput::PointerMove(_)
                | CanvasInput::PointerUp(_)
                | CanvasInput::ExternalDrag(_)
                | CanvasInput::Wheel(_)
                | CanvasInput::Pinch(_)
        ) || context.over_overlay.is_some()
            || context.over_occluder
        {
            self.over_overlay = context.over_overlay.is_some();
            self.over_occluder = context.over_occluder;
        }
        if !was_blocked
            && (self.over_overlay || self.over_occluder)
            && self.controller.is_idle()
            && self.pointer.is_none()
        {
            effects.redraw |= self.controller.clear_hover();
        }
        self.sync_with_validator(
            target,
            Some(&|from, to, kind| target.validate_custom_connection(from, to, kind)),
        );
        let focus_root_before = self.view.focus_root();
        if (self.over_overlay || self.over_occluder)
            && (self.controller.has_drop_preview()
                || self.controller.hovered_structural_branch().is_some())
        {
            self.refresh_occlusion();
        }
        let current = DocumentStamp::of(target);
        let stamp = match &input {
            CanvasInput::PointerDown(_)
            | CanvasInput::PointerMove(_)
            | CanvasInput::PointerUp(_)
            | CanvasInput::ExternalDrag(ExternalDragInput::Drop(_)) => {
                self.gesture_stamp.unwrap_or(current)
            }
            _ => current,
        };
        let old_capture = self.captured_button();
        let drop_view_pos = match &input {
            CanvasInput::PointerUp(sample)
            | CanvasInput::ExternalDrag(ExternalDragInput::Drop(sample)) => {
                sample.view_pos.is_finite().then_some(sample.view_pos)
            }
            _ => None,
        };
        let focus_before = self.keyboard_focus_visible;
        if matches!(
            input,
            CanvasInput::PointerDown(_) | CanvasInput::FocusLost | CanvasInput::WindowBlur
        ) {
            self.keyboard_focus_visible = false;
        }
        let keyboard = matches!(input, CanvasInput::Key(_) | CanvasInput::KeyBinding(_));
        let selection_before = (keyboard
            || matches!(
                input,
                CanvasInput::PointerUp(_) | CanvasInput::ExternalDrag(ExternalDragInput::Drop(_))
            ))
        .then(|| self.view.selection.clone());
        let viewport_before = self.viewport();
        let hover = matches!(input, CanvasInput::PointerMove(_))
            && self.pointer.is_none()
            && self.controller.is_idle();
        // A release between frame completion and native label publication cannot
        // safely reinterpret an attachment as a wire splice or canvas drop.
        let missing_label = self.awaiting_drop_label(target);
        if matches!(
            input,
            CanvasInput::PointerMove(_) | CanvasInput::PointerUp(_)
        ) {
            self.controller
                .prepare_drop_takeover(&self.layout_animator, &self.view);
        }
        let release_camera = matches!(input, CanvasInput::PointerUp(s)
            if self.captured_button() == Some(s.button) || (self.mid_gesture_pan.is_some() && self.captured_button().is_none()));
        if release_camera
            && self.mid_gesture_pan.is_some()
            && let CanvasInput::PointerUp(sample) = input
        {
            // Consume the final pan delta under the displayed transform, including resistance.
            if sample.view_pos.is_finite() {
                let pan = self.pointer_move(target, sample, context, &mut effects.events);
                effects.merge(pan);
            }
            self.clear_space_pan();
        }
        let action = match input {
            CanvasInput::PointerUp(_) | CanvasInput::ExternalDrag(ExternalDragInput::Drop(_))
                if missing_label =>
            {
                self.cancel_gesture()
            }
            CanvasInput::PointerDown(sample) => self.pointer_down(target, sample, context, current),
            CanvasInput::PointerMove(sample) => {
                self.pointer_move(target, sample, context, &mut effects.events)
            }
            CanvasInput::PointerUp(sample) => self.pointer_up(target, sample, context),
            CanvasInput::PointerCancel | CanvasInput::FocusLost | CanvasInput::WindowBlur => {
                self.text_surface = None;
                self.clear_space_pan();
                let mut effects = self.cancel_gesture();
                if !matches!(input, CanvasInput::PointerCancel) {
                    effects.focus = crate::FocusEffect::CancelRequest;
                    effects.redraw |=
                        self.change_editing_node(None, crate::EditEndReason::FocusLost);
                }
                effects
            }
            CanvasInput::PointerLeave => {
                self.text_surface = None;
                self.last_input_allows_body_connect = false;
                if self.pointer.is_none() {
                    if let Some(pan) = &mut self.mid_gesture_pan {
                        pan.last_view = None;
                    }
                    self.last_sample = None;
                    self.over_overlay = false;
                    self.over_occluder = false;
                }
                let mut effects = self.controller.on_pointer_leave();
                if self.controller.is_external_dragging() {
                    self.awaiting_drop_label_publish = false;
                    self.last_sample = None;
                    self.over_overlay = false;
                    self.over_occluder = false;
                    effects.redraw |= self.controller.pause_external_drag(None).redraw;
                }
                effects
            }
            CanvasInput::Key(sample) => self.key(target, sample, context, resolver),
            CanvasInput::KeyBinding(binding) => self.key_binding(target, binding, context),
            CanvasInput::ModifiersChanged(modifiers) => self.modifiers_changed(target, modifiers),
            CanvasInput::Wheel(sample)
                if self.owns_camera_gesture(
                    Some(sample.source),
                    sample.phase,
                    sample.view_pos,
                    sample.viewport_size,
                    context,
                    context.accepts_wheel(),
                ) =>
            {
                if sample.phase != GesturePhase::Cancel {
                    self.on_wheel(sample, &mut effects);
                }
                if matches!(sample.phase, GesturePhase::End | GesturePhase::Cancel) {
                    self.zoom_detent_accum = 0.;
                    effects.consumed |= self.return_overscroll(&mut effects);
                }
                std::mem::take(&mut effects)
            }
            CanvasInput::Pinch(sample)
                if sample.view_pos.is_finite()
                    && self.owns_camera_gesture(
                        None,
                        sample.phase,
                        sample.view_pos,
                        sample.viewport_size,
                        context,
                        context.accepts_pinch(),
                    ) =>
            {
                if sample.phase != GesturePhase::Cancel {
                    self.on_pinch(sample, &mut effects);
                }
                if matches!(sample.phase, GesturePhase::End | GesturePhase::Cancel) {
                    self.zoom_detent_accum = 0.;
                }
                std::mem::take(&mut effects)
            }
            CanvasInput::ExternalDrag(input) => self.external_drag(target, input, current, context),
            CanvasInput::Tick { .. } => unreachable!(),
            CanvasInput::Wheel(_) | CanvasInput::Pinch(_) => CanvasEffects::default(),
        };
        if !effects.consumed
            && effects.events.capacity() == 0
            && effects.apply_outcomes.capacity() == 0
        {
            effects = action
        } else {
            effects.merge(action)
        }
        effects.redraw |= syncing_gesture || focus_before != self.keyboard_focus_visible;
        if self.viewport() != viewport_before && self.pending_gesture_camera_sync {
            let validator = |from, to, kind| target.validate_custom_connection(from, to, kind);
            effects.redraw |= self.refresh_active_gesture_for_camera(
                target,
                Some(&validator),
                &mut effects.events,
            );
        }
        effects.redraw |=
            previous_drop != self.controller.active_drop().map(|(preview, _)| preview);
        if let Some((preview, roots)) = self.controller.active_drop()
            && (entering || self.preview_slot.is_none_or(|old| !old.same_slot(preview)))
        {
            if let Some(cb) = on_preview.as_mut() {
                let next = cb(target, &self.view, &preview, roots).unwrap_or_default();
                self.preview_slot = Some(preview);
                effects.redraw |= self.set_drag_preview_overrides(next, true);
            } else if self.preview_slot.take().is_some() {
                effects.redraw |= self.clear_drag_preview_overrides(true);
            }
        }
        let leaving =
            self.controller.active_drop().is_none() && (dropping || self.preview_slot.is_some());
        let mut released = std::mem::take(&mut self.controller.output.released_positions);
        let settle = self.effective_motion().drop_settle;
        if leaving && drop_view_pos.is_some() && settle.is_some() {
            for id in self
                .view
                .drag_preview_overrides
                .keys()
                .copied()
                .chain(self.preview_animator.visual_node_ids())
            {
                if let Some(pos) = self.presented_pos(id) {
                    released.entry(id).or_insert(pos);
                }
            }
        }
        self.resolve_changes(target, &mut effects, stamp, drop_view_pos, &mut on_drop);
        // Hit testing, branch drops and the write must precede even an instantaneous return.
        if release_camera && !(self.overscroll_return && self.animator.is_active()) {
            self.return_overscroll(&mut effects);
        }
        if self
            .view
            .focus_root()
            .is_some_and(|root| !self.view.is_node_effectively_visible(root))
        {
            self.view.set_focus_root(target, None);
            self.prune_transients(target);
        }
        if self.view.focus_root() != focus_root_before
            && !effects
                .events
                .iter()
                .any(|event| matches!(event, CanvasEvent::FocusRootChanged { .. }))
        {
            effects.redraw = true;
            effects.events.push(CanvasEvent::FocusRootChanged {
                root: self.view.focus_root(),
                origin: ChangeOrigin::User,
            });
        }
        let committed = drop_view_pos.is_some()
            && matches!(effects.last_apply_outcome(), Some(ApplyOutcome::Applied(_)));
        if leaving {
            self.preview_slot = None;
            effects.redraw |= self.clear_drag_preview_overrides(!committed);
        }
        if (!committed || settle.is_none())
            && self.view.is_projected_view()
            && self.document == Some(stamp.key)
        {
            let mut animated = false;
            for (&id, &from) in &released {
                if self.view.locks_node_coordinates(id)
                    && self.view.is_node_effectively_visible(id)
                    && let Some(to) = self.view.view_resting_pos(id)
                {
                    animated |= self.layout_animator.animate_node(id, from, to);
                }
            }
            if animated {
                self.layout_generation = self.layout_generation.wrapping_add(1);
            }
        }
        if committed
            && let Some(curve) = settle
            && self.document == Some(stamp.key)
        {
            let mut changed = false;
            for (id, from) in released {
                if self.view.is_node_effectively_visible(id)
                    && let Some(to) = self.view.view_resting_pos(id)
                {
                    let had = self.layout_animator.has_node_override(id);
                    self.layout_animator.animate_drop(id, from, to, curve);
                    changed |= had || self.layout_animator.has_node_override(id);
                }
            }
            if changed {
                self.layout_generation = self.layout_generation.wrapping_add(1);
            }
        }
        if let Some(before) = selection_before {
            let selection = &self.view.selection;
            let mut emit = before != *selection;
            if keyboard
                && context.has_text_selection
                && effects.consumed
                && (emit
                    || matches!(effects.last_apply_outcome(), Some(ApplyOutcome::Applied(receipt))
                    if !receipt.delta.removed_nodes.is_empty() || !receipt.delta.added_nodes.is_empty()))
            {
                effects.clear_text_selection = true;
            }
            effects.redraw |= emit;
            effects.events.retain_mut(|event| match event {
                CanvasEvent::SelectionChanged {
                    selection: pending, ..
                } if std::mem::take(&mut emit) => {
                    pending.clone_from(selection);
                    true
                }
                CanvasEvent::SelectionChanged { .. } => false,
                _ => true,
            });
            if emit {
                effects.events.push(CanvasEvent::SelectionChanged {
                    selection: selection.clone(),
                    origin: ChangeOrigin::User,
                });
            }
        }
        self.finish_input(
            target,
            effects,
            old_capture,
            hover,
            false,
            viewport_before,
            camera_input,
            queued_before,
            previous_editor,
        )
    }
    #[allow(clippy::too_many_arguments)]
    fn finish_input<S: crate::GraphSource + ?Sized>(
        &mut self,
        target: &S,
        mut effects: CanvasEffects,
        old_capture: Option<crate::PointerButton>,
        hover: bool,
        visual_tick: bool,
        viewport_before: crate::ViewportTransform,
        camera_input: Option<GesturePhase>,
        queued_before: usize,
        previous_editor: Option<NodeId>,
    ) -> CanvasEffects {
        if self
            .pointer
            .is_some_and(|pointer| matches!(pointer, HeldPointer::Gesture(_)))
            && !self.controller.is_pointer_captured()
        {
            self.pointer = None;
        }
        if let (Some(button), None) = (self.captured_button(), old_capture) {
            effects.capture = PointerCaptureEffect::Capture(button);
        } else if old_capture.is_some() && self.captured_button().is_none() {
            self.release_pending = true;
        }
        if self.controller.is_idle() && self.pointer.is_none() {
            self.gesture_stamp = None;
        }
        if effects
            .events
            .iter()
            .any(|event| matches!(event, CanvasEvent::SelectionChanged { .. }))
        {
            self.refresh_emphasis(target);
        }
        let camera_changed = self.viewport() != viewport_before;
        let suppress = self
            .profile()
            .interaction
            .suppress_hover_during_camera_motion;
        let active = self.is_camera_active() || self.has_canvas_owned_camera_stream();
        let idle = self.controller.is_idle() && self.pointer.is_none();
        let standalone = camera_input == Some(GesturePhase::None)
            && camera_changed
            && !self.is_motion_disabled();
        if suppress && (self.controller.is_panning() || (idle && (active || standalone))) {
            self.hover_suppressed_by_camera = true;
            self.pending_hover_refresh = false;
            effects.redraw |= self.controller.clear_hover();
        } else if idle {
            self.resume_camera_hover();
            self.pending_hover_refresh |= camera_changed;
        }
        effects.redraw |= self.flush_camera_hover(target);
        let body_connect = self.body_connect_available(target);
        effects.redraw |= self.body_connect_hover != body_connect;
        self.body_connect_hover = body_connect;
        self.controller.flush_hover(&mut effects);
        let connect_side_changed = self.controller.take_connect_side_changed();
        effects.redraw |= connect_side_changed;
        // Changing handles on the same owner only changes paint unless proximity handle hit
        // targets themselves changed. Keep the current hit geometry available to hosts
        // registering overlays between pointer samples.
        // Layout steps invalidate geometry in tick, including their final frame.
        let paint_only = (hover || (visual_tick && !camera_changed && !self.is_viewport_moving()))
            && effects.events.is_empty()
            && !connect_side_changed;
        let debounce = camera_input.is_some()
            && camera_changed
            && effects.events.iter().any(|event| {
                matches!(
                    event,
                    CanvasEvent::ViewportChanged {
                        origin: ChangeOrigin::User,
                        ..
                    }
                )
            });
        self.reconcile_viewport_motion(&mut effects, debounce);
        // Ignored input (such as an IME key) must not appear to have generated
        // an earlier host notification. Keep it available to drain_pending_events.
        let ignored = !effects.consumed
            && !effects.redraw
            && effects.events.is_empty()
            && effects.last_apply_outcome().is_none()
            && self.pending_events.len() == queued_before
            && previous_editor == self.editing_node()
            && self
                .pending_events
                .iter()
                .all(|event| matches!(event, CanvasEvent::EditingNodeChanged { .. }));
        self.complete_effects(effects, paint_only, !ignored)
    }

    pub(super) fn has_canvas_owned_camera_stream(&self) -> bool {
        self.camera_owners
            .values()
            .any(|owner| *owner == CameraGestureOwner::Canvas)
    }

    pub(super) fn resume_camera_hover(&mut self) {
        self.pending_hover_refresh |= std::mem::take(&mut self.hover_suppressed_by_camera);
    }

    fn flush_camera_hover<S: crate::GraphSource + ?Sized>(&mut self, source: &S) -> bool {
        if !self.pending_hover_refresh
            || !self.controller.is_idle()
            || self.pointer.is_some()
            || (self
                .profile()
                .interaction
                .suppress_hover_during_camera_motion
                && (self.is_camera_active() || self.has_canvas_owned_camera_stream()))
        {
            return false;
        }
        self.pending_hover_refresh = false;
        let changed = self.refresh_camera_hover(source);
        if changed && !self.is_camera_active() {
            self.restore_optical_hover();
        }
        changed
    }

    pub(super) fn flush_camera_sync<S: crate::GraphSource + ?Sized>(
        &mut self,
        source: &S,
        validator: Option<crate::ConnectionValidator<'_>>,
    ) {
        if self.pending_gesture_camera_sync {
            let mut events = std::mem::take(&mut self.pending_events);
            let start = events.len();
            let redraw = self.refresh_active_gesture_for_camera(source, validator, &mut events);
            if events[start..]
                .iter()
                .any(|ev| matches!(ev, CanvasEvent::SelectionChanged { .. }))
            {
                self.hit_stamp = None;
                self.refresh_emphasis(source);
            }
            self.pending_events = events;
            if redraw {
                self.invalidate_frame();
            }
        }
        if self.flush_camera_hover(source) {
            self.body_connect_hover = self.body_connect_available(source);
            self.refresh_optical();
            self.mark_redraw();
        }
    }

    pub(super) fn refresh_active_gesture_for_camera<S: crate::GraphSource + ?Sized>(
        &mut self,
        source: &S,
        validator: Option<crate::ConnectionValidator<'_>>,
        events: &mut Vec<CanvasEvent>,
    ) -> bool {
        self.pending_gesture_camera_sync = false;
        let Some((sample, panel)) = self.last_sample.filter(|(s, _)| s.view_pos.is_finite()) else {
            return false;
        };
        // Branch previews project last_sample directly in populate_presentation_into.
        if !self.controller.follows_camera() {
            return self.dragging_branch();
        }
        if self.controller.has_drop_preview() {
            self.refresh_drop_preview(source);
            return true;
        }
        let pointer_occluded = self.pointer_occluded(sample.view_pos, sample.viewport_size, panel);
        // After a viewport change the published hit plan is stale. Connection queries can
        // resolve ports directly from the view unless there are animated overrides.
        if self.controller.is_connecting() && self.is_layout_animating() && !pointer_occluded {
            self.ensure_hit_plan(source);
        }
        let layout = self.gesture_layout_geometry(source);
        let preview_validator = |from, to, kind| source.validate_connection_preview(from, to, kind);
        let options = self.layout_options(self.viewport_size);
        self.controller
            .advance_pointer(
                source,
                &mut self.view,
                sample,
                &source.policy(),
                Some(validator.unwrap_or(&preview_validator)),
                GestureHits {
                    options,
                    pointer_occluded,
                    plan: self.hit_plan.as_ref(),
                    layout: layout.as_deref(),
                },
                crate::interaction::PointerStep::Camera,
                events,
            )
            .redraw
    }

    fn refresh_camera_hover<S: crate::GraphSource + ?Sized>(&mut self, source: &S) -> bool {
        let Some((sample, minimap_rect)) = self.last_sample else {
            return false;
        };
        if !sample.view_pos.is_finite()
            || self.pointer_occluded(sample.view_pos, self.viewport_size, minimap_rect)
            || !crate::ViewRect::new(Default::default(), self.viewport_size)
                .contains_point(sample.view_pos)
        {
            return false;
        }
        let mut context = InputContext::default();
        context.minimap_rect = minimap_rect;
        let (part, bridge, hover_edge) = self.input_hit(source, sample.view_pos, context);
        self.controller
            .on_hover(
                source,
                &self.view,
                part,
                sample.view_pos,
                bridge,
                hover_edge,
                self.hit_plan.as_ref(),
            )
            .redraw
    }
    fn owns_camera_gesture(
        &mut self,
        stream: Option<crate::WheelSource>,
        phase: GesturePhase,
        pos: crate::ViewPoint,
        size: crate::ViewSize,
        context: InputContext,
        allowed: bool,
    ) -> bool {
        let owner = self
            .camera_owners
            .get(&stream)
            .copied()
            .filter(|_| !matches!(phase, GesturePhase::Start | GesturePhase::None))
            .unwrap_or_else(|| {
                if allowed
                    && !context.over_occluder
                    && self.tool_mode() != ToolMode::Passthrough
                    && !self.pointer_occluded(pos, size, context.minimap_rect)
                {
                    CameraGestureOwner::Canvas
                } else {
                    CameraGestureOwner::Blocked
                }
            });
        match phase {
            GesturePhase::None => {}
            GesturePhase::End | GesturePhase::Cancel => {
                self.camera_owners.remove(&stream);
            }
            _ => {
                self.camera_owners.insert(stream, owner);
            }
        }
        owner == CameraGestureOwner::Canvas
    }

    /// Abandon the active gesture and release pointer capture without changing tools or focus.
    pub fn cancel_active_gesture(&mut self) -> CanvasEffects {
        let effects = self.cancel_gesture();
        self.finish_effects(effects)
    }

    pub(super) fn cancel_gesture(&mut self) -> CanvasEffects {
        self.cancel_gesture_core(true)
    }

    pub(super) fn cancel_gesture_core(&mut self, return_overscroll: bool) -> CanvasEffects {
        self.awaiting_drop_label_publish = false;
        self.camera_owners.clear();
        self.pending_gesture_camera_sync = false;
        self.last_input_allows_body_connect = false;
        self.body_connect_hover = false;
        if self.mid_gesture_pan.is_some() {
            self.clear_space_pan();
        }
        self.zoom_detent_accum = 0.;
        let mut effects = self.controller.cancel();
        if return_overscroll {
            self.return_overscroll(&mut effects);
        }
        self.preview_slot = None;
        effects.redraw |= self.clear_drag_preview_overrides(true);
        let captured = self.pointer.take();
        if let Some(HeldPointer::CustomPrimary {
            doc,
            last_view,
            last_canvas,
            pressure,
            modifiers,
        }) = captured
        {
            self.pending_events.push(CanvasEvent::CustomPointer(
                CustomPointerEvent::new(
                    CustomPointerPhase::Cancel,
                    doc,
                    last_view,
                    last_canvas,
                    modifiers,
                )
                .with_pressure(pressure),
            ));
        }
        let had_capture = captured.is_some();
        self.release_pending |= had_capture;
        self.gesture_stamp = None;
        self.last_sample = None;
        self.over_overlay = false;
        self.over_occluder = false;
        self.clicks.clear();
        self.refresh_optical();
        effects.redraw |= had_capture;
        effects.consumed |= had_capture;
        effects
    }

    pub(super) fn finish_effects(&mut self, mut effects: CanvasEffects) -> CanvasEffects {
        self.reconcile_viewport_motion(&mut effects, false);
        self.controller.flush_hover(&mut effects);
        self.complete_effects(effects, false, true)
    }

    pub(super) fn reconcile_viewport_motion(
        &mut self,
        effects: &mut CanvasEffects,
        debounce: bool,
    ) {
        self.viewport_settle
            .mark_motion(self.animator.viewport_motion_kind());
        let pending = self.viewport_settle.is_pending();
        let active = self.camera_active();
        let settle = self.viewport_settle.reconcile(
            self.viewport(),
            self.viewport_size,
            self.lod(),
            active,
            debounce,
        );
        if !matches!(settle, crate::ViewportSettleAction::None)
            || (pending && !self.viewport_settle.is_pending())
        {
            self.bump_settle_generation();
        }
        if !matches!(settle, crate::ViewportSettleAction::None) {
            if matches!(settle, crate::ViewportSettleAction::Settled(_)) {
                effects.redraw = true;
                self.invalidate_frame();
            }
            if let crate::ViewportSettleAction::Settled(s) = settle {
                self.resume_camera_hover();
                effects.events.push(CanvasEvent::ViewportSettled(s))
            }
            self.pending_settled = None;
        } else if active {
            self.pending_settled = None;
        }
    }

    fn complete_effects(
        &mut self,
        mut effects: CanvasEffects,
        paint_only: bool,
        flush_pending: bool,
    ) -> CanvasEffects {
        if flush_pending && !self.pending_events.is_empty() {
            let count = self.pending_events.len();
            effects.events.append(&mut self.pending_events);
            effects.events.rotate_right(count);
        }
        if std::mem::take(&mut self.release_pending) {
            if effects.capture == PointerCaptureEffect::NoChange {
                effects.capture = PointerCaptureEffect::Release;
            }
            effects.redraw = true;
        }
        if effects
            .events
            .iter()
            .any(|event| matches!(event, CanvasEvent::SelectionChanged { .. }))
        {
            self.hit_stamp = None;
        }
        if effects.redraw && !paint_only {
            self.invalidate_frame();
        }
        effects.cursor = Some(self.resolved_cursor());
        self.refresh_optical();
        if effects.redraw && paint_only {
            self.mark_redraw()
        }
        let wake = self.wake_demand();
        effects.viewport_timer = wake.timer_transition(self.reported_timer);
        self.reported_timer = wake.settle;
        effects.wake = Some(wake);
        let motion = wake.motion;
        effects.needs_tick = motion.needs_tick();
        effects.needs_visual_frame = motion.needs_visual_frame();
        effects
    }

    fn body_connect_available<S: crate::GraphSource + ?Sized>(&self, source: &S) -> bool {
        let (Some(crate::CanvasPart::Node(node)), Some((sample, _))) =
            (self.hovered_part(), self.last_sample)
        else {
            return false;
        };
        self.last_input_allows_body_connect
            && self.controller.is_idle()
            && self.pointer.is_none()
            && !self.space_held
            && !self
                .profile()
                .bindings
                .pan_button
                .contains(crate::PointerButton::Left)
            && self.tool_mode() == ToolMode::Select
            && !self.is_text_editing()
            && self
                .profile()
                .connection
                .node_body_connect_modifier
                .matches(sample.modifiers)
            && !source.policy().is_read_only()
            && !self.container_interior(source, node, sample)
    }

    pub(super) fn resolved_cursor(&self) -> crate::CursorHint {
        use crate::{CanvasPart, CursorHint as C};
        if let Some(pan) = self.mid_gesture_pan {
            return if pan.moved { C::Grabbing } else { C::Grab };
        }
        if self.is_minimap_dragging() {
            return C::Grabbing;
        }
        if matches!(
            self.pointer,
            Some(HeldPointer::Branch {
                can_reparent: true,
                ..
            })
        ) {
            return C::Crosshair;
        }
        if !self.controller.is_idle() {
            return self.controller.cursor_hint();
        }
        let part = self.hovered_part();
        if self.over_overlay
            || self.over_occluder
            || self.text_surface.is_some_and(|t| {
                matches!(
                    t.hit,
                    crate::HitTarget::Occluder | crate::HitTarget::Overlay(_)
                )
            })
            || matches!(part, Some(CanvasPart::Overlay(_) | CanvasPart::Occluder))
            || self.last_sample.is_some_and(|(s, _)| {
                self.occluded(s.view_pos)
                    || self
                        .overlays
                        .iter()
                        .any(|overlay| overlay.bounds.contains_point(s.view_pos))
                    || self
                        .hit_plan
                        .as_ref()
                        .is_some_and(|plan| plan.overlay_at(s.view_pos).is_some())
            })
        {
            return C::Default;
        }
        if matches!(part, Some(CanvasPart::MiniMap))
            || self.last_sample.is_some_and(|(s, p)| {
                self.resolve_minimap_panel(s.viewport_size, p)
                    .is_some_and(|r| r.contains_point(s.view_pos))
            })
        {
            return C::Grab;
        }
        if matches!(part, Some(CanvasPart::OffscreenIndicator { .. })) {
            return C::Pointer;
        }
        if self.space_held {
            return C::Grab;
        }
        if self.body_connect_hover
            && matches!(part, Some(CanvasPart::Node(_)))
            && !self.is_text_editing()
        {
            return C::Crosshair;
        }
        if self.text_cursor() {
            return C::Text;
        }
        if self.tool_mode() == ToolMode::Custom {
            return C::Crosshair;
        }
        self.controller.cursor_hint()
    }
    pub fn dispatch_into<T: GraphCommandTarget + ?Sized>(
        &mut self,
        target: &mut T,
        input: CanvasInput,
        context: InputContext,
        out: &mut CanvasEffects,
    ) {
        out.clear();
        *out = self.dispatch_core(
            target,
            input,
            context,
            |_| KeyBindingOverride::Inherit,
            (
                None::<
                    fn(
                        &T,
                        &CanvasView,
                        &DropPreview,
                        &[NodeId],
                    ) -> Option<FxHashMap<NodeId, CanvasPoint>>,
                >,
                |_, _, _| DropCommitOutcome::Unhandled,
            ),
            std::mem::take(out),
        )
    }
    pub fn take_pending_effects(&mut self) -> CanvasEffects {
        let mut out = CanvasEffects::default();
        self.take_pending_effects_into(&mut out);
        out
    }
    pub fn take_pending_effects_into(&mut self, out: &mut CanvasEffects) {
        out.clear();
        out.events.append(&mut self.pending_events);
        self.controller.flush_hover(out);
        if let Some(value) = self.pending_settled.take() {
            self.bump_settle_generation();
            self.resume_camera_hover();
            out.events.push(CanvasEvent::ViewportSettled(value));
            out.redraw = true;
            self.invalidate_frame();
        }
        *out = self.complete_effects(std::mem::take(out), true, false);
        out.redraw |= out.wake.is_some_and(|w| w.redraw);
    }
    pub fn tick<S: crate::GraphSource + ?Sized>(
        &mut self,
        source: &S,
        dt_secs: f32,
    ) -> CanvasEffects {
        let mut out = CanvasEffects::default();
        self.tick_into(source, dt_secs, &mut out);
        out
    }
    pub fn tick_into<S: crate::GraphSource + ?Sized>(
        &mut self,
        source: &S,
        dt_secs: f32,
        out: &mut CanvasEffects,
    ) {
        out.clear();
        *out = self.tick_core(
            source,
            dt_secs,
            None,
            None::<
                fn(
                    &S,
                    &CanvasView,
                    &DropPreview,
                    &[NodeId],
                ) -> Option<FxHashMap<NodeId, CanvasPoint>>,
            >,
            std::mem::take(out),
        )
    }
    pub fn tick_with_handlers<S: crate::GraphSource + ?Sized>(
        &mut self,
        target: &S,
        dt_secs: f32,
        validator: Option<crate::ConnectionValidator<'_>>,
        on_preview: impl FnMut(
            &S,
            &CanvasView,
            &DropPreview,
            &[NodeId],
        ) -> Option<FxHashMap<NodeId, CanvasPoint>>,
    ) -> CanvasEffects {
        self.tick_core(
            target,
            dt_secs,
            validator,
            Some(on_preview),
            CanvasEffects::default(),
        )
    }
    fn tick_core<S: crate::GraphSource + ?Sized>(
        &mut self,
        target: &S,
        dt_secs: f32,
        validator: Option<crate::ConnectionValidator<'_>>,
        mut on_preview: Option<
            impl FnMut(
                &S,
                &CanvasView,
                &DropPreview,
                &[NodeId],
            ) -> Option<FxHashMap<NodeId, CanvasPoint>>,
        >,
        scratch: CanvasEffects,
    ) -> CanvasEffects {
        let queued_before = self.pending_events.len();
        let previous_editor = self.editing_node();
        let dropping = self.controller.has_drop_preview();
        let previous_drop = self.controller.active_drop().map(|(p, _)| p);
        let syncing_gesture = self.pending_gesture_camera_sync;
        self.sync_with_validator(target, validator);
        if (self.over_overlay || self.over_occluder)
            && (self.controller.has_drop_preview()
                || self.controller.hovered_structural_branch().is_some())
        {
            self.refresh_occlusion()
        }
        let old_capture = self.captured_button();
        let viewport_before = self.viewport();
        let mut effects = self.tick_inner(dt_secs, scratch);
        effects.redraw |= syncing_gesture;
        if self.viewport() != viewport_before {
            effects.redraw |=
                self.refresh_active_gesture_for_camera(target, validator, &mut effects.events);
        } else if self.controller.has_drop_preview() {
            self.refresh_drop_preview(target)
        }
        effects.redraw |= previous_drop != self.controller.active_drop().map(|(p, _)| p);
        if let Some((preview, roots)) = self.controller.active_drop() {
            if self.preview_slot.is_none_or(|old| !old.same_slot(preview)) {
                if let Some(cb) = on_preview.as_mut() {
                    let next = cb(target, &self.view, &preview, roots).unwrap_or_default();
                    self.preview_slot = Some(preview);
                    effects.redraw |= self.set_drag_preview_overrides(next, true);
                } else if self.preview_slot.take().is_some() {
                    effects.redraw |= self.clear_drag_preview_overrides(true);
                }
            }
        } else if dropping || self.preview_slot.is_some() {
            self.preview_slot = None;
            effects.redraw |= self.clear_drag_preview_overrides(true)
        }
        self.finish_input(
            target,
            effects,
            old_capture,
            false,
            true,
            viewport_before,
            None,
            queued_before,
            previous_editor,
        )
    }
    fn tick_inner(&mut self, dt_secs: f32, mut effects: CanvasEffects) -> CanvasEffects {
        if dt_secs.is_finite() && dt_secs > 0. && std::mem::take(&mut self.deferred_notice) {
            effects.redraw = true;
        }
        if !self.needs_visual_frame() || !dt_secs.is_finite() || dt_secs <= 0.0 {
            return effects;
        }
        effects.redraw |= self.tick_breakdown().route_progress
            || (self.animated_edges_visible && !self.is_motion_disabled());
        let dt_secs = dt_secs.min(MAX_SIMULATION_DT_SECS);
        let auto_pan_active = !self.overscroll_return
            && self.animator.wheel_smoothing_target().is_none()
            && self
                .last_sample
                .is_some_and(|(sample, panel)| self.auto_pan_active(sample, panel));
        let camera_was_active = self.animator.is_active();
        if auto_pan_active {
            self.animator.cancel();
        }
        let constraints = if self.overscroll_return {
            crate::ViewportConstraints::unconstrained()
        } else {
            self.camera_settings(self.viewport_size).constraints
        };
        if let Some(next) = self
            .animator
            .advance(dt_secs, self.viewport_size, constraints)
        {
            if self.overscroll_return && self.animator.is_active() {
                effects.redraw |=
                    self.publish_viewport(next, self.motion_origin, &mut effects.events);
            } else {
                self.update_viewport_into(next, self.motion_origin, &mut effects);
            }
        }
        self.overscroll_return &= self.animator.is_active();
        effects.redraw |= camera_was_active && !self.animator.is_active();
        let layout_was_active = self.is_layout_animating();
        let resting_changed = self.layout_animator.advance(dt_secs);
        let layout_changed = resting_changed | self.preview_animator.advance(dt_secs);
        if layout_changed {
            self.layout_generation = self.layout_generation.wrapping_add(1);
            if resting_changed {
                self.view.clear_drop_labels();
            }
            self.text_surface = None;
            self.invalidate_frame();
        }
        if layout_was_active && !self.is_layout_animating() {
            effects.events.push(CanvasEvent::LayoutAnimationSettled);
        }
        effects.redraw |= layout_changed;
        effects.redraw |= self.optical.advance(dt_secs);
        effects.redraw |= self.exiting.advance(dt_secs);
        if let Some((sample, _)) = self.last_sample
            && auto_pan_active
            && let Some(next) = self.controller.auto_pan_viewport(
                &self.view,
                dt_secs,
                sample,
                self.dragging_branch(),
            )
        {
            effects.redraw |= self.publish_viewport(next, ChangeOrigin::User, &mut effects.events);
        }
        effects
    }

    fn external_drag<T: GraphCommandTarget + ?Sized>(
        &mut self,
        target: &T,
        input: ExternalDragInput,
        stamp: DocumentStamp,
        context: InputContext,
    ) -> CanvasEffects {
        let taking_custom = matches!(self.pointer, Some(HeldPointer::CustomPrimary { .. }))
            && matches!(input, ExternalDragInput::Enter { .. });
        if (self.pointer.is_some() && !taking_custom) || self.tool_mode() == ToolMode::Passthrough {
            return CanvasEffects::default();
        }
        let policy = target.policy();
        if policy.is_read_only()
            && !matches!(&input, ExternalDragInput::Leave | ExternalDragInput::Cancel)
        {
            let mut effects = self.cancel_gesture();
            self.report_outcome(&mut effects, ApplyOutcome::Rejected(CommitError::ReadOnly));
            return effects;
        }
        let sample = match &input {
            ExternalDragInput::Enter { sample, .. }
            | ExternalDragInput::Move(sample)
            | ExternalDragInput::Drop(sample) => *sample,
            ExternalDragInput::Leave | ExternalDragInput::Cancel => {
                if self.controller.is_external_dragging() {
                    self.awaiting_drop_label_publish = false;
                    self.last_sample = None;
                }
                let mut effects = self.controller.on_external_drag_cancel();
                effects.consumed |= effects.redraw;
                return effects;
            }
        };
        self.set_viewport_size(sample.viewport_size);
        let blocked =
            self.pointer_occluded(sample.view_pos, sample.viewport_size, context.minimap_rect);
        let mut effects = match input {
            ExternalDragInput::Enter { payload_id, .. } => {
                self.snap_overscroll_to_constraints();
                let cancelled = self.cancel_gesture();
                self.gesture_stamp = Some(stamp);
                self.over_overlay = context.over_overlay.is_some();
                self.over_occluder = context.over_occluder;
                self.animator.cancel();
                if blocked {
                    let mut effects = self.controller.pause_external_drag(Some(payload_id));
                    effects.redraw |= cancelled.redraw;
                    return effects;
                }
                self.last_sample = Some((sample, context.minimap_rect));
                let layout = self.animated_hit_geometry(target);
                self.controller.on_external_drag_enter(
                    target,
                    &self.view,
                    sample,
                    payload_id,
                    layout.as_deref(),
                )
            }
            ExternalDragInput::Move(_) if self.controller.is_external_dragging() => {
                self.last_sample = (!blocked).then_some((sample, context.minimap_rect));
                if blocked {
                    self.awaiting_drop_label_publish = false;
                    return self.controller.pause_external_drag(None);
                }
                if self.awaiting_drop_label(target) {
                    return CanvasEffects {
                        consumed: true,
                        ..Default::default()
                    };
                }
                let layout = self.animated_hit_geometry(target);
                self.controller
                    .on_external_drag_move(target, &self.view, sample, layout.as_deref())
            }
            ExternalDragInput::Drop(_) if self.controller.is_external_dragging() => {
                self.last_sample = None;
                if blocked {
                    self.awaiting_drop_label_publish = false;
                    return self.controller.on_external_drag_cancel();
                }
                let layout = self.animated_hit_geometry(target);
                self.controller
                    .on_external_drag_drop(target, &self.view, sample, layout.as_deref())
            }
            _ => CanvasEffects::default(),
        };
        effects.consumed |= effects.redraw;
        effects
    }

    fn modifiers_changed<T: GraphCommandTarget + ?Sized>(
        &mut self,
        target: &T,
        modifiers: ModifiersState,
    ) -> CanvasEffects {
        if self.tool_mode() == ToolMode::Passthrough {
            return CanvasEffects::default();
        }
        if let Some(surface) = &mut self.text_surface {
            surface.modifiers = modifiers;
        }
        let Some((mut sample, panel)) = self.last_sample else {
            return CanvasEffects::default();
        };
        if sample.modifiers == modifiers {
            return CanvasEffects::default();
        }
        sample.modifiers = modifiers;
        self.last_sample = Some((sample, panel));
        if let Some(HeldPointer::CustomPrimary {
            modifiers: held, ..
        }) = &mut self.pointer
        {
            *held = modifiers;
            return CanvasEffects::default();
        }
        if self.awaiting_drop_label(target) {
            return CanvasEffects::default();
        }
        if self.controller.is_external_dragging() {
            let layout = self.animated_hit_geometry(target);
            return self.controller.on_external_drag_move(
                target,
                &self.view,
                sample,
                layout.as_deref(),
            );
        }
        if !self.controller.has_modifier_sensitive_gesture() {
            return CanvasEffects::default();
        }
        let policy = target.policy();
        let layout = self.gesture_layout_geometry(target);
        let pointer_occluded = self.pointer_occluded(sample.view_pos, sample.viewport_size, panel);
        let options = self.layout_options(self.viewport_size);
        self.controller.on_modifiers_changed(
            target,
            &mut self.view,
            sample,
            &policy,
            &|from, to, kind| target.validate_custom_connection(from, to, kind),
            GestureHits {
                options,
                layout: layout.as_deref(),
                pointer_occluded,
                plan: self.hit_plan.as_ref(),
            },
        )
    }

    fn key<T: GraphCommandTarget + ?Sized>(
        &mut self,
        target: &mut T,
        sample: KeySample,
        ctx: InputContext,
        mut resolver: impl FnMut(KeySample) -> KeyBindingOverride,
    ) -> CanvasEffects {
        if !self.external_text_editing
            && let Some(surface) = &mut self.text_surface
        {
            surface.modifiers = sample.modifiers;
        }
        // A held pan must end even if focus, modifiers or bindings changed since key-down.
        let normalized_key = normalize_pan_key(sample.key);
        if !sample.pressed
            && self
                .space_pan_key
                .map_or(sample.key == LogicalKey::Space, |k| k == normalized_key)
        {
            return self.key_binding(target, KeyBinding::SpacePan(false), ctx);
        }
        if self.external_text_editing || sample.composing {
            return CanvasEffects::default();
        }
        let Some(binding) =
            self.keymap
                .resolve_with(self.profile().bindings, sample, resolver(sample))
        else {
            return CanvasEffects::default();
        };
        if binding == KeyBinding::SpacePan(false)
            && self.space_pan_key.is_some_and(|k| k != normalized_key)
        {
            return CanvasEffects::default();
        }
        let effects = self.key_binding(target, binding, ctx);
        if binding == KeyBinding::SpacePan(true) && self.space_held {
            self.space_pan_key = Some(normalized_key);
        }
        effects
    }

    fn key_binding<T: GraphCommandTarget + ?Sized>(
        &mut self,
        target: &mut T,
        binding: KeyBinding,
        ctx: InputContext,
    ) -> CanvasEffects {
        if binding == KeyBinding::SpacePan(false) {
            let temporary = self.mid_gesture_pan.is_some();
            let mut effects = CanvasEffects {
                consumed: self.clear_space_pan(),
                ..Default::default()
            };
            if temporary {
                self.return_overscroll(&mut effects);
                effects.redraw |= self.refresh_active_gesture_for_camera(
                    target,
                    Some(&|from, to, kind| target.validate_custom_connection(from, to, kind)),
                    &mut effects.events,
                );
            }
            return effects;
        }
        if self.external_text_editing || self.tool_mode() == ToolMode::Passthrough {
            return CanvasEffects::default();
        }
        let escape = binding == KeyBinding::Action(CanvasKeyAction::Escape);
        if escape && matches!(self.pointer, Some(HeldPointer::CustomPrimary { .. })) {
            return self.key_action(target, CanvasKeyAction::Escape);
        }
        if !ctx.has_keyboard_focus {
            return CanvasEffects::default();
        }
        if self.edit.is_some() {
            if escape {
                self.clear_space_pan();
                self.change_editing_node(None, crate::EditEndReason::Cancelled);
                let mut effects = self.cancel_gesture();
                effects.redraw = true;
                effects.consumed = true;
                return effects;
            }
            return CanvasEffects::default();
        }
        if let KeyBinding::Action(CanvasKeyAction::FocusNext { reverse }) = binding
            && self.profile().bindings.tab_navigation == crate::TabNavigationPolicy::ExitAtBoundary
            && self
                .view
                .tab_target(target, &target.policy(), reverse, false)
                .is_none()
        {
            return CanvasEffects::default();
        }
        let mut effects = match binding {
            KeyBinding::SpacePan(pressed) => {
                if pressed {
                    if self.mid_gesture_pan.is_none()
                        && self.tool_mode() != ToolMode::Custom
                        && !self.controller.is_external_dragging()
                        && (self.controller.follows_camera() || self.dragging_branch())
                    {
                        self.animator.cancel();
                        self.overscroll_return = false;
                        self.mid_gesture_pan = Some(super::MidGesturePan {
                            last_view: self.last_sample.map(|(s, _)| s.view_pos),
                            moved: false,
                        });
                    }
                    self.space_held = true;
                } else {
                    self.clear_space_pan();
                }
                CanvasEffects::default()
            }
            KeyBinding::Shortcut(HostShortcut::Copy | HostShortcut::Cut)
                if ctx.has_text_selection =>
            {
                return CanvasEffects::default();
            }
            KeyBinding::Shortcut(shortcut) => self.shortcut(target, shortcut),
            KeyBinding::Action(CanvasKeyAction::Escape)
                if ctx.has_text_selection
                    && self.pointer.is_none()
                    && self.controller.is_idle()
                    && !self.animator.is_active() =>
            {
                self.clear_space_pan();
                self.clicks.clear();
                CanvasEffects {
                    clear_text_selection: true,
                    redraw: true,
                    ..Default::default()
                }
            }
            KeyBinding::Action(action) => self.key_action(target, action),
        };
        if !matches!(
            binding,
            KeyBinding::Shortcut(HostShortcut::Paste | HostShortcut::Cut)
        ) || !matches!(
            effects.last_apply_outcome(),
            None | Some(ApplyOutcome::Noop)
        ) {
            effects.consumed = true;
        }
        effects
    }

    fn key_action<T: GraphCommandTarget + ?Sized>(
        &mut self,
        target: &T,
        action: CanvasKeyAction,
    ) -> CanvasEffects {
        let policy = target.policy();
        match action {
            CanvasKeyAction::NavigateBack | CanvasKeyAction::NavigateForward => {
                return self.navigate_history(
                    action == CanvasKeyAction::NavigateBack,
                    Some(self.effective_motion().camera),
                    ChangeOrigin::User,
                );
            }
            CanvasKeyAction::Escape => {
                self.clear_space_pan();
                if self.pointer.is_none() && self.controller.is_idle() {
                    if let Some(effects) = self.end_peek_reveal_inner(target, None) {
                        return effects;
                    }
                    if self.is_camera_preview_active() {
                        return self.cancel_camera_preview_inner(None);
                    }
                }
                let camera_stopped = self.animator.cancel();
                if self.pointer.is_some() || !self.controller.is_idle() || camera_stopped {
                    let mut effects = self.cancel_gesture();
                    effects.redraw |= camera_stopped;
                    return effects;
                }
                self.clicks.clear();
            }
            CanvasKeyAction::DeleteSelection => {
                self.cancel_gesture();
                self.view.prune_node_selection();
            }
            _ => {}
        }

        let navigation = matches!(
            action,
            CanvasKeyAction::NavigateParent
                | CanvasKeyAction::NavigateFirstChild
                | CanvasKeyAction::NavigatePrevSibling
                | CanvasKeyAction::NavigateNextSibling
                | CanvasKeyAction::NavigateSpatial { .. }
                | CanvasKeyAction::FocusNext { .. }
                | CanvasKeyAction::NavigateUpstream
                | CanvasKeyAction::NavigateDownstream
                | CanvasKeyAction::CycleLineagePeer { .. }
        );
        if navigation || action == CanvasKeyAction::SelectAll {
            self.keyboard_focus_visible = true;
        }
        // Match the single ordered selection target used by on_key.
        let candidate = self
            .view
            .selection
            .nodes
            .first()
            .copied()
            .filter(|&id| {
                action == CanvasKeyAction::ToggleCollapse && self.view.has_branch_children(id)
            })
            .map(|id| {
                let collapsed = self.view.is_collapsed(id);
                let mut descendants = self.view.descendants(id);
                if collapsed {
                    descendants.retain(|&node| !self.view.is_node_effectively_visible(node));
                }
                (id, collapsed, descendants)
            });
        let focus = self.view.focus_root();
        let previous = match action {
            CanvasKeyAction::ToggleCollapse => {
                Some(self.snapshot_visible(crate::ExitGhostReason::BranchFold))
            }
            CanvasKeyAction::FocusSubtree | CanvasKeyAction::ExitFocus => {
                Some(self.snapshot_visible(crate::ExitGhostReason::FocusHoist))
            }
            _ => None,
        };
        let mut effects = self
            .controller
            .on_key(target, &mut self.view, action, &policy);
        if navigation
            && self.profile().bindings.auto_reveal_keyboard_selection
            && effects
                .events
                .iter()
                .any(|e| matches!(e, CanvasEvent::SelectionChanged { .. }))
            && let Some(&id) = self.view.selection.nodes.first()
            && self.view.is_node_effectively_visible(id)
            && let Some(plan) = self.plan_reveal(
                target,
                crate::RevealTarget::Node(id),
                self.viewport_size,
                crate::RevealOptions::default().with_allow_unfold(false),
            )
            && plan.moved
        {
            let (_, reveal) = self.apply_reveal_checked_inner(
                target,
                &plan,
                Some(self.effective_motion().camera),
            );
            self.keyboard_reveal = self.animator.target().map(|destination| (id, destination));
            effects.merge(reveal);
        }
        if let Some((id, was_collapsed, descendants)) = candidate
            && was_collapsed != self.view.is_collapsed(id)
        {
            self.animate_fold(target, id, was_collapsed, descendants);
            self.drop_probe_dirty = true;
            effects.redraw = true;
        }
        if self.view.focus_root() != focus {
            if self.layout_animator.is_active() {
                self.layout_animator.clear();
                self.layout_generation = self.layout_generation.wrapping_add(1);
            }
            self.change_editing_node(None, crate::EditEndReason::FocusRootChanged);
            let canceled = self.cancel_gesture();
            effects.redraw |= canceled.redraw;
            if let Some(id) = self.view.focus_root() {
                let camera = self.center_focus(id, ChangeOrigin::User);
                effects.redraw |= camera.redraw;
                effects.events.extend(camera.events);
            }
        }
        if let Some(previous) = previous {
            self.finish_projection(target, previous);
            self.refresh_emphasis(target);
        }
        self.prune_transients(target);
        effects
    }

    fn shortcut<T: GraphCommandTarget + ?Sized>(
        &mut self,
        target: &mut T,
        shortcut: HostShortcut,
    ) -> CanvasEffects {
        if self.profile().bindings.host_shortcut_policy == crate::HostShortcutPolicy::EmitEvent
            && matches!(
                shortcut,
                HostShortcut::Undo
                    | HostShortcut::Redo
                    | HostShortcut::Copy
                    | HostShortcut::Cut
                    | HostShortcut::Paste
                    | HostShortcut::Duplicate
            )
        {
            return CanvasEffects {
                consumed: true,
                events: vec![CanvasEvent::ShortcutRequested(shortcut)],
                ..Default::default()
            };
        }
        if target.policy().is_read_only()
            && matches!(
                shortcut,
                HostShortcut::Undo
                    | HostShortcut::Redo
                    | HostShortcut::Cut
                    | HostShortcut::Paste
                    | HostShortcut::Duplicate
            )
        {
            let mut effects = self.cancel_gesture();
            self.report_outcome(&mut effects, ApplyOutcome::Rejected(CommitError::ReadOnly));
            return effects;
        }
        match shortcut {
            HostShortcut::Undo | HostShortcut::Redo => {
                self.history_command(target, shortcut == HostShortcut::Undo)
            }
            HostShortcut::Paste | HostShortcut::Duplicate => {
                self.clipboard_command(target, shortcut == HostShortcut::Duplicate)
            }
            HostShortcut::Cut => self.cut_selected_nodes(target),
            HostShortcut::Copy => {
                let mut effects = CanvasEffects::default();
                if target.copy_selection(&self.selected_visible_nodes()) {
                    effects.events.push(CanvasEvent::ClipboardCopied);
                }
                effects
            }
            HostShortcut::SelectAll => self.key_action(target, CanvasKeyAction::SelectAll),
            HostShortcut::FitView => {
                let padding = self.profile().camera.fit_view_padding_px;
                self.content_bounds(target)
                    .and_then(|bounds| {
                        self.fit_target(bounds, self.viewport_size, self.padded_insets(padding)?)
                    })
                    .map_or_else(CanvasEffects::default, |(viewport, anchor)| {
                        self.navigate_anchored(
                            viewport,
                            Some(anchor),
                            Some(self.effective_motion().camera),
                            ChangeOrigin::User,
                        )
                    })
            }
            HostShortcut::ZoomIn | HostShortcut::ZoomOut | HostShortcut::ResetZoom => {
                let center = self
                    .safe_viewport_rect(self.viewport_size)
                    .center()
                    .unwrap_or_default();
                let base = self.viewport_destination();
                let zoom = match shortcut {
                    HostShortcut::ZoomIn => base.zoom * 1.2,
                    HostShortcut::ZoomOut => base.zoom / 1.2,
                    _ => 1.0,
                };
                self.anchored_zoom_from(base, center, self.profile().camera.zoom_range.clamp(zoom))
                    .map_or_else(CanvasEffects::default, |viewport| {
                        self.move_anchored(
                            viewport,
                            Some(center),
                            Some(self.effective_motion().camera),
                            ChangeOrigin::User,
                        )
                    })
            }
        }
    }
}
