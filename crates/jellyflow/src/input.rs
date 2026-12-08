//! Native-event policy, tool arbitration, external drag-in, and gesture ownership shared by UI
//! adapters.

use crate::{
    CanvasController, CanvasEvent, CanvasHitTarget, CanvasKeyAction, CanvasPoint,
    CanvasPressAction, CanvasView, ChangeBatch, ChangeOrigin, ConnectionValidator, CursorHint,
    DropPreview, EdgeAnchor, EdgeEndpoint, EdgeId, EdgeKind, GraphChange, GraphPolicy, GraphSource,
    InteractionConfig, InteractionOutput, InteractionPresentation, LayoutAnimator, NodeId, PortId,
    ResizeHandle, SelectionMode, ToolMode, ViewDelta, ViewPoint, ViewSize, ViewportAnimator,
    ViewportHistory, ViewportTransform, ViewportTransition, WireDrop,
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
    /// Mindmap/workflow-style trackpad/wheel pan, middle-button pan, Space+left pan, pinch zooms.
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
#[non_exhaustive]
pub struct InputBindings {
    pub wheel: WheelMode,
    pub middle_button_pan: bool,
    pub right_button_pan: bool,
    pub space_left_pan: bool,
    /// When `true`, holding `Ctrl` + right-dragging starts an edge-cutting knife stroke.
    pub right_ctrl_cut: bool,
    pub connect_on_click: bool,
    /// When `true`, mindmap branch keyboard shortcuts (`F` fold, `Enter` focus hoist, `Shift+Enter`
    /// exit focus) are active. Disabled by default on [`InputPreset::Blueprint`] so DAG / Shader
    /// Graph hosts do not accidentally hoist subtrees on `Enter`.
    pub branch_shortcuts: bool,
    pub wheel_zoom_sensitivity: f32,
    pub fit_view_padding_px: f32,
}

impl InputBindings {
    /// Applies the binding profile's click-to-connect policy.
    pub fn sync_interaction_config(&self, config: &mut InteractionConfig) {
        config.connect_on_click = self.connect_on_click;
    }

    #[must_use]
    pub const fn with_branch_shortcuts(mut self, enabled: bool) -> Self {
        self.branch_shortcuts = enabled;
        self
    }

    #[must_use]
    pub const fn with_right_ctrl_cut(mut self, enabled: bool) -> Self {
        self.right_ctrl_cut = enabled;
        self
    }

    #[must_use]
    pub const fn with_connect_on_click(mut self, enabled: bool) -> Self {
        self.connect_on_click = enabled;
        self
    }

    #[must_use]
    pub const fn for_preset(preset: InputPreset) -> Self {
        match preset {
            InputPreset::Mouse => Self {
                wheel: WheelMode::Zoom,
                middle_button_pan: true,
                right_button_pan: false,
                space_left_pan: true,
                right_ctrl_cut: true,
                connect_on_click: true,
                branch_shortcuts: true,
                wheel_zoom_sensitivity: 0.005,
                fit_view_padding_px: 48.0,
            },
            InputPreset::Trackpad => Self {
                wheel: WheelMode::Pan,
                middle_button_pan: false,
                right_button_pan: false,
                space_left_pan: true,
                right_ctrl_cut: true,
                connect_on_click: true,
                branch_shortcuts: true,
                wheel_zoom_sensitivity: 0.005,
                fit_view_padding_px: 48.0,
            },
            InputPreset::Dify => Self {
                wheel: WheelMode::Pan,
                middle_button_pan: true,
                right_button_pan: false,
                space_left_pan: true,
                right_ctrl_cut: false,
                connect_on_click: true,
                branch_shortcuts: true,
                wheel_zoom_sensitivity: 0.005,
                fit_view_padding_px: 48.0,
            },
            InputPreset::Blueprint => Self {
                wheel: WheelMode::Zoom,
                middle_button_pan: true,
                right_button_pan: true,
                space_left_pan: true,
                right_ctrl_cut: true,
                connect_on_click: false,
                branch_shortcuts: false,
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
#[derive(Debug, Default, Clone, PartialEq)]
#[non_exhaustive]
pub struct SessionEffects {
    pub capture: PointerCaptureEffect,
    pub batch: ChangeBatch,
    pub events: Vec<CanvasEvent>,
    pub dropped_wire: Option<WireDrop>,
    pub context_menu: Option<ContextMenuRequest>,
    pub cursor: CursorHint,
    pub needs_tick: bool,
    pub needs_redraw: bool,
}

impl SessionEffects {
    #[must_use]
    pub fn changes(&self) -> &[GraphChange] {
        &self.batch.changes
    }
}

#[derive(Debug, Clone, Copy)]
enum HeldPointer {
    Controller(PointerButton),
    BlueprintRightPress(ViewPoint),
}

/// Owns canvas gesture arbitration, tool mode, external drag-in sessions, camera motion, and
/// layout animation ticks.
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
    viewport_history: ViewportHistory,
    layout_animator: LayoutAnimator,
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
            viewport_history: ViewportHistory::default(),
            layout_animator: LayoutAnimator::default(),
        }
    }

    #[must_use]
    pub fn controller(&self) -> &CanvasController {
        &self.controller
    }

    pub fn controller_mut(&mut self) -> &mut CanvasController {
        &mut self.controller
    }

    #[must_use]
    pub fn bindings(&self) -> InputBindings {
        self.bindings
    }

    #[must_use]
    pub fn tool_mode(&self) -> ToolMode {
        self.controller.tool_mode
    }

    pub fn set_tool_mode(&mut self, mode: ToolMode) {
        self.controller.tool_mode = mode;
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

    /// Enables or disables implicit `Ctrl + RightDrag` edge-cutting knife gestures.
    pub fn set_right_ctrl_cut(&mut self, enabled: bool) {
        self.bindings.right_ctrl_cut = enabled;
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
        self.auto_pan_active || self.animator.is_active() || self.layout_animator.is_active()
    }

    #[must_use]
    pub fn viewport_animator(&self) -> &ViewportAnimator {
        &self.animator
    }

    #[must_use]
    pub fn layout_animator(&self) -> &LayoutAnimator {
        &self.layout_animator
    }

    pub fn layout_animator_mut(&mut self) -> &mut LayoutAnimator {
        &mut self.layout_animator
    }

    /// Projects active interaction state merged with any in-flight `LayoutAnimator` node overrides.
    #[must_use]
    pub fn presentation<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        view: &CanvasView,
    ) -> InteractionPresentation {
        let mut pres = self.controller.presentation(source, view);
        pres.gesture_active |= self.pointer.is_some();
        if self.layout_animator.is_active() {
            pres.node_visual_overrides = self.layout_animator.visual_overrides();
            pres.node_size_overrides = self.layout_animator.size_overrides();
        }
        pres
    }

    /// Returns the live drop preview when dragging nodes or an external payload.
    #[must_use]
    pub fn drop_preview<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        view: &CanvasView,
    ) -> Option<DropPreview> {
        self.controller.presentation(source, view).drop_preview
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
        let events = if needs_redraw {
            vec![CanvasEvent::ViewportChanged {
                viewport: target,
                origin: ChangeOrigin::Programmatic,
            }]
        } else {
            Vec::new()
        };
        SessionEffects {
            events,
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
        let events = if view.viewport != before {
            vec![CanvasEvent::ViewportChanged {
                viewport: view.viewport,
                origin: ChangeOrigin::Programmatic,
            }]
        } else {
            Vec::new()
        };
        SessionEffects {
            events,
            needs_redraw: view.viewport != before || self.animator.is_active(),
            ..self.unchanged()
        }
    }

    #[must_use]
    pub fn viewport_history(&self) -> &ViewportHistory {
        &self.viewport_history
    }

    pub fn record_viewport_history(&mut self, viewport: ViewportTransform) {
        self.viewport_history.push(viewport);
    }

    /// Moves to a camera destination, recording the previous stop if the destination changes.
    /// Use this for discrete navigation such as framing nodes or visiting a bookmark.
    pub fn navigate_to(
        &mut self,
        view: &mut CanvasView,
        target: ViewportTransform,
        transition: Option<ViewportTransition>,
    ) -> SessionEffects {
        let previous = self.viewport_destination(view);
        let effects = self.move_viewport(view, target, transition);
        if !previous.nearly_equals(self.viewport_destination(view)) {
            self.record_viewport_history(previous);
        }
        effects
    }

    pub fn navigate_back(
        &mut self,
        view: &mut CanvasView,
        transition: Option<ViewportTransition>,
    ) -> SessionEffects {
        let Some(target) = self
            .viewport_history
            .go_back(self.viewport_destination(view))
        else {
            return self.unchanged();
        };
        self.move_viewport(view, target, transition)
    }

    pub fn navigate_forward(
        &mut self,
        view: &mut CanvasView,
        transition: Option<ViewportTransition>,
    ) -> SessionEffects {
        let Some(target) = self
            .viewport_history
            .go_forward(self.viewport_destination(view))
        else {
            return self.unchanged();
        };
        self.move_viewport(view, target, transition)
    }

    fn move_viewport(
        &mut self,
        view: &mut CanvasView,
        target: ViewportTransform,
        transition: Option<ViewportTransition>,
    ) -> SessionEffects {
        match transition {
            Some(transition) => self.animate_viewport_to(view, target, transition),
            None => self.set_viewport(view, target),
        }
    }

    fn viewport_destination(&self, view: &CanvasView) -> ViewportTransform {
        self.animator.target().unwrap_or(view.viewport)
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
        (self.space_held && self.bindings.space_left_pan)
            || self.controller.tool_mode == ToolMode::Hand
    }

    /// Emits a structured double-click event for the hit target under `pos`.
    pub fn on_double_click<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &CanvasView,
        pos: ViewPoint,
    ) -> SessionEffects {
        if self.controller.tool_mode == ToolMode::Passthrough || !pos.is_finite() {
            return self.unchanged();
        }
        let config = self.controller.config;
        let target = view.pick_layer(
            source,
            pos,
            config.connection_acquire_radius_px * 0.7,
            config.edge_pick_radius_px,
        );
        let event = match target {
            CanvasHitTarget::ForegroundNode(node) | CanvasHitTarget::BackdropNode(node) => {
                Some(CanvasEvent::NodeDoubleClicked {
                    node,
                    view_pos: pos,
                })
            }
            CanvasHitTarget::Edge(edge) => Some(CanvasEvent::EdgeDoubleClicked {
                edge,
                view_pos: pos,
            }),
            CanvasHitTarget::Background => pos.to_canvas_point(view.viewport).map(|canvas_pos| {
                CanvasEvent::CanvasDoubleClicked {
                    canvas_pos,
                    view_pos: pos,
                }
            }),
            CanvasHitTarget::Port(_) => None,
        };
        let mut events = Vec::new();
        if let Some(ev) = event {
            events.push(ev);
        }
        SessionEffects {
            events,
            ..self.unchanged()
        }
    }

    // -----------------------------------------------------------------------
    // External Drag-In API (e.g. Drag Excerpt from Reader Pane into Mindmap)
    // -----------------------------------------------------------------------

    pub fn on_external_drag_enter<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &CanvasView,
        pos: ViewPoint,
        payload_id: Option<String>,
    ) -> SessionEffects {
        let output = self
            .controller
            .on_external_drag_enter(source, view, pos, payload_id);
        self.finish(output)
    }

    pub fn on_external_drag_move<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &CanvasView,
        pos: ViewPoint,
        viewport_size: ViewSize,
    ) -> SessionEffects {
        self.on_external_drag_move_with_modifiers(
            source,
            view,
            pos,
            viewport_size,
            ModifiersState::default(),
        )
    }

    pub fn on_external_drag_move_with_modifiers<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &CanvasView,
        pos: ViewPoint,
        viewport_size: ViewSize,
        modifiers: ModifiersState,
    ) -> SessionEffects {
        let output = self.controller.on_external_drag_move_with_modifiers(
            source,
            view,
            pos,
            viewport_size,
            modifiers,
        );
        self.auto_pan_active = output.needs_tick;
        self.finish(output)
    }

    pub fn on_external_drag_drop<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &CanvasView,
        pos: ViewPoint,
    ) -> SessionEffects {
        self.on_external_drag_drop_with_modifiers(source, view, pos, ModifiersState::default())
    }

    pub fn on_external_drag_drop_with_modifiers<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &CanvasView,
        pos: ViewPoint,
        modifiers: ModifiersState,
    ) -> SessionEffects {
        self.auto_pan_active = false;
        let output = self
            .controller
            .on_external_drag_drop_with_modifiers(source, view, pos, modifiers);
        self.finish(output)
    }

    pub fn on_external_drag_cancel(&mut self) -> SessionEffects {
        self.auto_pan_active = false;
        let output = self.controller.on_external_drag_cancel();
        self.finish(output)
    }

    // -----------------------------------------------------------------------
    // Native Pointer & Keyboard Events
    // -----------------------------------------------------------------------

    pub fn on_canvas_pointer_down<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &mut CanvasView,
        button: PointerButton,
        pos: ViewPoint,
        modifiers: ModifiersState,
        policy: &GraphPolicy,
    ) -> SessionEffects {
        if self.controller.tool_mode == ToolMode::Passthrough
            || self.pointer.is_some()
            || pos.to_canvas_point(view.viewport).is_none()
        {
            return self.unchanged();
        }

        let mut canceled = false;
        if button == PointerButton::Right {
            canceled = self.controller.cancel().needs_redraw;
            if modifiers.control && self.bindings.right_ctrl_cut {
                let mode = self.bindings.selection_mode(modifiers);
                let mut effects = self.begin(button, |controller| {
                    controller.on_canvas_pointer_down(
                        source,
                        view,
                        pos,
                        CanvasPressAction::CutEdges,
                        mode,
                        policy,
                    )
                });
                effects.needs_redraw |= canceled;
                return effects;
            }
            if self.bindings.right_button_pan && self.context_menu_enabled {
                self.pointer = Some(HeldPointer::BlueprintRightPress(pos));
                return SessionEffects {
                    capture: PointerCaptureEffect::Capture(button),
                    needs_redraw: true,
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
            PointerButton::Left if self.should_intercept_canvas_left_down() => {
                CanvasPressAction::Pan
            }
            PointerButton::Left if self.controller.tool_mode == ToolMode::Lasso => {
                CanvasPressAction::Lasso
            }
            PointerButton::Left if self.controller.tool_mode == ToolMode::Cut => {
                CanvasPressAction::CutEdges
            }
            PointerButton::Left => CanvasPressAction::SelectOrMarquee,
            _ => CanvasPressAction::Pan,
        };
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
        if self.controller.tool_mode == ToolMode::Passthrough {
            return self.unchanged();
        }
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
        if self.controller.tool_mode == ToolMode::Passthrough {
            return self.unchanged();
        }
        if self.should_intercept_canvas_left_down()
            || matches!(self.controller.tool_mode, ToolMode::Lasso | ToolMode::Cut)
        {
            return self.on_canvas_pointer_down(
                source,
                view,
                PointerButton::Left,
                pos,
                modifiers,
                policy,
            );
        }
        if self.controller.tool_mode == ToolMode::Connect {
            let kind = self.controller.config.default_node_edge_kind;
            return self.on_node_connect_down(
                source,
                view,
                node,
                EdgeAnchor::default(),
                kind,
                pos,
                policy,
                None,
            );
        }
        if let Some(facts) = source.node(node)
            && (facts.is_container || facts.z_index < 0)
        {
            let in_handle = view.node_rect(source, node).is_none_or(|rect| {
                self.controller
                    .config
                    .hits_container_drag_handle(rect, pos, view.viewport)
            });
            // Pressing inside a container/backdrop frame's empty interior (or Shift+press when
            // full-body frame drag is enabled) enters PendingMarquee: plain clicks still select
            // the frame, while dragging box-selects cards inside the frame.
            let interior_marquee = !in_handle
                || (modifiers.shift
                    && self
                        .controller
                        .config
                        .container_drag_header_height
                        .is_none());
            if interior_marquee {
                return self.on_canvas_pointer_down(
                    source,
                    view,
                    PointerButton::Left,
                    pos,
                    modifiers,
                    policy,
                );
            }
        }
        let mode = self.bindings.selection_mode(modifiers);
        let carry_members = (self.controller.config.carry_container_members
            || self.controller.config.carry_branch_subtree)
            && !modifiers.alt;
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

    /// Starts a node-anchored connection wire (without ports) from `node`.
    #[allow(clippy::too_many_arguments)]
    pub fn on_node_connect_down<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &CanvasView,
        node: NodeId,
        anchor: EdgeAnchor,
        kind: EdgeKind,
        pos: ViewPoint,
        policy: &GraphPolicy,
        validator: Option<ConnectionValidator<'_>>,
    ) -> SessionEffects {
        self.begin(PointerButton::Left, |controller| {
            controller
                .on_node_connect_down(source, view, node, anchor, kind, pos, policy, validator)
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
        if self.controller.tool_mode == ToolMode::Passthrough {
            return self.unchanged();
        }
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
        if self.controller.tool_mode == ToolMode::Passthrough {
            return self.unchanged();
        }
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
        if self.controller.tool_mode == ToolMode::Passthrough {
            return self.unchanged();
        }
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
        if self.controller.tool_mode == ToolMode::Passthrough {
            return self.unchanged();
        }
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
        self.on_pointer_move_with_modifiers(
            source,
            view,
            pos,
            viewport_size,
            ModifiersState::default(),
            policy,
            validator,
        )
    }

    /// Pointer move handler with live modifier keys (`Shift` axis-lock drag & aspect-ratio resize,
    /// `Alt` temporary snap bypass).
    #[allow(clippy::too_many_arguments)]
    pub fn on_pointer_move_with_modifiers<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &mut CanvasView,
        pos: ViewPoint,
        viewport_size: ViewSize,
        modifiers: ModifiersState,
        policy: &GraphPolicy,
        validator: Option<ConnectionValidator<'_>>,
    ) -> SessionEffects {
        if self.controller.tool_mode == ToolMode::Passthrough
            || pos.to_canvas_point(view.viewport).is_none()
        {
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
        let mut output = self.controller.on_pointer_move_with_modifiers(
            source,
            view,
            pos,
            viewport_size,
            modifiers,
            policy,
            validator,
        );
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
                needs_redraw: true,
                ..self.unchanged()
            };
        }
        let output = self
            .controller
            .on_pointer_up(source, view, pos, policy, validator);
        let mut effects = self.finish(output);
        effects.capture = PointerCaptureEffect::Release;
        effects.needs_redraw = true;
        effects
    }

    pub fn on_pointer_leave(&mut self) -> SessionEffects {
        let output = self.controller.on_pointer_leave();
        self.finish(output)
    }

    /// Clears native gesture state on focus or capture loss.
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
            cursor: self.controller.cursor_hint(),
            needs_redraw: had_pointer || canceled.needs_redraw,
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

    /// Applies a direct screen-pixel pan delta (such as two-finger touch translation),
    /// independent of the active [`WheelMode`] preset.
    pub fn on_pan(&mut self, view: &mut CanvasView, delta_px: ViewDelta) -> SessionEffects {
        if !delta_px.is_finite() || delta_px.is_zero() {
            return self.unchanged();
        }
        let output = self.controller.on_wheel_pan(view, delta_px);
        if output.needs_redraw {
            self.animator.cancel();
        }
        self.finish(output)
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
        match action {
            CanvasKeyAction::NavigateBack => {
                return self.navigate_back(view, Some(ViewportTransition::FAST));
            }
            CanvasKeyAction::NavigateForward => {
                return self.navigate_forward(view, Some(ViewportTransition::FAST));
            }
            _ => {}
        }
        if action == CanvasKeyAction::Escape {
            let stopped = self.animator.cancel();
            if self.pointer.is_some() || stopped {
                let mut effects = self.on_cancel();
                effects.needs_redraw |= stopped;
                return effects;
            }
            self.space_held = false;
        }
        if action == CanvasKeyAction::ToggleCollapse {
            let candidates: Vec<(NodeId, bool, Vec<NodeId>)> = view
                .selection
                .nodes
                .iter()
                .copied()
                .filter(|&id| view.has_branch_children(id))
                .map(|id| {
                    let was_collapsed = view.is_collapsed(id);
                    let mut desc = view.descendants(id);
                    if was_collapsed {
                        desc.retain(|&d| !view.is_node_effectively_visible(d));
                    }
                    (id, was_collapsed, desc)
                })
                .collect();
            let output = self.controller.on_key(source, view, action, policy);
            let mut effects = self.finish(output);
            for (parent_id, was_collapsed, desc) in candidates {
                let now_collapsed = view.is_collapsed(parent_id);
                if was_collapsed && !now_collapsed {
                    if let Some(parent) = source.node(parent_id) {
                        let anchor = self.layout_animator.visual_pos(parent_id, parent.pos);
                        let revealed = desc
                            .into_iter()
                            .filter(|&d| view.is_node_effectively_visible(d))
                            .filter_map(|d| source.node(d).map(|n| (d, n.pos)));
                        if self.layout_animator.animate_spawn_from(anchor, revealed) {
                            effects.needs_redraw = true;
                        }
                    }
                } else if !was_collapsed && now_collapsed {
                    for d in desc {
                        if !view.is_node_effectively_visible(d) {
                            self.layout_animator.cancel_node(d);
                        }
                    }
                }
            }
            return effects;
        }
        let output = self.controller.on_key(source, view, action, policy);
        self.finish(output)
    }

    /// Advances viewport animation, layout motion interpolation, and edge auto-panning strictly
    /// from caller-supplied `dt_secs`. Stops ticking automatically once all motion settles.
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
        let mut extra_events = Vec::new();
        let mut moved = false;
        if let Some(next) =
            self.animator
                .advance(dt_secs, viewport_size, self.controller.constraints)
            && next != view.viewport
        {
            moved = true;
            view.viewport = next;
            extra_events.push(CanvasEvent::ViewportChanged {
                viewport: next,
                origin: ChangeOrigin::Programmatic,
            });
        }
        let layout_moved = self.layout_animator.advance(dt_secs);

        let mut output = if self.auto_pan_active {
            self.controller
                .on_tick(source, view, dt_secs, viewport_size, policy, validator)
        } else {
            InteractionOutput::default()
        };
        self.auto_pan_active = output.needs_tick;
        output.events.extend(extra_events);
        output.needs_redraw |= moved || layout_moved;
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
            effects.needs_redraw = true;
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
            batch: output.batch,
            events: output.events,
            dropped_wire: output.dropped_wire,
            cursor: self.controller.cursor_hint(),
            needs_tick: self.needs_tick(),
            needs_redraw: output.needs_redraw || capture == PointerCaptureEffect::Release,
            ..SessionEffects::default()
        }
    }

    fn unchanged(&self) -> SessionEffects {
        SessionEffects {
            cursor: self.controller.cursor_hint(),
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
