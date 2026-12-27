use crate::input::ContextMenuRequest;
use crate::interaction::{CanvasPressAction, GestureHits};
use crate::{
    CanvasEffects, CanvasEvent, CanvasPart, ChangeBatch, ChangeOrigin, ConnectTriggerMode,
    CustomPointerEvent, CustomPointerPhase, FocusEffect, GraphChange, GraphCommandTarget,
    GraphSource, HitTarget, InputContext, MiniMapProjection, NodeId, PointerButton, PointerSample,
    SelectionMode, TextDragPolicy, ToolMode, ViewPoint, ViewRect, ViewportTransform,
};

use super::{CanvasEngine, DocumentStamp, HeldPointer, PointerFallback};

#[derive(Clone, Copy, PartialEq)]
enum PressOwner {
    Canvas,
    Child,
    Editor,
    Text,
}

impl CanvasEngine {
    fn primary_owner(
        &self,
        hit: HitTarget,
        modifiers: crate::ModifiersState,
        ctx: InputContext,
        container_interior: bool,
    ) -> PressOwner {
        if self.has_active_gesture() {
            return PressOwner::Canvas;
        }
        if self.tool_mode() == ToolMode::Custom {
            if ctx.child_owns_press() {
                return PressOwner::Child;
            }
            if matches!(hit, HitTarget::Node(node) if self.editing_node() == Some(node)) {
                return PressOwner::Editor;
            }
            return PressOwner::Canvas;
        }
        if self.tool_mode() == ToolMode::Passthrough
            || !matches!(
                hit,
                HitTarget::Node(_) | HitTarget::Background | HitTarget::Edge(_)
            )
        {
            return PressOwner::Canvas;
        }
        let is_pan = self.space_held || self.tool_mode() == ToolMode::Hand;
        let canvas_tool = matches!(self.tool_mode(), ToolMode::Lasso | ToolMode::Cut);
        if is_pan || canvas_tool {
            return PressOwner::Canvas;
        }
        if ctx.child_owns_press() {
            return PressOwner::Child;
        }
        if self.tool_mode() != ToolMode::Select {
            return PressOwner::Canvas;
        }
        if matches!(hit, HitTarget::Node(node) if self.editing_node() == Some(node)) {
            return PressOwner::Editor;
        }
        if matches!(hit, HitTarget::Node(_))
            && !container_interior
            && self
                .profile()
                .connection
                .node_body_connect_modifier
                .matches(modifiers)
        {
            return PressOwner::Canvas;
        }
        let selectable = ctx.over_selectable_text
            && match self.profile().text {
                TextDragPolicy::SelectWhenSelected => {
                    !modifiers.shift
                        && !modifiers.secondary
                        && matches!(hit, HitTarget::Node(node) if self.view.selection().nodes.contains(&node))
                }
                TextDragPolicy::SelectText => true,
                TextDragPolicy::SelectWithModifier => modifiers.alt,
                TextDragPolicy::DragCardUnlessEditing => false,
            };
        if selectable {
            PressOwner::Text
        } else {
            PressOwner::Canvas
        }
    }

