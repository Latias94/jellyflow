//! Native-event policy and gesture ownership shared by UI adapters.

use crate::{
    CanvasController, CanvasHitTarget, CanvasKeyAction, CanvasPoint, CanvasPressAction, CanvasView,
    ConnectionValidator, EdgeEndpoint, EdgeId, GraphChange, GraphPolicy, GraphSource,
    InteractionConfig, InteractionOutput, NodeId, PortId, ResizeHandle, SelectionMode, ViewDelta,
    ViewPoint, ViewSize, ViewportAnimator, ViewportTransform, ViewportTransition, WireDrop,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PointerButton {
    Left,
    Middle,
    Right,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct ModifiersState {
    pub shift: bool,
    pub alt: bool,
    pub control: bool,
    pub meta: bool,
    /// Platform command modifier (Cmd on macOS, Ctrl elsewhere).
    pub secondary: bool,
}

impl ModifiersState {
    #[must_use]
    pub const fn any(&self) -> bool {
        self.shift || self.alt || self.control || self.meta || self.secondary
    }

    #[must_use]
    pub const fn only_secondary(&self) -> bool {
        self.secondary && !self.shift && !self.alt && !(self.control && self.meta)
    }
}

/// Named native input profiles.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum InputPreset {
    /// Wheel zooms, middle-button or Space+left pans, click-to-connect enabled.
    #[default]
    Mouse,
    /// Two-axis wheel/trackpad pans, Cmd/Ctrl+wheel or trackpad pinch zooms.
    Trackpad,
    /// Dify-style trackpad/wheel pan, middle-button pan, Space+left pan, pinch zooms.
    Dify,
    /// Blueprint/Shader Graph style: wheel zooms, middle or right button pans.
    Blueprint,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WheelMode {
    Zoom,
    Pan,
}

/// Pointer and wheel policy shared by canvas adapters.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InputBindings {
    pub wheel: WheelMode,
    pub middle_button_pan: bool,
    pub right_button_pan: bool,
    pub space_left_pan: bool,
    pub connect_on_click: bool,
    pub wheel_zoom_sensitivity: f32,
    pub fit_view_padding_px: f32,
}

impl InputBindings {
    /// Applies the binding profile's click-to-connect policy.
    pub fn sync_interaction_config(&self, config: &mut InteractionConfig) {
        config.connect_on_click = self.connect_on_click;
    }

    #[must_use]
    pub const fn for_preset(preset: InputPreset) -> Self {
        match preset {
            InputPreset::Mouse => Self {
                wheel: WheelMode::Zoom,
                middle_button_pan: true,
                right_button_pan: false,
                space_left_pan: true,
                connect_on_click: true,
                wheel_zoom_sensitivity: 0.005,
                fit_view_padding_px: 48.0,
            },
            InputPreset::Trackpad => Self {
                wheel: WheelMode::Pan,
                middle_button_pan: false,
                right_button_pan: false,
                space_left_pan: true,
                connect_on_click: true,
                wheel_zoom_sensitivity: 0.005,
                fit_view_padding_px: 48.0,
            },
            InputPreset::Dify => Self {
                wheel: WheelMode::Pan,
                middle_button_pan: true,
                right_button_pan: false,
                space_left_pan: true,
                connect_on_click: true,
                wheel_zoom_sensitivity: 0.005,
                fit_view_padding_px: 48.0,
            },
            InputPreset::Blueprint => Self {
                wheel: WheelMode::Zoom,
                middle_button_pan: true,
                right_button_pan: true,
                space_left_pan: true,
                connect_on_click: false,
                wheel_zoom_sensitivity: 0.005,
                fit_view_padding_px: 48.0,
            },
        }
    }

    #[must_use]
    pub fn selection_mode(&self, modifiers: ModifiersState) -> SelectionMode {
        if modifiers.secondary {
            SelectionMode::Toggle
        } else if modifiers.shift {
            SelectionMode::Add
        } else {
            SelectionMode::Replace
        }
    }
}

impl Default for InputBindings {
    fn default() -> Self {
        Self::for_preset(InputPreset::default())
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PointerCaptureEffect {
    #[default]
    NoChange,
    Capture(PointerButton),
    Release,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ContextMenuRequest {
    pub target: CanvasHitTarget,
    pub canvas_pos: CanvasPoint,
    pub view_pos: ViewPoint,
}

/// Synchronous output to apply after dispatching one native input event.
#[derive(Debug, Default)]
pub struct SessionEffects {
    pub capture: PointerCaptureEffect,
    pub changes: Vec<GraphChange>,
    pub dropped_wire: Option<WireDrop>,
    pub context_menu: Option<ContextMenuRequest>,
    pub needs_tick: bool,
    pub needs_redraw: bool,
}

#[derive(Debug, Clone, Copy)]
enum HeldPointer {
    Controller(PointerButton),
    BlueprintRightPress(ViewPoint),
}

/// Owns canvas gesture arbitration and maps it to synchronous controller calls.
/// Adapters apply capture effects to their platform and report any capture failure via `on_cancel`.
#[derive(Debug, Clone)]
pub struct CanvasInputSession {
    controller: CanvasController,
    bindings: InputBindings,
    has_custom_bindings: bool,
    space_held: bool,
    pointer: Option<HeldPointer>,
    auto_pan_active: bool,
    context_menu_enabled: bool,
    animator: ViewportAnimator,
}

impl Default for CanvasInputSession {
    fn default() -> Self {
        Self::new(InteractionConfig::default())
    }
}

impl CanvasInputSession {
    #[must_use]
    pub fn new(config: InteractionConfig) -> Self {
        Self {
            controller: CanvasController::new(config),
            bindings: InputBindings {
                connect_on_click: config.connect_on_click,
                ..InputBindings::default()
            },
            has_custom_bindings: false,
            space_held: false,
            pointer: None,
            auto_pan_active: false,
            context_menu_enabled: false,
            animator: ViewportAnimator::default(),
        }
    }

    #[must_use]
    pub fn controller(&self) -> &CanvasController {
        &self.controller
    }

    /// Provides access to controller configuration and low-level APIs. Dispatch managed gestures
    /// through the session so capture ownership stays synchronized with the native adapter.
    pub fn controller_mut(&mut self) -> &mut CanvasController {
        &mut self.controller
    }

    #[must_use]
    pub fn bindings(&self) -> InputBindings {
        self.bindings
    }

    pub fn set_preset(&mut self, preset: InputPreset) {
        self.set_bindings(InputBindings::for_preset(preset));
    }

    pub fn set_bindings(&mut self, bindings: InputBindings) {
        self.bindings = bindings;
        self.has_custom_bindings = true;
        self.space_held &= bindings.space_left_pan;
        bindings.sync_interaction_config(&mut self.controller.config);
    }

    /// Applies a controller configuration, retaining any explicitly chosen binding profile.
    pub fn set_interaction_config(&mut self, mut config: InteractionConfig) {
        if self.has_custom_bindings {
            self.bindings.sync_interaction_config(&mut config);
        } else {
            self.bindings.connect_on_click = config.connect_on_click;
        }
        self.controller.config = config;
    }

    pub fn set_context_menu_enabled(&mut self, enabled: bool) {
        self.context_menu_enabled = enabled;
    }

    #[must_use]
    pub fn captured_button(&self) -> Option<PointerButton> {
        self.pointer.map(|pointer| match pointer {
            HeldPointer::Controller(button) => button,
            HeldPointer::BlueprintRightPress(_) => PointerButton::Right,
        })
    }

    #[must_use]
    pub fn has_pending_right_click(&self) -> bool {
        matches!(self.pointer, Some(HeldPointer::BlueprintRightPress(_)))
    }

    #[must_use]
    pub fn space_held(&self) -> bool {
        self.space_held
    }

    #[must_use]
    pub fn needs_tick(&self) -> bool {
        self.auto_pan_active || self.animator.is_active()
    }

    #[must_use]
    pub fn viewport_animator(&self) -> &ViewportAnimator {
        &self.animator
    }

    /// Sets a valid transform immediately and cancels any active camera motion.
    pub fn set_viewport(
        &mut self,
        view: &mut CanvasView,
        target: ViewportTransform,
    ) -> SessionEffects {
        if !target.is_valid() {
            return self.unchanged();
        }
        self.animator.cancel();
        let needs_redraw = view.viewport != target;
        view.viewport = target;
        SessionEffects {
            needs_redraw,
            ..self.unchanged()
        }
    }

    /// Starts or retargets an opt-in camera transition from the current viewport.
    pub fn animate_viewport_to(
        &mut self,
        view: &mut CanvasView,
        target: ViewportTransform,
        transition: ViewportTransition,
    ) -> SessionEffects {
        let before = view.viewport;
        let Some(initial) =
            self.animator
                .start(before, target, transition, self.controller.constraints)
        else {
            return self.unchanged();
        };
        view.viewport = initial;
        SessionEffects {
            needs_redraw: view.viewport != before || self.animator.is_active(),
            ..self.unchanged()
        }
    }

    /// Returns `true` when this key press arms Space+Left panning.
    pub fn on_space_key_down(&mut self, modifiers: ModifiersState) -> bool {
        if modifiers.any() || !self.bindings.space_left_pan {
            return false;
        }
        self.space_held = true;
        true
    }

    pub fn on_space_key_up(&mut self) {
        self.space_held = false;
    }

    #[must_use]
    pub fn should_intercept_canvas_left_down(&self) -> bool {
        self.space_held && self.bindings.space_left_pan
    }

    pub fn on_canvas_pointer_down<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &mut CanvasView,
        button: PointerButton,
        pos: ViewPoint,
        modifiers: ModifiersState,
        policy: &GraphPolicy,
    ) -> SessionEffects {
        if self.pointer.is_some() || pos.to_canvas_point(view.viewport).is_none() {
            return self.unchanged();
        }

        let mut canceled = false;
        if button == PointerButton::Right {
            canceled = self.controller.cancel().needs_redraw;
            if self.bindings.right_button_pan && self.context_menu_enabled {
                self.pointer = Some(HeldPointer::BlueprintRightPress(pos));
                return SessionEffects {
                    capture: PointerCaptureEffect::Capture(button),
                    needs_redraw: canceled,
                    ..self.unchanged()
                };
            }
            if !self.bindings.right_button_pan {
                return SessionEffects {
                    context_menu: self.context_menu(source, view, pos),
                    needs_redraw: canceled,
                    ..self.unchanged()
                };
            }
        }

        let action = match button {
            PointerButton::Middle if !self.bindings.middle_button_pan => return self.unchanged(),
            PointerButton::Left if !self.should_intercept_canvas_left_down() => {
                CanvasPressAction::SelectOrMarquee
            }
            _ => CanvasPressAction::Pan,
        };
        // A pan may start while an unheld click-to-connect wire is armed.
        if action == CanvasPressAction::Pan && self.controller.is_connecting() {
            canceled |= self.controller.cancel().needs_redraw;
        }
        let mode = self.bindings.selection_mode(modifiers);
        let mut effects = self.begin(button, |controller| {
            controller.on_canvas_pointer_down(source, view, pos, action, mode, policy)
        });
        effects.needs_redraw |= canceled;
        effects
    }

    pub fn on_node_select_down<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &mut CanvasView,
        node: NodeId,
        modifiers: ModifiersState,
        policy: &GraphPolicy,
    ) -> SessionEffects {
        let mode = self.bindings.selection_mode(modifiers);
        self.begin(PointerButton::Left, |controller| {
            controller.select_node_only(source, view, node, mode, policy)
        })
    }

    pub fn on_node_drag_down<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &mut CanvasView,
        node: NodeId,
        pos: ViewPoint,
        modifiers: ModifiersState,
        policy: &GraphPolicy,
    ) -> SessionEffects {
        let mode = self.bindings.selection_mode(modifiers);
        let carry_members = self.controller.config.group_carry_members && !modifiers.alt;
        self.begin(PointerButton::Left, |controller| {
            controller.on_node_pointer_down_with_carry(
                source,
                view,
                node,
                pos,
                mode,
                policy,
                carry_members,
            )
        })
    }

    pub fn on_port_pointer_down<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &mut CanvasView,
        port: PortId,
        pos: ViewPoint,
        policy: &GraphPolicy,
        validator: Option<ConnectionValidator<'_>>,
    ) -> SessionEffects {
        self.begin(PointerButton::Left, |controller| {
            controller.on_port_pointer_down(source, view, port, pos, policy, validator)
        })
    }

    pub fn on_resize_handle_down<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &mut CanvasView,
        node: NodeId,
        handle: ResizeHandle,
        pos: ViewPoint,
        policy: &GraphPolicy,
    ) -> SessionEffects {
        self.begin(PointerButton::Left, |controller| {
            controller.on_resize_handle_pointer_down(source, view, node, handle, pos, policy)
        })
    }

    pub fn on_edge_reconnect_down<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &CanvasView,
        edge: EdgeId,
        endpoint: EdgeEndpoint,
        pos: ViewPoint,
        policy: &GraphPolicy,
    ) -> SessionEffects {
        self.begin(PointerButton::Left, |controller| {
            controller.begin_edge_reconnect(source, view, edge, endpoint, pos, policy)
        })
    }

    pub fn on_edge_bend_down<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &mut CanvasView,
        edge: EdgeId,
        pos: ViewPoint,
        policy: &GraphPolicy,
    ) -> SessionEffects {
        self.begin(PointerButton::Left, |controller| {
            controller.on_edge_bend_pointer_down(source, view, edge, pos, policy)
        })
    }

    pub fn on_pointer_move<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &mut CanvasView,
        pos: ViewPoint,
        viewport_size: ViewSize,
        policy: &GraphPolicy,
        validator: Option<ConnectionValidator<'_>>,
    ) -> SessionEffects {
        if pos.to_canvas_point(view.viewport).is_none() {
            return self.unchanged();
        }
        let mut promoted = false;
        if let Some(HeldPointer::BlueprintRightPress(start)) = self.pointer {
            let raw = self.controller.config.canvas_drag_threshold_px;
            let threshold = if raw.is_finite() { raw.max(0.0) } else { 0.0 };
            if start.distance_to(pos) >= threshold {
                let output = self.controller.on_canvas_pointer_down(
                    source,
                    view,
                    start,
                    CanvasPressAction::Pan,
                    SelectionMode::Replace,
                    policy,
                );
                self.animator.cancel();
                promoted = output.needs_redraw;
                self.pointer = Some(HeldPointer::Controller(PointerButton::Right));
            } else {
                return self.unchanged();
            }
        }
        let before = view.viewport;
        let mut output =
            self.controller
                .on_pointer_move(source, view, pos, viewport_size, policy, validator);
        if view.viewport != before {
            self.animator.cancel();
        }
        output.needs_redraw |= promoted;
        self.auto_pan_active = output.needs_tick;
        self.finish(output)
    }

    pub fn on_pointer_up<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &mut CanvasView,
        button: Option<PointerButton>,
        pos: ViewPoint,
        policy: &GraphPolicy,
        validator: Option<ConnectionValidator<'_>>,
    ) -> SessionEffects {
        if self.pointer.is_none() || (button.is_some() && button != self.captured_button()) {
            return self.unchanged();
        }
        self.auto_pan_active = false;
        if let Some(HeldPointer::BlueprintRightPress(start)) = self.pointer.take() {
            return SessionEffects {
                capture: PointerCaptureEffect::Release,
                context_menu: self.context_menu(source, view, start),
                ..self.unchanged()
            };
        }
        let output = self
            .controller
            .on_pointer_up(source, view, pos, policy, validator);
        let mut effects = self.finish(output);
        effects.capture = PointerCaptureEffect::Release;
        effects
    }

    pub fn on_pointer_leave(&mut self) -> SessionEffects {
        let output = self.controller.on_pointer_leave();
        self.finish(output)
    }

    /// Clears native gesture state on focus or capture loss. Camera motion and hover continue
    /// independently of keyboard focus.
    pub fn on_cancel(&mut self) -> SessionEffects {
        let had_pointer = self.pointer.take().is_some();
        self.space_held = false;
        self.auto_pan_active = false;
        let canceled = self.controller.cancel();
        SessionEffects {
            capture: if had_pointer {
                PointerCaptureEffect::Release
            } else {
                PointerCaptureEffect::NoChange
            },
            needs_redraw: canceled.needs_redraw,
            ..self.unchanged()
        }
    }

    pub fn on_wheel(
        &mut self,
        view: &mut CanvasView,
        delta_px: ViewDelta,
        pos: ViewPoint,
        modifiers: ModifiersState,
    ) -> SessionEffects {
        if !delta_px.is_finite() || delta_px.is_zero() || !pos.is_finite() {
            return self.unchanged();
        }
        let zoom = match self.bindings.wheel {
            WheelMode::Zoom => !modifiers.shift,
            WheelMode::Pan => modifiers.secondary || modifiers.control,
        };
        if zoom {
            let sensitivity = self.bindings.wheel_zoom_sensitivity;
            if !sensitivity.is_finite() {
                return self.unchanged();
            }
            let exponent = (f64::from(delta_px.y) * f64::from(sensitivity)).clamp(-4.0, 4.0);
            return self.zoom_from_input(view, pos, exponent.exp());
        }
        let delta = if modifiers.shift && delta_px.x.abs() < 0.01 {
            ViewDelta::new(delta_px.y, 0.0)
        } else {
            delta_px
        };
        if delta.is_zero() {
            return self.unchanged();
        }
        let output = self.controller.on_wheel_pan(view, delta);
        if output.needs_redraw {
            self.animator.cancel();
        }
        self.finish(output)
    }

    pub fn on_pinch(
        &mut self,
        view: &mut CanvasView,
        scale_factor: f32,
        pos: ViewPoint,
    ) -> SessionEffects {
        if !scale_factor.is_finite() || scale_factor <= 0.0 {
            return self.unchanged();
        }
        self.zoom_from_input(view, pos, f64::from(scale_factor.clamp(0.25, 4.0)))
    }

    fn zoom_from_input(
        &mut self,
        view: &mut CanvasView,
        pos: ViewPoint,
        factor: f64,
    ) -> SessionEffects {
        if factor == 1.0 {
            return self.unchanged();
        }
        let target = (f64::from(view.viewport.zoom) * factor)
            .clamp(f64::from(f32::from_bits(1)), f64::from(f32::MAX)) as f32;
        let output = self.controller.on_wheel_zoom(view, pos, target);
        if output.needs_redraw {
            self.animator.cancel();
        }
        self.finish(output)
    }

    pub fn on_key_action<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &mut CanvasView,
        action: CanvasKeyAction,
        policy: &GraphPolicy,
    ) -> SessionEffects {
        if action == CanvasKeyAction::Escape {
            let stopped = self.animator.cancel();
            if self.pointer.is_some() || stopped {
                let mut effects = self.on_cancel();
                effects.needs_redraw |= stopped;
                return effects;
            }
            self.space_held = false;
        }
        let output = self.controller.on_key(source, view, action, policy);
        self.finish(output)
    }

    pub fn on_tick<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &mut CanvasView,
        dt_secs: f32,
        viewport_size: ViewSize,
        policy: &GraphPolicy,
        validator: Option<ConnectionValidator<'_>>,
    ) -> SessionEffects {
        if !self.needs_tick() || !dt_secs.is_finite() || dt_secs <= 0.0 {
            return self.unchanged();
        }
        let mut moved = false;
        if let Some(next) =
            self.animator
                .advance(dt_secs, viewport_size, self.controller.constraints)
        {
            moved = next != view.viewport;
            view.viewport = next;
        }
        let mut output = if self.auto_pan_active {
            self.controller
                .on_tick(source, view, dt_secs, viewport_size, policy, validator)
        } else {
            InteractionOutput::default()
        };
        self.auto_pan_active = output.needs_tick;
        output.needs_redraw |= moved;
        self.finish(output)
    }

    fn begin(
        &mut self,
        button: PointerButton,
        dispatch: impl FnOnce(&mut CanvasController) -> InteractionOutput,
    ) -> SessionEffects {
        if self.pointer.is_some() {
            return self.unchanged();
        }
        let output = dispatch(&mut self.controller);
        let captured = self.controller.is_pointer_captured();
        if captured {
            self.animator.cancel();
            self.pointer = Some(HeldPointer::Controller(button));
        }
        let mut effects = self.finish(output);
        if captured {
            effects.capture = PointerCaptureEffect::Capture(button);
        }
        effects
    }

    fn finish(&mut self, output: InteractionOutput) -> SessionEffects {
        let mut capture = PointerCaptureEffect::NoChange;
        if matches!(self.pointer, Some(HeldPointer::Controller(_)))
            && !self.controller.is_pointer_captured()
        {
            self.pointer = None;
            self.auto_pan_active = false;
            capture = PointerCaptureEffect::Release;
        }
        SessionEffects {
            capture,
            changes: output.changes,
            dropped_wire: output.dropped_wire,
            needs_tick: self.needs_tick(),
            needs_redraw: output.needs_redraw,
            ..SessionEffects::default()
        }
    }

    fn unchanged(&self) -> SessionEffects {
        SessionEffects {
            needs_tick: self.needs_tick(),
            ..SessionEffects::default()
        }
    }

    fn context_menu<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        view: &CanvasView,
        pos: ViewPoint,
    ) -> Option<ContextMenuRequest> {
        if !self.context_menu_enabled {
            return None;
        }
        let config = self.controller.config;
        Some(ContextMenuRequest {
            target: view.pick_layer(
                source,
                pos,
                config.connection_acquire_radius_px * 0.75,
                config.edge_pick_radius_px,
            ),
            canvas_pos: pos.to_canvas_point(view.viewport)?,
            view_pos: pos,
        })
    }
}