    fn record_text_surface<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        hit: HitTarget,
        sample: PointerSample,
        context: InputContext,
    ) {
        let container_interior =
            matches!(hit, HitTarget::Node(node) if self.container_interior(source, node, sample));
        self.text_surface = Some(super::TextSurface {
            hit,
            modifiers: sample.modifiers,
            context,
            container_interior,
            scene: self.view.scene_rev(),
            viewport: self.viewport(),
        });
    }

    pub(super) fn text_cursor(&self) -> bool {
        self.text_surface.is_some_and(|surface| {
            matches!(
                self.primary_owner(
                    surface.hit,
                    surface.modifiers,
                    surface.context,
                    surface.container_interior,
                ),
                PressOwner::Text | PressOwner::Editor
            )
        })
    }

    fn arm_pointer_fallback(
        &self,
        edit_ended: bool,
        rect: Option<ViewRect>,
    ) -> Option<PointerFallback> {
        edit_ended
            .then_some(rect)
            .flatten()
            .map(|rect| PointerFallback {
                rect,
                stamp: self.frame_hit_stamp(),
                occluder_rev: self.occluder_rev,
            })
    }

    fn pointer_fallback_matches(&self, fallback: Option<PointerFallback>, pos: ViewPoint) -> bool {
        self.hit_stamp.is_none()
            && fallback.is_some_and(|fb| {
                fb.stamp == self.frame_hit_stamp()
                    && fb.occluder_rev == self.occluder_rev
                    && fb.rect.contains_point(pos)
            })
    }

    pub(super) fn pointer_down<T: GraphCommandTarget + ?Sized>(
        &mut self,
        target: &T,
        sample: PointerSample,
        ctx: InputContext,
        stamp: DocumentStamp,
    ) -> CanvasEffects {
        self.last_input_allows_body_connect = ctx.allow_drag && !ctx.child_owns_press();
        if ctx.over_occluder || self.occluded(sample.view_pos) {
            self.record_text_surface(target, HitTarget::Occluder, sample, ctx);
            return CanvasEffects::default();
        }
        if self.mid_gesture_pan.is_some() {
            // Click-armed wires have no captured button. A second press while Space is
            // down must not replace the suspended wire with a normal canvas pan.
            return CanvasEffects {
                consumed: true,
                ..Default::default()
            };
        }
        if !ctx.allow_drag
            || self.pointer.is_some()
            || self.controller.is_external_dragging()
            || !sample.view_pos.is_finite()
            || self.tool_mode() == ToolMode::Passthrough
        {
            return CanvasEffects::default();
        }
        self.set_viewport_size(sample.viewport_size);
        let (part, hover_owner, _) = self.input_hit(target, sample.view_pos, ctx);
        let hit = part.target();
        // Closing an inline editor can immediately invalidate native hit regions.
        let adornment = match hit {
            HitTarget::NodeAdornment(node, slot) => self
                .hit_plan
                .as_ref()
                .and_then(|plan| plan.hits.adornment_rect(node, slot))
                .map(|rect| (node, slot, rect)),
            _ => None,
        };
        let part_rect = self
            .hit_plan
            .as_ref()
            .and_then(|plan| plan.part_hit_rect(part));
        let label_visual_center = match part.precise_target() {
            HitTarget::EdgeLabel(edge, label_index) => self
                .hit_plan
                .as_ref()
                .and_then(|plan| plan.hits.visual_rect(edge, label_index))
                .and_then(ViewRect::center)
                .and_then(|p| p.to_canvas_point(self.view.viewport())),
            _ => None,
        };
        let primary = sample.button == PointerButton::Left;
        let editing_here = self.editing_node().is_some_and(|node| {
            hit_node(target, hit) == Some(node)
                || (matches!(hit, HitTarget::Overlay(_)) && hover_owner == Some(node))
        });
        let policy = target.policy();
        let profile = *self.profile();
        let selection = profile.bindings.selection_mode(sample.modifiers);
        let is_pan = if primary {
            self.space_held
                || self.tool_mode() == ToolMode::Hand
                || profile.bindings.pan_button.contains(sample.button)
        } else {
            profile.bindings.pan_button.contains(sample.button)
        };
        let right_cut = sample.button == PointerButton::Right
            && sample.modifiers.control
            && profile.bindings.right_ctrl_cut
            && self.tool_mode() != ToolMode::Custom;
        let tool = self.tool_mode();
        let container_interior =
            matches!(hit, HitTarget::Node(node) if self.container_interior(target, node, sample));
        self.record_text_surface(target, hit, sample, ctx);
        let owner = if primary {
            self.primary_owner(hit, sample.modifiers, ctx, container_interior)
        } else if ctx.child_owns_press() && (!is_pan || tool == ToolMode::Custom) {
            PressOwner::Child
        } else {
            PressOwner::Canvas
        };

        if matches!(hit, HitTarget::Overlay(_) | HitTarget::Occluder)
            || owner != PressOwner::Canvas
            || (tool == ToolMode::Custom && editing_here && !self.controller.is_connecting())
        {
            self.last_input_allows_body_connect = false;
            self.clicks.clear();
            return CanvasEffects {
                focus: if primary && owner == PressOwner::Text && !ctx.has_keyboard_focus {
                    FocusEffect::RequestCanvas
                } else {
                    FocusEffect::NoChange
                },
                ..CanvasEffects::default()
            };
        }
        if sample.button == PointerButton::Right
            && !is_pan
            && !profile.bindings.context_menu
            && self.controller.is_connecting()
        {
            let mut effects = self.cancel_gesture();
            effects.consumed = true;
            effects.redraw = true;
            return effects;
        }
        if primary
            && tool == ToolMode::Custom
            && self.external_text_editing
            && !is_pan
            && !self.controller.is_connecting()
            && !matches!(hit, HitTarget::MiniMap | HitTarget::OffscreenIndicator(_))
        {
            return CanvasEffects::default();
        }
        let active_click_connect = primary
            && self.controller.is_connecting()
            && !self.space_held
            && !profile.bindings.pan_button.contains(sample.button);
        let resume_return = self.overscroll_return && active_click_connect;
        if self.overscroll_return && !is_pan && !active_click_connect {
            self.snap_overscroll_to_constraints();
        }
        // A direct pan takes over the displayed overshoot and owns its next release.
        self.overscroll_return = false;
        self.animator.cancel();
        let edit_ended = self.editing_node().is_some() && !editing_here;
        if edit_ended {
            self.change_editing_node(None, crate::EditEndReason::ClickedOutside);
        }
        let mut effects = if primary && hit == HitTarget::MiniMap {
            self.clicks.clear();
            self.start_minimap(target, sample, ctx.minimap_rect)
        } else if primary && matches!(hit, HitTarget::OffscreenIndicator(_)) {
            self.clicks.begin(
                hit,
                part,
                sample,
                profile.gestures.canvas_drag_threshold_px,
                &profile.gestures,
            );
            self.pointer = Some(HeldPointer::Click {
                part,
                start: sample.view_pos,
                mode: selection,
                fallback: self.arm_pointer_fallback(edit_ended, part_rect),
            });
            CanvasEffects::default()
        } else if active_click_connect {
            self.primary_press(
                target,
                sample,
                ctx,
                part,
                edit_ended,
                part_rect,
                editing_here,
                label_visual_center,
            )
        } else if right_cut || (primary && tool == ToolMode::Cut && !is_pan) {
            self.cancel_gesture();
            self.controller.on_canvas_pointer_down(
                target,
                &mut self.view,
                sample,
                CanvasPressAction::CutEdges,
                selection,
                &policy,
                hit,
            )
        } else if sample.button == PointerButton::Right && profile.bindings.context_menu {
            let canceled = self.cancel_gesture_core(!is_pan);
            if is_pan {
                self.pointer = Some(HeldPointer::RightClickOrPan {
                    start: sample,
                    part,
                    fallback: self.arm_pointer_fallback(edit_ended, part_rect),
                });
                CanvasEffects {
                    redraw: true,
                    consumed: true,
                    ..CanvasEffects::default()
                }
            } else {
                let mut effects = self.context_menu(target, part, sample.view_pos);
                effects.redraw |= canceled.redraw;
                effects
            }
        } else if is_pan || (primary && tool == ToolMode::Lasso) {
            self.cancel_gesture_core(!is_pan);
            let action = if is_pan {
                CanvasPressAction::Pan
            } else {
                CanvasPressAction::Lasso
            };
            self.controller.on_canvas_pointer_down(
                target,
                &mut self.view,
                sample,
                action,
                selection,
                &policy,
                hit,
            )
        } else if primary && tool == ToolMode::Custom {
            let _ = self.cancel_gesture();
            self.clicks.clear();
            let Some(canvas_pos) = sample.view_pos.to_canvas_point(self.viewport()) else {
                return CanvasEffects::default();
            };
            self.pointer = Some(HeldPointer::CustomPrimary {
                doc: stamp.key,
                last_view: sample.view_pos,
                last_canvas: canvas_pos,
                pressure: sample.pressure,
                modifiers: sample.modifiers,
            });
            let mut effects = CanvasEffects::default();
            effects.events.push(CanvasEvent::CustomPointer(
                CustomPointerEvent::new(
                    CustomPointerPhase::Down,
                    stamp.key,
                    sample.view_pos,
                    canvas_pos,
                    sample.modifiers,
                )
                .with_pressure(sample.pressure),
            ));
            effects
        } else if primary
            && tool == ToolMode::Select
            && !self.controller.is_connecting()
            && let Some((node, slot, rect)) = adornment
        {
            self.clicks.clear();
            self.pointer = Some(HeldPointer::Adornment {
                node,
                slot,
                fallback: self.arm_pointer_fallback(edit_ended, Some(rect)),
            });
            CanvasEffects::default()
        } else if primary {
            self.primary_press(
                target,
                sample,
                ctx,
                part,
                edit_ended,
                part_rect,
                editing_here,
                label_visual_center,
            )
        } else {
            self.clicks.clear();
            CanvasEffects::default()
        };
        // Resolve the entire armed click under the transform used by input_hit.
        if resume_return {
            self.return_overscroll(&mut effects);
        }
        if self.controller.is_pointer_captured() && self.pointer.is_none() {
            self.pointer = Some(HeldPointer::Gesture(sample.button));
        }
        if self.pointer.is_some() {
            self.last_sample = Some((sample, ctx.minimap_rect));
            if self.gesture_stamp.is_none() {
                self.gesture_stamp = Some(stamp);
            }
            effects.consumed = true;
            effects.redraw = true;
        }
        if effects.consumed && primary && !ctx.has_keyboard_focus {
            effects.focus = FocusEffect::RequestCanvas;
        }
        effects.suppress_text_selection = primary && effects.consumed;
        effects.clear_text_selection = primary && effects.consumed && ctx.has_text_selection;
        effects.redraw |= edit_ended;
        effects
    }

    #[allow(clippy::too_many_arguments)]
    fn primary_press<T: GraphCommandTarget + ?Sized>(
        &mut self,
        target: &T,
        sample: PointerSample,
        ctx: InputContext,
        part: CanvasPart,
        edit_ended: bool,
        part_rect: Option<ViewRect>,
        editing_here: bool,
        label_visual_center: Option<crate::CanvasPoint>,
    ) -> CanvasEffects {
        let hit = part.target();
        let profile = *self.profile();
        let policy = target.policy();
        let connect_tool = self.tool_mode() == ToolMode::Connect;
        let selection = profile.bindings.selection_mode(sample.modifiers);
        let connection_active = self.controller.is_connecting();
        let validator = |from, to, kind| target.validate_custom_connection(from, to, kind);
        let mut effects = match hit {
            HitTarget::Port(port) if !policy.is_read_only() => {
                self.controller.on_port_pointer_down(
                    target,
                    &mut self.view,
                    port,
                    sample,
                    &policy,
                    Some(&validator),
                )
            }
            HitTarget::Connect(node, side) => self.controller.on_node_connect_down(
                target,
                &self.view,
                node,
                profile
                    .connection
                    .resolve_node_handle_anchor(side, profile.connection.default_node_edge_kind),
                profile.connection.default_node_edge_kind,
                profile.connection.node_handle_trigger,
                Some(side),
                sample,
                &policy,
                Some(&validator),
            ),
            HitTarget::Node(node)
            | HitTarget::NodeAdornment(node, _)
            | HitTarget::Resize(node, _)
            | HitTarget::DropBadge(node, _)
                if connection_active || (connect_tool && matches!(hit, HitTarget::Node(_))) =>
            {
                let anchor = self.controller.resolve_click_connect_node_anchor(
                    target,
                    &self.view,
                    node,
                    sample,
                    self.hit_plan.as_ref(),
                    Some(&validator),
                );
                self.controller.on_node_connect_down(
                    target,
                    &self.view,
                    node,
                    anchor,
                    profile.connection.default_node_edge_kind,
                    ConnectTriggerMode::ClickOrDrag,
                    None,
                    sample,
                    &policy,
                    Some(&validator),
                )
            }
            HitTarget::Node(node)
                if !connect_tool
                    && !connection_active
                    && !editing_here
                    && !self.container_interior(target, node, sample)
                    && profile
                        .connection
                        .node_body_connect_modifier
                        .matches(sample.modifiers) =>
            {
                let anchor = self.controller.resolve_node_body_connect_anchor(
                    target,
                    &self.view,
                    node,
                    sample.view_pos,
                    self.hit_plan.as_ref(),
                );
                self.controller.on_node_connect_down(
                    target,
                    &self.view,
                    node,
                    anchor,
                    profile.connection.default_node_edge_kind,
                    ConnectTriggerMode::DragOnly,
                    None,
                    sample,
                    &policy,
                    Some(&validator),
                )
            }
            HitTarget::Reconnect(edge, endpoint) if !connect_tool && !connection_active => self
                .controller
                .begin_edge_reconnect(target, &self.view, edge, endpoint, sample, &policy),
            HitTarget::Bend(edge) if !connect_tool && !connection_active => self
                .controller
                .on_edge_bend_pointer_down(target, &mut self.view, edge, sample, &policy),
            HitTarget::Resize(node, handle) if !connect_tool && !connection_active => {
                self.controller.on_resize_handle_pointer_down(
                    target,
                    &mut self.view,
                    node,
                    handle,
                    sample,
                    &policy,
                )
            }
            HitTarget::GroupResize(handle) if !connect_tool && !connection_active => {
                let presentation = self.presentation(target);
                self.controller.on_group_resize_down(
                    target,
                    &self.view,
                    &presentation,
                    handle,
                    sample,
                    &policy,
                )
            }
            HitTarget::Node(node) => self.node_press(target, node, sample, selection, editing_here),
            HitTarget::Port(port) => target
                .port(port)
                .map_or_else(CanvasEffects::default, |port| {
                    self.node_press(target, port.node, sample, selection, editing_here)
                }),
            HitTarget::StructuralBranch(child) if !connect_tool && !connection_active => {
                // Only the start of the interactive path is a reconnect handle.
                // For fork routes this is the fork, never the shared trunk.
                let can_reparent = matches!(part, CanvasPart::BranchReconnectKnob(_))
                    && target
                        .node(child)
                        .is_some_and(|n| self.view.can_drag_node(&policy, &n));
                self.pointer = Some(HeldPointer::Branch {
                    child,
                    start: sample.view_pos,
                    can_reparent,
                    dragged: false,
                    mode: selection,
                });
                CanvasEffects::default()
            }
            HitTarget::SummaryBracket(_) if !connect_tool && !connection_active => {
                self.pointer = Some(HeldPointer::Click {
                    part,
                    start: sample.view_pos,
                    mode: selection,
                    fallback: None,
                });
                CanvasEffects::default()
            }
            HitTarget::Edge(_) | HitTarget::Background
                if !connect_tool
                    && !connection_active
                    && (matches!(part, CanvasPart::Host(_) | CanvasPart::EdgeLabel { .. })
                        || matches!(hit, HitTarget::Edge(id) if target.edge(id).is_some_and(|facts| policy.edge_selectable(&facts)))) =>
            {
                if let HitTarget::EdgeLabel(edge, label_index) = part.precise_target() {
                    self.controller.arm_edge_label_drag(
                        target,
                        &self.view,
                        edge,
                        label_index,
                        sample,
                        label_visual_center,
                    );
                }
                self.pointer = Some(HeldPointer::Click {
                    part,
                    start: sample.view_pos,
                    mode: selection,
                    fallback: self.arm_pointer_fallback(edit_ended, part_rect),
                });
                CanvasEffects::default()
            }
            _ if connection_active => {
                let pointer_occluded =
                    self.pointer_occluded(sample.view_pos, sample.viewport_size, ctx.minimap_rect);
                if !pointer_occluded {
                    self.ensure_hit_plan(target);
                }
                let options = self.layout_options(self.viewport_size);
                self.controller.finish_click_connect_background(
                    target,
                    &self.view,
                    sample,
                    &policy,
                    Some(&validator),
                    GestureHits {
                        options,
                        pointer_occluded,
                        plan: self.hit_plan.as_ref(),
                        layout: None,
                    },
                )
            }
            _ => self.controller.on_canvas_pointer_down(
                target,
                &mut self.view,
                sample,
                CanvasPressAction::SelectOrMarquee,
                selection,
                &policy,
                hit,
            ),
        };
        let track = !connect_tool
            && !connection_active
            && !self.controller.is_connecting()
            && (self.controller.is_pointer_captured() || self.pointer.is_some());
        match hit {
            HitTarget::SummaryBracket(_) | HitTarget::Background | HitTarget::Edge(_) if track => {
                let threshold = if matches!(part, CanvasPart::EdgeLabel { .. }) {
                    profile.gestures.node_drag_threshold_px
                } else {
                    profile.gestures.canvas_drag_threshold_px
                };
                self.clicks
                    .begin(hit, part, sample, threshold, &profile.gestures);
            }
            HitTarget::Node(_) | HitTarget::Bend(_) | HitTarget::Resize(..) if track => {
                let threshold = if matches!(hit, HitTarget::Node(node) if self.container_interior(target, node, sample))
                {
                    profile.gestures.canvas_drag_threshold_px
                } else if matches!(hit, HitTarget::Bend(_)) {
                    profile.gestures.connection_drag_threshold_px
                } else {
                    profile.gestures.node_drag_threshold_px
                };
                self.clicks
                    .begin(hit, part, sample, threshold, &profile.gestures);
            }
            _ => self.clicks.clear(),
        }
        effects.consumed |= connection_active;
        effects
    }

    pub(super) fn container_interior<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        node: NodeId,
        sample: PointerSample,
    ) -> bool {
        let geometry = self.profile().gestures;
        source
            .node(node)
            .is_some_and(|facts| facts.is_container || facts.z_index < 0)
            && self.live_node_rect(node).is_some_and(|rect| {
                let rect = self.view.active_bounds(
                    node,
                    self.hit_plan.as_ref().map(crate::HitPlan::hulls),
                    rect,
                );
                !geometry.hits_container_drag_handle(rect, sample.view_pos, self.view.viewport)
                    || (sample.modifiers.shift && geometry.container_drag_header_height.is_none())
            })
    }

    fn node_press<T: GraphCommandTarget + ?Sized>(
        &mut self,
        target: &T,
        node: NodeId,
        sample: PointerSample,
        selection: SelectionMode,
        editing_here: bool,
    ) -> CanvasEffects {
        let mut policy = target.policy();
        if self.container_interior(target, node, sample) {
            return self.controller.on_canvas_pointer_down(
                target,
                &mut self.view,
                sample,
                CanvasPressAction::SelectOrMarquee,
                selection,
                &policy,
                HitTarget::Node(node),
            );
        }
        if editing_here {
            policy.read_only = true;
        }
        let gestures = self.profile().gestures;
        let carry = (gestures.carry_container_members || gestures.carry_branch_subtree)
            && (!gestures.alt_disables_drag_carry || !sample.modifiers.alt);
        self.controller.on_node_pointer_down_with_carry(
            target,
            &mut self.view,
            node,
            sample,
            selection,
            &policy,
            carry,
        )
    }

    pub(super) fn pointer_move<T: GraphCommandTarget + ?Sized>(
        &mut self,
        target: &T,
        sample: PointerSample,
        ctx: InputContext,
        events: &mut Vec<CanvasEvent>,
    ) -> CanvasEffects {
        if !sample.view_pos.is_finite()
            || self.tool_mode() == ToolMode::Passthrough
            || self.controller.is_external_dragging()
        {
            return CanvasEffects::default();
        }
        self.set_viewport_size(sample.viewport_size);
        self.last_sample = Some((sample, ctx.minimap_rect));
        self.last_input_allows_body_connect = ctx.allow_drag && !ctx.child_owns_press();
        if let Some(pan) = &mut self.mid_gesture_pan {
            if let Some(prev) = pan.last_view.replace(sample.view_pos) {
                let delta = crate::ViewDelta::between(prev, sample.view_pos);
                pan.moved |= !delta.is_zero();
                self.direct_pan(delta, events);
            }
            let redraw = self.refresh_active_gesture_for_camera(
                target,
                Some(&|from, to, kind| target.validate_custom_connection(from, to, kind)),
                events,
            );
            return CanvasEffects {
                consumed: true,
                redraw: redraw || !events.is_empty(),
                ..Default::default()
            };
        }
        if let Some(HeldPointer::CustomPrimary { doc, .. }) = self.pointer {
            let Some(canvas_pos) = sample.view_pos.to_canvas_point(self.viewport()) else {
                return CanvasEffects::default();
            };
            self.pointer = Some(HeldPointer::CustomPrimary {
                doc,
                last_view: sample.view_pos,
                last_canvas: canvas_pos,
                pressure: sample.pressure,
                modifiers: sample.modifiers,
            });
            let effects = CanvasEffects {
                consumed: true,
                ..Default::default()
            };
            events.push(CanvasEvent::CustomPointer(
                CustomPointerEvent::new(
                    CustomPointerPhase::Move,
                    doc,
                    sample.view_pos,
                    canvas_pos,
                    sample.modifiers,
                )
                .with_pressure(sample.pressure),
            ));
            return effects;
        }
        self.clicks.moved(sample);
        if self.awaiting_drop_label(target) {
            if self.pointer_occluded(sample.view_pos, sample.viewport_size, ctx.minimap_rect) {
                self.awaiting_drop_label_publish = false;
                self.controller.clear_occluded_targets();
            } else {
                return CanvasEffects {
                    consumed: true,
                    ..Default::default()
                };
            }
        }
        match self.pointer {
            Some(HeldPointer::MiniMap(projection)) => {
                return self.pan_minimap_into(projection, sample, events);
            }
            Some(HeldPointer::RightClickOrPan { start, .. }) => {
                if !self.promote_right_pan(target, start, sample) {
                    return CanvasEffects {
                        consumed: true,
                        ..CanvasEffects::default()
                    };
                }
            }
            Some(HeldPointer::Branch {
                can_reparent,
                start,
                ref mut dragged,
                ..
            }) => {
                *dragged |= start.distance_to(sample.view_pos)
                    >= self
                        .controller
                        .profile
                        .gestures
                        .connection_drag_threshold_px;
                return CanvasEffects {
                    consumed: true,
                    redraw: can_reparent,
                    ..CanvasEffects::default()
                };
            }
            Some(HeldPointer::Click { .. }) if self.controller.is_pointer_captured() => {}
            Some(HeldPointer::Adornment { .. } | HeldPointer::Click { .. }) => {
                return CanvasEffects {
                    consumed: true,
                    ..CanvasEffects::default()
                };
            }
            _ => {}
        }
        if self.controller.is_panning() {
            self.overscroll_return = false;
            self.animator.cancel();
        }
        if self.controller.is_idle() {
            if self
                .profile()
                .interaction
                .suppress_hover_during_camera_motion
                && (self.is_camera_active() || self.has_canvas_owned_camera_stream())
            {
                self.hover_suppressed_by_camera = true;
                return CanvasEffects {
                    redraw: self.controller.clear_hover(),
                    ..Default::default()
                };
            }
            self.hover_suppressed_by_camera = false;
            self.pending_hover_refresh = false;
            let (part, bridge, hover_edge) = self.input_hit(target, sample.view_pos, ctx);
            self.record_text_surface(target, part.target(), sample, ctx);
            return self.controller.on_hover(
                target,
                &self.view,
                part,
                sample.view_pos,
                bridge,
                hover_edge,
                self.hit_plan.as_ref(),
            );
        }
        let pointer_occluded =
            self.pointer_occluded(sample.view_pos, sample.viewport_size, ctx.minimap_rect);
        if self.controller.is_connecting() && !pointer_occluded {
            self.ensure_hit_plan(target);
        }
        let layout = self.gesture_layout_geometry(target);
        let validator = |from, to, kind| target.validate_custom_connection(from, to, kind);
        let options = self.layout_options(self.viewport_size);
        let mut effects = self.controller.advance_pointer(
            target,
            &mut self.view,
            sample,
            &target.policy(),
            Some(&validator),
            GestureHits {
                options,
                pointer_occluded,
                plan: self.hit_plan.as_ref(),
                layout: layout.as_deref(),
            },
            crate::interaction::PointerStep::Move,
            events,
        );
        effects.consumed = true;
        effects
    }

    pub(super) fn pointer_up<T: GraphCommandTarget + ?Sized>(
        &mut self,
        target: &T,
        sample: PointerSample,
        ctx: InputContext,
    ) -> CanvasEffects {
        let Some(pointer) = self
            .pointer
            .filter(|pointer| pointer.button() == sample.button)
        else {
            return CanvasEffects::default();
        };
        if !sample.view_pos.is_finite() {
            return self.cancel_gesture();
        }
        self.set_viewport_size(sample.viewport_size);
        if let HeldPointer::CustomPrimary { doc, .. } = pointer {
            let Some(canvas_pos) = sample.view_pos.to_canvas_point(self.viewport()) else {
                return self.cancel_gesture();
            };
            self.pointer = None;
            self.last_sample = Some((sample, ctx.minimap_rect));
            let mut effects = CanvasEffects {
                consumed: true,
                redraw: true,
                ..CanvasEffects::default()
            };
            effects.events.push(CanvasEvent::CustomPointer(
                CustomPointerEvent::new(
                    CustomPointerPhase::Up,
                    doc,
                    sample.view_pos,
                    canvas_pos,
                    sample.modifiers,
                )
                .with_pressure(sample.pressure),
            ));
            return effects;
        }
        self.clicks.moved(sample);
        let (part, bridge, hover_edge) = if self.clicks.is_pressed()
            || ctx.over_selectable_text
            || matches!(
                pointer,
                HeldPointer::Branch { .. } | HeldPointer::Adornment { .. }
            ) {
            self.input_hit(target, sample.view_pos, ctx)
        } else {
            (CanvasPart::Canvas, None, None)
        };
        let hit = part.target();
        let mut release_part = part;
        let mut release_hit = hit;
        self.record_text_surface(target, hit, sample, ctx);
        let (mut effects, confirmed) = match pointer {
            HeldPointer::Adornment {
                node,
                slot,
                fallback,
            } => {
                let mut effects = CanvasEffects::default();
                let fallback = !matches!(
                    hit,
                    HitTarget::Overlay(_)
                        | HitTarget::Occluder
                        | HitTarget::MiniMap
                        | HitTarget::OffscreenIndicator(_)
                        | HitTarget::NodeAdornment(..)
                ) && self.pointer_fallback_matches(fallback, sample.view_pos);
                if (hit == HitTarget::NodeAdornment(node, slot) || fallback)
                    && self
                        .hit_plan
                        .as_ref()
                        .is_some_and(|plan| plan.adornment_owner(&self.view, node))
                {
                    effects
                        .events
                        .push(CanvasEvent::NodeAdornmentClicked { node, slot });
                }
                (effects, false)
            }
            HeldPointer::MiniMap(projection) => (self.pan_minimap(projection, sample), false),
            HeldPointer::RightClickOrPan {
                start,
                part: pressed_part,
                fallback,
            } => {
                if self.promote_right_pan(target, start, sample) {
                    self.release_machine(target, sample, ctx)
                } else {
                    let rehit = self.input_hit(target, start.view_pos, ctx).0;
                    let adornment_valid = match pressed_part {
                        CanvasPart::NodeAdornment { node, .. } => self
                            .hit_plan
                            .as_ref()
                            .is_some_and(|plan| plan.adornment_owner(&self.view, node)),
                        _ => true,
                    };
                    let fallback = adornment_valid
                        && !matches!(
                            rehit.target(),
                            HitTarget::Overlay(_) | HitTarget::Occluder | HitTarget::MiniMap
                        )
                        && !matches!(
                            rehit.target(),
                            HitTarget::OffscreenIndicator(_) if rehit.target() != pressed_part.target()
                        )
                        && self.pointer_fallback_matches(fallback, start.view_pos);
                    let part = if rehit != pressed_part && fallback {
                        pressed_part
                    } else {
                        rehit
                    };
                    (self.context_menu(target, part, start.view_pos), false)
                }
            }
            HeldPointer::Branch {
                child,
                start,
                dragged,
                can_reparent,
                mode,
                ..
            } => {
                let dragging = dragged
                    || start.distance_to(sample.view_pos)
                        >= self.profile().gestures.connection_drag_threshold_px;
                let effects = self.controller.on_hover(
                    target,
                    &self.view,
                    part,
                    sample.view_pos,
                    bridge,
                    hover_edge,
                    self.hit_plan.as_ref(),
                );
                if self.view.structural_route(child).is_some() {
                    if !dragging
                        && hit == HitTarget::StructuralBranch(child)
                        && target.policy().structural_branch_selectable()
                    {
                        self.view.selection.select_structural_branch(child, mode);
                    } else if dragging
                        && can_reparent
                        && let HitTarget::Node(parent) = hit
                        && !target.policy().is_read_only()
                        && parent != child
                        && !self.view.ancestors(parent).contains(&child)
                        && target.node(child).is_some_and(|n| {
                            n.branch_parent != Some(parent)
                                && self.view.can_drag_node(&target.policy(), &n)
                        })
                    {
                        let order = self
                            .view
                            .branch_children(Some(parent))
                            .last()
                            .and_then(|&id| target.node(id))
                            .map_or(0, |n| n.sibling_order.saturating_add(10));
                        self.controller.output.batch =
                            ChangeBatch::new(vec![GraphChange::ReparentBranch {
                                node: child,
                                parent: Some(parent),
                                sibling_order: order,
                                side: Some(crate::BranchSide::Auto),
                            }]);
                    }
                }
                (effects, false)
            }
            HeldPointer::Click {
                part: pressed,
                fallback,
                ..
            } => {
                let fallback = !matches!(
                    hit,
                    HitTarget::Overlay(_) | HitTarget::Occluder | HitTarget::MiniMap
                ) && !matches!(
                    hit,
                    HitTarget::OffscreenIndicator(_) if hit != pressed.target()
                ) && self.pointer_fallback_matches(fallback, sample.view_pos);
                if pressed != part && fallback {
                    release_part = pressed;
                    release_hit = pressed.target();
                }
                let matched = pressed == release_part;
                if self.controller.is_pointer_captured() {
                    let (effects, click) = self.release_machine(target, sample, ctx);
                    (effects, click && matched)
                } else {
                    (CanvasEffects::default(), matched)
                }
            }
            HeldPointer::Gesture(_) => self.release_machine(target, sample, ctx),
            HeldPointer::CustomPrimary { .. } => unreachable!("custom stroke was released above"),
        };
        let click = if confirmed {
            self.clicks.release(release_hit, release_part, sample)
        } else {
            self.clicks.clear();
            None
        };
        if let (Some((_, _, double)), HeldPointer::Click { mode, .. }) = (click, pointer) {
            if let HitTarget::SummaryBracket(id) = release_hit
                && self.view.is_node_effectively_visible(id)
                && target
                    .node(id)
                    .is_some_and(|n| target.policy().node_selectable(&n))
            {
                self.view.selection.select_node(id, mode);
                effects.consumed = true;
            }
            if let HitTarget::OffscreenIndicator(representative) = release_hit
                && let Some(item) = self.hit_plan.as_ref().and_then(|plan| {
                    plan.offscreen_indicators()
                        .iter()
                        .find(|item| item.representative == representative)
                })
            {
                let policy = self.profile().interaction.offscreen_indicator_click_policy;
                if policy != crate::OffscreenIndicatorClickPolicy::Focus {
                    effects.events.push(CanvasEvent::OffscreenIndicatorClicked {
                        representative,
                        count: item.count,
                        includes_selected: item.includes_selected,
                    });
                }
                if policy != crate::OffscreenIndicatorClickPolicy::EmitEvent {
                    let options = crate::FocusOptions::default()
                        .with_transition(self.effective_motion().camera);
                    effects.merge(self.focus_node_with_inner(target, representative, options));
                }
            }
            if let HitTarget::Edge(edge) = release_hit {
                effects = self.select_edge(target, edge, sample, mode);
            }
            if matches!(
                release_part,
                CanvasPart::Host(_) | CanvasPart::EdgeLabel { .. }
            ) && let Some(canvas_pos) = sample.view_pos.to_canvas_point(self.viewport())
            {
                let modifiers = sample.modifiers;
                effects.events.push(CanvasEvent::PartClicked {
                    part: release_part,
                    canvas_pos,
                    modifiers,
                });
                if let CanvasPart::EdgeLabel { edge, slot } = release_part {
                    effects.events.push(CanvasEvent::EdgeLabelClicked {
                        edge,
                        label_index: slot,
                        view_pos: sample.view_pos,
                    });
                    if double {
                        effects.events.push(CanvasEvent::EdgeLabelDoubleClicked {
                            edge,
                            label_index: slot,
                            view_pos: sample.view_pos,
                        });
                    }
                }
                if double {
                    effects.events.push(CanvasEvent::PartDoubleClicked {
                        part: release_part,
                        canvas_pos,
                        modifiers,
                    });
                }
            }
        } else if let (
            Some((HitTarget::Edge(_), origin_part @ CanvasPart::EdgeLabel { edge, slot }, true)),
            HeldPointer::Gesture(_),
        ) = (click, pointer)
            && let Some(canvas_pos) = sample.view_pos.to_canvas_point(self.viewport())
        {
            // Click 1 on an unselected midpoint label spawned a bend handle under the cursor;
            // Click 2 landing on that bend handle still completes the label double-click.
            effects.events.push(CanvasEvent::PartDoubleClicked {
                part: origin_part,
                canvas_pos,
                modifiers: sample.modifiers,
            });
            effects.events.push(CanvasEvent::EdgeLabelDoubleClicked {
                edge,
                label_index: slot,
                view_pos: sample.view_pos,
            });
        }
        self.pointer = None;
        self.last_sample = Some((sample, ctx.minimap_rect));
        effects.redraw = true;
        effects.consumed = true;
        if let Some((hit, origin_part, true)) = click
            && !matches!(origin_part, CanvasPart::Host(_))
        {
            self.double_click(target, hit, sample.view_pos, &mut effects);
        }
        effects
    }

    fn release_machine<T: GraphCommandTarget + ?Sized>(
        &mut self,
        target: &T,
        sample: PointerSample,
        ctx: InputContext,
    ) -> (CanvasEffects, bool) {
        let pointer_occluded =
            self.pointer_occluded(sample.view_pos, sample.viewport_size, ctx.minimap_rect);
        if self.controller.is_connecting() && !pointer_occluded {
            self.ensure_hit_plan(target);
        }
        let layout = self.gesture_layout_geometry(target);
        let validator = |from, to, kind| target.validate_custom_connection(from, to, kind);
        let velocity = self.controller.pan_release_velocity(sample);
        let options = self.layout_options(self.viewport_size);
        let result = self.controller.on_pointer_up(
            target,
            &mut self.view,
            sample,
            &target.policy(),
            Some(&validator),
            GestureHits {
                options,
                pointer_occluded,
                plan: self.hit_plan.as_ref(),
                layout: layout.as_deref(),
            },
        );
        let camera = self.camera_settings(self.viewport_size);
        if let (Some(velocity), Some(inertia)) = (velocity, self.effective_motion().pan_inertia)
            && camera.constrain(self.viewport()) == Some(self.viewport())
        {
            self.motion_origin = ChangeOrigin::User;
            self.animator
                .start_coast(self.view.viewport, velocity, inertia, camera.constraints);
        }
        result
    }

    fn select_edge<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        edge: crate::EdgeId,
        sample: PointerSample,
        mode: crate::SelectionMode,
    ) -> CanvasEffects {
        let mut effects = CanvasEffects::default();
        if !source
            .edge(edge)
            .is_some_and(|facts| source.policy().edge_selectable(&facts))
        {
            return effects;
        }
        let before = self.view.selection.clone();
        self.view.selection.select_edge(edge, mode);
        effects.events.push(CanvasEvent::EdgeClicked {
            edge,
            view_pos: sample.view_pos,
        });
        if self.view.selection != before {
            effects.events.push(CanvasEvent::SelectionChanged {
                selection: self.view.selection.clone(),
                origin: ChangeOrigin::User,
            });
        }
        effects
    }

    fn double_click<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        hit: HitTarget,
        view_pos: ViewPoint,
        effects: &mut CanvasEffects,
    ) {
        match hit {
            HitTarget::Node(node) => effects
                .events
                .push(CanvasEvent::NodeDoubleClicked { node, view_pos }),
            HitTarget::SummaryBracket(node)
                if source
                    .node(node)
                    .is_some_and(|n| source.policy().node_selectable(&n)) =>
            {
                effects
                    .events
                    .push(CanvasEvent::NodeDoubleClicked { node, view_pos })
            }
            HitTarget::Resize(node, handle) => {
                if let Some(facts) = source
                    .node(node)
                    .filter(|n| self.view.can_resize_node(&source.policy(), n))
                {
                    let mut sizing = facts.sizing;
                    if handle.moves_horizontal() {
                        sizing.width = crate::AxisSize::Auto;
                    }
                    if handle.moves_vertical() {
                        sizing.height = crate::AxisSize::Auto;
                    }
                    if sizing != facts.sizing {
                        self.controller.output.batch =
                            ChangeBatch::new(vec![GraphChange::ResizeNode { node, sizing }]);
                    }
                }
            }
            HitTarget::Edge(edge) => effects
                .events
                .push(CanvasEvent::EdgeDoubleClicked { edge, view_pos }),
            HitTarget::Background => {
                if let Some(canvas_pos) = view_pos.to_canvas_point(self.view.viewport) {
                    effects.events.push(CanvasEvent::CanvasDoubleClicked {
                        canvas_pos,
                        view_pos,
                    });
                }
            }
            HitTarget::Bend(edge) => {
                if let Some(facts) = source.edge(edge)
                    && source.policy().edge_bendable(&facts)
                    && facts.route.center().is_some()
                {
                    self.controller.output.batch =
                        ChangeBatch::new(vec![GraphChange::SetEdgeRoute {
                            edge,
                            route: facts.route.with_center(None),
                            waypoints: None,
                        }]);
                }
            }
            _ => {}
        }
    }

    fn context_menu<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        part: CanvasPart,
        view_pos: ViewPoint,
    ) -> CanvasEffects {
        let Some(canvas_pos) = view_pos.to_canvas_point(self.viewport()) else {
            return CanvasEffects::default();
        };
        CanvasEffects {
            consumed: true,
            events: vec![CanvasEvent::ContextMenuRequested(ContextMenuRequest::new(
                source,
                part.target(),
                part,
                canvas_pos,
                view_pos,
            ))],
            ..CanvasEffects::default()
        }
    }

    fn promote_right_pan<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        start: PointerSample,
        sample: PointerSample,
    ) -> bool {
        let distance = start.view_pos.distance_to(sample.view_pos);
        if distance == 0.0 || distance < self.profile().gestures.canvas_drag_threshold_px {
            return false;
        }

        self.controller.on_canvas_pointer_down(
            source,
            &mut self.view,
            start,
            CanvasPressAction::Pan,
            SelectionMode::Replace,
            &source.policy(),
            HitTarget::Background,
        );
        self.pointer = Some(HeldPointer::Gesture(PointerButton::Right));
        true
    }

    fn start_minimap<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        sample: PointerSample,
        panel: Option<ViewRect>,
    ) -> CanvasEffects {
        let presentation = self.presentation(source);
        let Some(projection) = self.minimap_projection(source, &presentation, panel) else {
            return CanvasEffects::default();
        };
        self.controller.cancel();
        self.pointer = Some(HeldPointer::MiniMap(projection));
        self.pan_minimap(projection, sample)
    }

    fn pan_minimap(
        &mut self,
        projection: MiniMapProjection,
        sample: PointerSample,
    ) -> CanvasEffects {
        let mut effects = CanvasEffects::default();
        let inner = self.pan_minimap_into(projection, sample, &mut effects.events);
        effects.redraw = inner.redraw;
        effects.consumed = true;
        effects
    }

    fn pan_minimap_into(
        &mut self,
        projection: MiniMapProjection,
        sample: PointerSample,
        events: &mut Vec<CanvasEvent>,
    ) -> CanvasEffects {
        let viewport = self.viewport();
        let center = projection.minimap_to_canvas(sample.view_pos);
        let pan = projection.viewport_pan_for_center_in_rect(
            center,
            viewport,
            self.safe_viewport_rect(sample.viewport_size),
        );
        let redraw = self.move_viewport_events(
            ViewportTransform { pan, ..viewport },
            ChangeOrigin::User,
            events,
        );
        CanvasEffects {
            redraw,
            consumed: true,
            ..CanvasEffects::default()
        }
    }
}

fn hit_node<S: GraphSource + ?Sized>(source: &S, target: HitTarget) -> Option<NodeId> {
    match target {
        HitTarget::Node(node) | HitTarget::Connect(node, _) | HitTarget::Resize(node, _) => {
            Some(node)
        }
        HitTarget::Port(port) => source.port(port).map(|facts| facts.node),
        _ => None,
    }
}
