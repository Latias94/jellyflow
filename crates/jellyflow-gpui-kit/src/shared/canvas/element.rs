use std::cell::{Cell, RefCell};
use std::rc::Rc;

use jellyflow::{
    AxisSize, CanvasEngine, CanvasRect, CanvasSize, DropIntent, EdgeInkPlan, FrameHits, FramePlan,
    GraphCommandTarget, InputContext, MeasuredPort, NodeEmphasis, NodeId, NodeLayer,
    NodeLayoutItem, NodeMeasurement, OverlayId, PortMeasurement, ViewPoint, ViewRect, ViewSize,
    clip_hit_rect,
};
use rustc_hash::FxHashMap;

use crate::backend::{prelude::FluentBuilder as _, *};
use crate::shared::node::{
    InputRegions, MiniMapOverlayPainter, NodeRenderInputs, PortRecorder, local_rect,
};
use crate::shared::paint::{
    DebugPaint, EdgePaintContext, OverlayPaintContext, measure_detach_pill, paint_backdrop_dim,
    paint_background_and_grid, paint_debug, paint_edges, paint_exiting_edges, paint_exiting_nodes,
    paint_indicators, paint_minimap, paint_overlays, view_to_window,
};
use crate::{
    CanvasAppearance, CanvasLayerPainter, CanvasPaintContext, CanvasPaintLayer,
    DropPreviewRenderContext, DropPreviewRenderer, EdgeHoverActionContext, EdgeHoverActionRenderer,
    EdgeLabelRenderContext, EdgeLabelRenderer, EdgeStyleResolver, MiniMapNodeStyle,
    MiniMapPaintContext, MiniMapStyleResolver, NodeHoverChromeContext, NodeHoverChromeRenderer,
    NodeRenderContext, NodeRenderer, SelectionOverlayContext, SelectionOverlayRenderer,
};

use super::{FlowCanvas, FlowCanvasEvent};

// Kit dispatches actions before raw key listeners. Only KeyDownEvent carries both
// is_held and prefer_character_input, so let these chords reach handle_key_down.
// Targeted unbinding leaves menu actions and unrelated host bindings intact.
struct CanvasKeyBindings(KeymapVersion);
impl Global for CanvasKeyBindings {}

fn install_canvas_key_bindings(cx: &mut App) {
    // Later Kit bindings at equal depth take precedence. Recheck only when
    // the host changes the keymap, including after a complete reload.
    let keymap = cx.key_bindings();
    if cx
        .try_global::<CanvasKeyBindings>()
        .is_some_and(|seen| seen.0 == keymap.borrow().version())
    {
        return;
    }
    let copy = if cfg!(target_os = "macos") {
        "cmd-c"
    } else {
        "ctrl-c"
    };
    let mut bindings = Vec::new();
    for (key, action, context) in [
        (copy, "input::Copy", "JellyflowCopy"),
        ("tab", "root::Tab", "JellyflowTab"),
        ("shift-tab", "root::TabPrev", "JellyflowTab"),
    ] {
        let unbind = KeyBinding::new(key, Unbind(action.into()), Some(context));
        let needs_unbind = keymap
            .borrow()
            .bindings()
            .rev()
            .filter(|binding| binding.keystrokes() == unbind.keystrokes())
            .find_map(|binding| {
                if binding.action().name() == action {
                    Some(true)
                } else if binding.action().partial_eq(unbind.action())
                    && binding.predicate() == unbind.predicate()
                {
                    Some(false)
                } else {
                    None
                }
            })
            .unwrap_or(false);
        if needs_unbind {
            bindings.push(unbind);
        }
    }
    if !bindings.is_empty() {
        cx.bind_keys(bindings);
    }
    cx.set_global(CanvasKeyBindings(keymap.borrow().version()));
}

impl<S: GraphCommandTarget + 'static> Render for FlowCanvas<S> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let window_id = window.window_handle().window_id();
        install_canvas_key_bindings(cx);
        if self.subscribed_window != Some(window_id) {
            self.window_subscriptions.clear();
            if self.subscribed_window.replace(window_id).is_some() {
                self.handle_focus_lost(window, cx);
                self.last_pointer = None;
                self.focus_before_press = None;
                self.press_over_child.set(false);
                self.drag_host = super::DragHost::Idle;
            }
            self.tick_scheduled.clear();
            let weak = cx.entity().downgrade();
            self.window_subscriptions
                .push(
                    window.observe_window_visibility(move |visibility, window, cx| {
                        let _ = weak.update(cx, |canvas, cx| {
                            if canvas.subscribed_window != Some(window_id) {
                                return;
                            }
                            canvas.tick_scheduled.clear();
                            if visibility.is_visible() {
                                canvas.ensure_tick_scheduled(window, cx);
                                // Animated edges are resolved during paint.
                                cx.notify();
                            }
                        });
                    }),
                );
            self.window_subscriptions.push(cx.on_focus_out(
                &self.focus_handle,
                window,
                |this, _, window, cx| {
                    // Deactivation also empties GPUI's focus path. Its observer owns WindowBlur.
                    if window.is_window_active() {
                        this.handle_focus_lost(window, cx);
                    }
                },
            ));
            self.window_subscriptions.push(cx.observe_window_activation(
                window,
                |this, window, cx| {
                    if !window.is_window_active() {
                        this.handle_window_blur(window, cx);
                    }
                },
            ));
            let weak = cx.entity().downgrade();
            let focus = self.focus_handle.clone();
            self.window_subscriptions
                .push(cx.intercept_keystrokes(move |event, window, cx| {
                    if window.window_handle().window_id() != window_id
                        || event.input_preference == InputPreference::CharacterInput
                    {
                        return;
                    }
                    let escape = event.keystroke.key == "escape";
                    let owned = focus.contains_focused(window, cx);
                    if !owned && !escape {
                        return;
                    }
                    let _ = weak.update(cx, |canvas, cx| {
                        if owned
                            && let Some(intercept) = canvas.key_interceptor.clone()
                            && intercept(canvas, &event.keystroke, window, cx)
                        {
                            cx.stop_propagation();
                            return;
                        }
                        if !escape {
                            return;
                        }
                        if !canvas.is_text_editing()
                            && (focus.is_focused(window) || !owned)
                            && canvas.cancel_external_drag(window, cx)
                        {
                            // The pane that started a native drag can still hold keyboard focus.
                            cx.stop_propagation();
                        }
                    });
                }));
        }
        self.sync_document(cx);
        self.publish_pending_events(cx);
        self.sync_reduce_motion(cx);
        self.reconcile_viewport_settle(cx);
        self.ensure_tick_scheduled(window, cx);

        let tab_stop =
            self.profile().bindings.tab_navigation != jellyflow::TabNavigationPolicy::Host;
        self.focus_handle = self.focus_handle.clone().tab_index(0).tab_stop(tab_stop);
        let viewport = FlowCanvasViewport {
            formatter: self.a11y_formatter.clone(),
            editor_scope: self.editor_scope.clone(),
            minimap_focus: self.minimap_focus_handle.clone(),
            document_generation: self.document_generation,
            canvas: cx.entity().downgrade(),
            text_selection_host: self.text_selection_host.clone(),
            source: self.source.clone(),
            engine: self.engine.clone(),
            appearance: self.appearance.clone(),
            debug_overlay: self.debug_overlay,
            renderer: self.renderer.clone(),
            node_adornment_renderer: self.node_adornment_renderer.clone(),
            layer_painter: self.layer_painter.clone(),
            edge_label_renderer: self.edge_label_renderer.clone(),
            selection_overlay_renderer: self.selection_overlay_renderer.clone(),
            node_hover_chrome_renderer: self.node_hover_chrome_renderer.clone(),
            edge_hover_action_renderer: self.edge_hover_action_renderer.clone(),
            drop_preview_renderer: self.drop_preview_renderer.clone(),
            edge_style_resolver: self.edge_style_resolver.clone(),
            hull_style_resolver: self.hull_style_resolver.clone(),
            minimap_style_resolver: self.minimap_style_resolver.clone(),
            minimap_overlay_painter: self.minimap_overlay_painter.clone(),
            viewport_bounds: self.viewport_bounds.clone(),
            buffers: self.buffers.clone(),
            frame_stats: self.frame_stats.clone(),
            pick_source: self.pick_source.clone(),
            edge_anim_phase: self.edge_anim_phase.clone(),
            press_over_child: self.press_over_child.clone(),
            viewport_settle_pending: self.engine().wake_demand().settle.is_some(),
            has_native_external_drag: self.drag_host.native(),
        };
        let root = bind_copy_action(
            div().id(self.id.clone()),
            cx.listener(Self::handle_copy_action),
        );
        let owns_keys = self.focus_handle.is_focused(window)
            && !self.is_text_editing()
            && self.tool_mode() != jellyflow::ToolMode::Passthrough;
        let root = root.when(owns_keys, |root| {
            root.key_context(if tab_stop {
                "JellyflowCopy JellyflowTab"
            } else {
                "JellyflowCopy"
            })
        });
        div()
            .size_full()
            // Selection layers paint before the input region so canvas-owned presses can
            // suppress the layer during bubble dispatch.
            .children(self.text_selection_host.standalone_layer(window))
            .child(
                root.relative()
                    .size_full()
                    .overflow_hidden()
                    .when(window.is_a11y_active(), |el| {
                        el.role(Role::Group).aria_label(self.accessible_summary())
                    })
                    .track_focus(&self.focus_handle)
                    .cursor(self.cursor_style())
                    .capture_any_mouse_down(cx.listener(Self::capture_mouse_down))
                    .on_any_mouse_down(cx.listener(Self::handle_mouse_down))
                    .on_hover(cx.listener(Self::handle_hover))
                    .on_mouse_move(cx.listener(Self::handle_mouse_move))
                    .on_key_down(cx.listener(Self::handle_key_down))
                    .on_key_up(cx.listener(Self::handle_key_up))
                    .on_modifiers_changed(cx.listener(Self::handle_modifiers_changed))
                    .on_drag_move(cx.listener(Self::handle_external_drag_move))
                    .on_drop(cx.listener(Self::handle_external_drop))
                    .child(contain_selection(viewport)),
            )
    }
}

struct FlowCanvasViewport<S: GraphCommandTarget + 'static> {
    canvas: WeakEntity<FlowCanvas<S>>,
    text_selection_host: Rc<dyn crate::TextSelectionHost>,
    source: Entity<S>,
    engine: Rc<RefCell<CanvasEngine>>,
    appearance: Rc<CanvasAppearance>,
    debug_overlay: jellyflow::DebugOverlayOptions,
    renderer: NodeRenderer<S>,
    node_adornment_renderer: Option<crate::NodeAdornmentRenderer<S>>,
    layer_painter: Option<CanvasLayerPainter<S>>,
    edge_label_renderer: Option<EdgeLabelRenderer<S>>,
    selection_overlay_renderer: Option<SelectionOverlayRenderer<S>>,
    node_hover_chrome_renderer: Option<NodeHoverChromeRenderer<S>>,
    edge_hover_action_renderer: Option<EdgeHoverActionRenderer<S>>,
    drop_preview_renderer: Option<DropPreviewRenderer<S>>,
    edge_style_resolver: Option<EdgeStyleResolver<S>>,
    hull_style_resolver: Option<crate::ContainerHullStyleResolver<S>>,
    minimap_style_resolver: Option<MiniMapStyleResolver<S>>,
    minimap_overlay_painter: Option<Rc<MiniMapOverlayPainter<S>>>,
    viewport_bounds: Rc<Cell<Bounds<Pixels>>>,
    buffers: Rc<RefCell<FrameBuffers>>,
    frame_stats: Rc<Cell<jellyflow::FrameStats>>,
    pick_source: Rc<RefCell<super::picking::PickSource>>,
    formatter: Option<Rc<dyn jellyflow::CanvasA11yFormatter>>,
    editor_scope: FocusHandle,
    minimap_focus: FocusHandle,
    document_generation: u64,
    edge_anim_phase: Rc<Cell<f32>>,
    press_over_child: Rc<Cell<bool>>,
    viewport_settle_pending: bool,
    has_native_external_drag: bool,
}

#[derive(Default)]
pub(super) struct FrameBuffers {
    mount: jellyflow::MountPlan,
    pub(super) frame: FramePlan,
    hits: FrameHits,
    chrome_hints: FrameHits,
    measurements: Vec<NodeMeasurement>,
    pub(super) labels: jellyflow::paint::EdgeLabelPass,
    label_scratch: jellyflow::paint::EdgeLabelPassScratch,
    minimap: jellyflow::MiniMapScene,
    strokes: crate::shared::paint::StrokeBuffers,
    edge_ink: EdgeInkPlan<Hsla>,
    overlays: jellyflow::paint::InteractionOverlayScene,
    pub(super) drop_scene: jellyflow::paint::DropPreviewScene,
    indicators: crate::shared::paint::IndicatorBuffers,
    placement: jellyflow::PlacementScratch,
    pub(super) memory: jellyflow::OverlayPlacementMemory,
    pending: jellyflow::OverlayPlacementMemory,
    selection_nodes: Vec<NodeId>,
}

#[derive(Default)]
struct ViewportPrepaintState {
    backdrop: Vec<AnyElement>,
    foreground: Vec<AnyElement>,
    backdrop_adornments: Vec<AnyElement>,
    foreground_adornments: Vec<AnyElement>,
    attach_label_rect: Option<ViewRect>,
    buffers: FrameBuffers,
    labels: Vec<(ContentMask<Pixels>, AnyElement)>,
    drop_preview: Option<AnyElement>,
    show_default_drop_preview: bool,
    chrome: Vec<(ChromeOwner, AnyElement)>,
    frame: Option<Rc<FramePlan>>,
    hits: Option<Rc<RefCell<FrameHits>>>,
    camera_hitbox: Option<Hitbox>,
    input_regions: InputRegions,
}

#[derive(Clone, Copy)]
enum ChromeOwner {
    Selection,
    NodeHover(NodeId),
    EdgeHover(jellyflow::EdgeId),
    Landmark,
}
impl ChromeOwner {
    fn should_paint(self, accepted: bool, frame: &FramePlan) -> bool {
        match self {
            Self::Landmark => true,
            Self::Selection => accepted && frame.selection_screen_bounds.is_some(),
            Self::NodeHover(id) => {
                accepted
                    && frame
                        .hovered_node_rect
                        .is_some_and(|(owner, _)| owner == id)
            }
            Self::EdgeHover(id) => {
                accepted
                    && frame
                        .hovered_edge_midpoint
                        .is_some_and(|(owner, _)| owner == id)
            }
        }
    }
}
struct ChromePrepaintContext {
    mask: ContentMask<Pixels>,
    safe: ViewRect,
}

impl<S: GraphCommandTarget + 'static> Element for FlowCanvasViewport<S> {
    type RequestLayoutState = ();
    type PrepaintState = ViewportPrepaintState;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.0).into();
        style.size.height = relative(1.0).into();
        (window.request_layout(style, None, cx), ())
    }

    fn prepaint(
        &mut self,
        _global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> ViewportPrepaintState {
        let previous_size = self.viewport_bounds.replace(bounds).size;
        let previous_size =
            ViewSize::new(previous_size.width.as_f32(), previous_size.height.as_f32());
        let size = ViewSize::new(bounds.size.width.as_f32(), bounds.size.height.as_f32());
        sync_minimap_override(&mut self.engine.borrow_mut(), size);
        if !size.is_positive_finite() {
            self.frame_stats.set(jellyflow::FrameStats::default());
            let mut source = self.pick_source.borrow_mut();
            source.mounted.clear();
            source.titles.clear();
            source.frame_rev = None;
            return ViewportPrepaintState::default();
        }
        if previous_size != size {
            self.engine.borrow_mut().set_viewport_size(size);
            let _ = self.canvas.update(cx, |canvas, cx| {
                if !previous_size.is_positive_finite() {
                    canvas.last_announced_viewport_size = size;
                }
                canvas.publish_pending_events(cx);
                canvas.reconcile_viewport_settle(cx);
                self.viewport_settle_pending = canvas.engine().wake_demand().settle.is_some();
            });
        }
        let camera_hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        let input_regions = InputRegions::default();
        let mask = ContentMask { bounds };
        let mut buffers = self.buffers.take();
        let (mut mount, selected_count, editing_node, port_compat) = {
            let mut engine = self.engine.borrow_mut();
            let source = self.source.read(cx);
            let mut mount = std::mem::take(&mut buffers.mount);
            engine.sync_drop_preview_style(&self.appearance.drop_preview);
            engine.begin_frame_into(source, size, &mut mount);
            let mut port_compat = FxHashMap::default();
            if mount.presentation.connection_preview.is_some() {
                let mut check = |id| {
                    if let Some(valid) = engine.port_compatibility(source, id) {
                        port_compat.insert(id, valid);
                    }
                };
                let nodes = mount.backdrop_nodes.iter().chain(&mount.foreground_nodes);
                if source.index_capabilities().node_ports {
                    for node in nodes {
                        source.for_each_node_port(node.id, &mut |port| check(port.id));
                    }
                } else {
                    let mounted: rustc_hash::FxHashSet<_> = nodes.map(|item| item.id).collect();
                    source.for_each_port(&mut |port| {
                        if mounted.contains(&port.node) {
                            check(port.id);
                        }
                    });
                }
            }
            (
                mount,
                engine.view().selection().nodes.len(),
                engine.editing_node(),
                Rc::new(port_compat),
            )
        };
        let viewport = mount.viewport;
        let zoom = viewport.zoom;
        let presentation = &mount.presentation;
        let measurements = &mut buffers.measurements;
        measurements.clear();
        let mut titles = FxHashMap::default();
        let mut semantics = Vec::new();
        let mut editor_rect = None;
        buffers.chrome_hints.clear();
        let mut prepaint_node = |item: NodeLayoutItem| {
            let recorder = PortRecorder::new();
            let mut context = NodeRenderContext::new(
                item,
                NodeRenderInputs {
                    viewport,
                    presentation,
                    selected_count,
                    viewport_settle_pending: self.viewport_settle_pending,
                    port_compat: port_compat.clone(),
                    port_recorder: recorder.clone(),
                    selection_highlight: Hsla {
                        a: 0.28,
                        ..self.appearance.theme.edges.selected
                    },
                    press_over_child: self.press_over_child.clone(),
                    input_regions: input_regions.clone(),
                    editing_node,
                },
            );
            let content = (self.renderer)(&self.source, &mut context, window, cx);
            if let Some(rect) = context.editor_rect {
                editor_rect = Some(rect);
            }
            let mut card = div().id(node_element_id(item.id));
            if editing_node == Some(item.id) && item.layer != NodeLayer::MeasureOnly {
                card = card.track_focus(&self.editor_scope);
            }
            if item.layer != NodeLayer::MeasureOnly {
                let hint = context.chrome_hint.get();
                if hint.corner_radius.is_some() {
                    buffers.chrome_hints.set_node_chrome_hint(item.id, hint);
                }
                let title = context.accessible_label.filter(|s| !s.trim().is_empty());
                if window.is_a11y_active() {
                    card = card.role(Role::Group).aria_label(super::format_label(
                        self.formatter.as_deref(),
                        jellyflow::CanvasA11yElement::Node {
                            item: &item,
                            title: title.as_deref(),
                            kind_label: None,
                        },
                    ));
                }
                titles.insert(item.id, super::CardTitle { title, item });
            }
            let locked =
                self.appearance.lock_simplified_lod_size && item.lod != jellyflow::NodeLod::Full;
            let mut wrapper = if locked {
                card.w(px(item.screen_size.width))
                    .h(px(item.screen_size.height))
                    .overflow_hidden()
            } else {
                apply_node_sizing_for_layout(card, item, zoom)
            }
            .child(content)
            .into_any_element();
            let measured = wrapper.layout_as_root(node_available_space(item, zoom), window, cx);
            let measured = CanvasSize::new(
                measured.width.as_f32() / zoom,
                measured.height.as_f32() / zoom,
            );
            let canonical = item.accepts_canonical_measurement() && measured.is_positive_finite();
            let resolved = item.sizing.resolve(Some(measured), item.known_size);
            let top_left = item
                .resolve_screen_rect_for_measured_size(ViewSize::new(
                    resolved.width * zoom,
                    resolved.height * zoom,
                ))
                .origin;
            let origin = point(
                bounds.origin.x + px(top_left.x),
                bounds.origin.y + px(top_left.y),
            );
            window.with_content_mask(Some(mask), |window| wrapper.prepaint_at(origin, window, cx));
            let recorded = recorder.take();
            if window.is_a11y_active() && item.layer != NodeLayer::MeasureOnly {
                let source = self.source.read(cx);
                for &(port, side, bounds) in &recorded {
                    if bounds.intersects(&mask.bounds)
                        && bounds.size.width > px(0.)
                        && bounds.size.height > px(0.)
                    {
                        let facts = source.port(port);
                        let enabled = item.lod != jellyflow::NodeLod::Overview
                            && !source.policy().is_read_only()
                            && matches!(
                                self.engine.borrow().tool_mode(),
                                jellyflow::ToolMode::Select | jellyflow::ToolMode::Connect
                            )
                            && facts.as_ref().is_some_and(|p| p.node == item.id);
                        let label = super::format_label(
                            self.formatter.as_deref(),
                            jellyflow::CanvasA11yElement::Port {
                                port,
                                side: Some(side),
                                enabled,
                                label: facts.as_ref().map(|p| p.key.as_ref()),
                            },
                        );
                        semantics.push((format!("port-{port:?}"), bounds, label, None));
                    }
                }
            }
            let ports = if canonical && !context.skip_ports {
                let ports: Vec<_> = recorded
                    .into_iter()
                    .filter_map(|(id, side, bounds)| measure_port(id, side, bounds, origin, zoom))
                    .collect();
                if ports.is_empty() {
                    PortMeasurement::Empty
                } else {
                    PortMeasurement::Measured(ports)
                }
            } else {
                PortMeasurement::Unreported
            };
            if measured.is_positive_finite() {
                measurements.push(NodeMeasurement::new(item.id, measured, ports));
            }
            wrapper
        };
        let backdrop = mount
            .backdrop_nodes
            .iter()
            .copied()
            .map(&mut prepaint_node)
            .collect();
        let foreground = mount
            .foreground_nodes
            .iter()
            .copied()
            .map(&mut prepaint_node)
            .collect();
        for &item in &mount.measure_only_nodes {
            prepaint_node(item);
        }

        let mut frame = std::mem::take(&mut buffers.frame);
        let status = self.engine.borrow_mut().finish_frame_measurements_into(
            self.source.read(cx),
            &mut mount,
            measurements,
            &mut frame,
        );
        buffers.mount = mount;
        if status != jellyflow::FinishFrameStatus::Accepted {
            buffers.frame = frame;
            self.buffers.replace(buffers);
            window.refresh();
            return ViewportPrepaintState::default();
        }
        self.frame_stats.set(frame.stats());
        self.pick_source.borrow_mut().titles = titles;
        self.pick_source.borrow_mut().refresh(
            self.source.read(cx),
            frame
                .backdrop_nodes
                .iter()
                .chain(&frame.foreground_nodes)
                .map(|item| item.id),
        );
        let mut state = ViewportPrepaintState {
            backdrop,
            foreground,
            camera_hitbox: Some(camera_hitbox),
            input_regions,
            buffers,
            ..Default::default()
        };
        let mut hits = std::mem::take(&mut state.buffers.hits);
        hits.clear();
        if let Some(rect) = editor_rect {
            hits.push_editor_rect(rect);
        }
        self.prepaint_adornments(&frame, mask, &mut state, &mut hits, window, cx);
        self.prepaint_labels(&frame, mask, &mut state, &mut hits, window, cx);
        (state.drop_preview, state.show_default_drop_preview) =
            self.prepaint_drop_preview(&frame, mask, state.attach_label_rect, window, cx);
        self.resolve_edge_ink(&frame, cx, &mut state.buffers.edge_ink);
        if (self.selection_overlay_renderer.is_some() && frame.selection_screen_bounds.is_some())
            || (self.node_hover_chrome_renderer.is_some() && frame.hovered_node_rect.is_some())
            || (self.edge_hover_action_renderer.is_some() && frame.hovered_edge_midpoint.is_some())
        {
            let clearance = state.buffers.edge_ink.corridor_half_width_px();
            state
                .buffers
                .placement
                .set_clearances(clearance, self.appearance.chrome.bend_handle_radius);
        }
        state.chrome =
            self.prepaint_screen_chrome(&frame, mask, &mut hits, &mut state.buffers, window, cx);
        let chrome = self.appearance.chrome;
        jellyflow::paint::build_interaction_overlay_primitives(
            &frame,
            &chrome,
            &mut state.buffers.overlays,
        );
        let mut options = jellyflow::paint::DropPreviewFrameInputs::gpui_defaults();
        options.chrome = chrome;
        options.attach_label_rect = state.attach_label_rect;
        if let Some(preview) = frame.presentation.drop_preview
            && matches!(preview.intent, DropIntent::DetachBranch { .. })
        {
            let scale = self.appearance.resolved_ui_scale(window);
            options.detach_pill_size =
                measure_detach_pill(self.appearance.drop_preview_labels.detach, scale, window);
        }
        jellyflow::paint::build_drop_preview_primitives(
            &frame,
            &self.appearance.drop_preview,
            &options,
            &mut state.buffers.drop_scene,
        );
        let safe = self.engine.borrow().safe_viewport_rect(frame.viewport_size);
        let clip = local_rect(
            bounds.origin,
            window.content_mask().bounds.intersect(&bounds),
        );
        let safe = safe.intersect(clip).unwrap_or_default();
        state.buffers.indicators.prepare(
            &frame,
            safe,
            |item| crate::shared::paint::measure_indicator(item, &frame, &self.appearance, window),
            &mut hits,
            state.buffers.pending.placed(),
        );
        if window.is_a11y_active() {
            let plan = &frame.edge_plan;
            let marker = |p| {
                frame.viewport.screen_point_for_canvas(p).map(|p| {
                    let center = view_to_window(bounds.origin, p);
                    Bounds::new(
                        point(center.x - px(6.), center.y - px(6.)),
                        crate::backend::size(px(12.), px(12.)),
                    )
                })
            };
            {
                let cards = self.pick_source.borrow();
                let title = |id| cards.titles.get(&id).and_then(|card| card.title.as_deref());
                let engine = self.engine.borrow();
                for edge in plan.resting_edges.iter().chain(&plan.elevated_edges) {
                    if let Some(path) = plan.path(edge, engine.view())
                        && let Some(rect) = marker(path.label.point)
                    {
                        let label = super::format_label(
                            self.formatter.as_deref(),
                            jellyflow::CanvasA11yElement::Connection {
                                structural: edge.is_derived_structural(),
                                source: edge.source,
                                target: edge.target,
                                source_title: title(edge.source),
                                target_title: title(edge.target),
                                selected: edge.selected,
                            },
                        );
                        semantics.push((
                            format!("connection-{:?}", edge.view_edge),
                            rect,
                            label,
                            None,
                        ));
                    }
                }
            }
            for item in &plan.summary_brackets {
                if let Some(path) = plan.bracket_path(item)
                    && let Some(rect) = marker(path.label.point)
                {
                    let label = super::format_label(
                        self.formatter.as_deref(),
                        jellyflow::CanvasA11yElement::SummaryBracket(item),
                    );
                    semantics.push((
                        format!("summary-{:?}", item.summary_node),
                        rect,
                        label,
                        None,
                    ));
                }
            }
            for item in &state.buffers.indicators.items {
                if hits.indicator_rect(item).is_some() {
                    let rect =
                        crate::shared::paint::view_rect_to_window(bounds.origin, item.screen_rect);
                    let label = super::format_label(
                        self.formatter.as_deref(),
                        jellyflow::CanvasA11yElement::OffscreenIndicator(item),
                    );
                    semantics.push((
                        format!("indicator-{:?}", item.representative),
                        rect,
                        label,
                        Some(*item),
                    ));
                }
            }
            // These landmarks have no pointer listeners. The painted canvas retains hit testing.
            for (id, rect, label, indicator) in semantics {
                let mut landmark = div()
                    .id(SharedString::from(id))
                    .aria_label(label)
                    .w(rect.size.width)
                    .h(rect.size.height);
                if let Some(item) = indicator {
                    let weak = self.canvas.clone();
                    let generation = self.document_generation;
                    landmark = landmark.role(Role::Button).on_a11y_action(
                        AccessibleAction::Click,
                        move |_, window, cx| {
                            let _ = weak.update(cx, |canvas, cx| {
                                canvas.sync_document(cx);
                                if generation == canvas.document_generation {
                                    canvas.activate_indicator(item, window, cx);
                                }
                            });
                        },
                    );
                } else {
                    landmark = landmark.role(Role::Group);
                }
                let mut landmark = landmark.into_any_element();
                landmark.layout_as_root(rect.size.map(AvailableSpace::Definite), window, cx);
                window.with_content_mask(Some(mask), |window| {
                    landmark.prepaint_at(rect.origin, window, cx)
                });
                state.chrome.push((ChromeOwner::Landmark, landmark));
            }
        }
        let panel = self.engine.borrow().minimap_panel_rect();
        if frame.minimap_projection.is_some()
            && let Some(rect) = panel
        {
            let panel = crate::shared::paint::view_rect_to_window(bounds.origin, rect);
            let label = super::format_label(
                self.formatter.as_deref(),
                jellyflow::CanvasA11yElement::MiniMap {
                    visible_nodes: self.frame_stats.get().visible_nodes,
                    total_nodes: self.frame_stats.get().total_nodes,
                    zoom: frame.viewport.zoom,
                },
            );
            let mut landmark = div()
                .id("minimap-landmark")
                .role(Role::Group)
                .aria_label(label)
                .track_focus(&self.minimap_focus)
                // Leave pointer focus and capture to the canvas input handler.
                .capture_any_mouse_down(|_, window, _| window.prevent_default())
                .w(panel.size.width)
                .h(panel.size.height)
                .into_any_element();
            landmark.layout_as_root(panel.size.map(AvailableSpace::Definite), window, cx);
            window.with_content_mask(Some(mask), |window| {
                landmark.prepaint_at(panel.origin, window, cx)
            });
            state.chrome.push((ChromeOwner::Landmark, landmark));
        }
        // Native paint layers can still register host parts before publication.
        if self.layer_painter.is_some() {
            state.hits = Some(Rc::new(RefCell::new(hits)));
        } else {
            state.buffers.hits = hits;
        }
        if frame.geometry_measured || !frame.measurement_delta.is_empty() {
            let weak = self.canvas.clone();
            let document = self.source.read(cx).document_key();
            let generation = self.document_generation;
            let measured = frame.geometry_measured;
            let delta = frame.measurement_delta.clone();
            let publish = move |cx: &mut App| {
                let _ = weak.update(cx, |canvas, cx| {
                    if canvas.document_generation != generation
                        || canvas.source.read(cx).document_key() != document
                        || canvas.last_document != Some(document)
                    {
                        return;
                    }
                    if measured {
                        cx.emit(FlowCanvasEvent::GeometryMeasured);
                    }
                    cx.emit(FlowCanvasEvent::MeasurementDelta(delta));
                    cx.notify();
                });
            };
            if window.is_visible() {
                window.on_next_frame(move |_, cx| publish(cx));
            } else {
                // Measurements are document notifications and must survive a suspended frame pump.
                cx.defer(publish);
            }
        }
        state.frame = Some(Rc::new(frame));
        state
    }

    fn paint(
        &mut self,
        _global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut (),
        state: &mut ViewportPrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(frame) = &mut state.frame else {
            return;
        };
        if let Some(hitbox) = &state.camera_hitbox {
            self.install_camera_listeners(window, hitbox.clone(), &state.input_regions);
        }
        let edge_ink = &state.buffers.edge_ink;
        let visible_canvas = self.layer_painter.as_ref().and_then(|_| {
            ViewRect::new(ViewPoint::default(), frame.viewport_size).to_canvas_rect(frame.viewport)
        });
        let paint_layer = |frame: &Rc<FramePlan>, layer, window: &mut Window, cx: &mut App| {
            if let (Some(paint), Some(hits)) = (&self.layer_painter, &state.hits) {
                let context = CanvasPaintContext {
                    frame: frame.clone(),
                    hits: hits.clone(),
                    min_hit_size: self.appearance.min_hit_sizes.host_part,
                    hit_clip: local_rect(
                        bounds.origin,
                        window.content_mask().bounds.intersect(&bounds),
                    ),
                    layer,
                    bounds,
                    viewport: frame.viewport,
                    viewport_size: frame.viewport_size,
                    lod: frame.lod,
                    visible_canvas,
                };
                paint(&self.source, &context, window, cx);
            }
        };
        let animated = window.with_content_mask(Some(ContentMask { bounds }), |window| {
            paint_background_and_grid(bounds, frame.viewport, &self.appearance, window);
            paint_layer(frame, CanvasPaintLayer::BehindBackdrop, window, cx);
            if self.appearance.hull_style.is_some() || self.hull_style_resolver.is_some() {
                for item in frame.backdrop_nodes.iter().chain(&frame.foreground_nodes) {
                    if let Some(hull) = frame.container_hull(item.id)
                        && let Some(style) = jellyflow::resolve_container_hull(
                            self.appearance.hull_style.as_ref(),
                            self.hull_style_resolver
                                .as_ref()
                                .map_or(crate::ContainerHullOverride::Inherit, |resolve| {
                                    resolve(&self.source, item.id, cx)
                                }),
                        )
                    {
                        crate::shared::paint::paint_hull(
                            bounds,
                            frame.viewport,
                            hull,
                            style,
                            window,
                        );
                    }
                }
            }
            for el in &mut state.backdrop {
                el.paint(window, cx);
            }
            paint_backdrop_dim(
                bounds,
                &state.buffers.overlays,
                &state.buffers.chrome_hints,
                &self.appearance,
                window,
            );
            paint_layer(frame, CanvasPaintLayer::AboveBackdrop, window, cx);
            for el in &mut state.backdrop_adornments {
                el.paint(window, cx);
            }
            paint_exiting_edges(bounds, frame, edge_ink, &mut state.buffers.strokes, window);
            paint_exiting_nodes(bounds, frame, &self.appearance.theme, window);
            let edges_animated = paint_edges(
                EdgePaintContext {
                    bounds,
                    view: self.engine.borrow().view(),
                    crossing_policy: self.engine.borrow().profile().scene.edge_crossings,
                    frame,
                    ink: edge_ink,
                    label_rects: &state.buffers.label_scratch,
                    scratch: &mut state.buffers.strokes,
                },
                window,
            );
            for el in state
                .foreground
                .iter_mut()
                .chain(&mut state.foreground_adornments)
            {
                el.paint(window, cx);
            }
            for (mask, element) in &mut state.labels {
                window.with_content_mask(Some(*mask), |window| element.paint(window, cx));
            }
            paint_layer(frame, CanvasPaintLayer::AboveForeground, window, cx);
            if let Some(hits) = &state.hits {
                state.buffers.hits = hits.take();
            }
            let accepted = self.publish_hits(Rc::make_mut(frame), &mut state.buffers.hits);
            if accepted {
                state.buffers.memory = state.buffers.pending.published(frame);
            } else {
                window.request_animation_frame();
            }
            let preview_animated = paint_overlays(
                OverlayPaintContext {
                    bounds,
                    frame,
                    appearance: &self.appearance,
                    preview_ink: edge_ink.connection_preview(),
                    show_drop_preview: state.show_default_drop_preview,
                    hints: &state.buffers.chrome_hints,
                    scene: &state.buffers.overlays,
                    drop_scene: &state.buffers.drop_scene,
                    strokes: &mut state.buffers.strokes,
                },
                window,
                cx,
            );
            if let Some(overlay) = &mut state.drop_preview {
                overlay.paint(window, cx);
            }
            for (owner, el) in &mut state.chrome {
                if owner.should_paint(accepted, frame) {
                    el.paint(window, cx);
                }
            }
            if let Some(projection) = frame.minimap_projection {
                let engine = self.engine.borrow();
                let frozen = engine.is_minimap_dragging();
                let mut options =
                    jellyflow::MiniMapOptions::with_edges(self.appearance.minimap_show_edges)
                        .with_safe_insets(engine.profile().camera.safe_insets);
                options.max_edges = self.appearance.minimap_max_edges;
                jellyflow::build_minimap_scene_into(
                    self.source.read(cx),
                    engine.view(),
                    &frame.presentation,
                    frame.viewport_size,
                    projection,
                    options,
                    &mut state.buffers.minimap,
                );
                drop(engine);
                let context = MiniMapPaintContext::new(projection, bounds.origin, frozen);
                let paint_scene = |scene: &jellyflow::MiniMapScene, window: &mut Window| {
                    paint_minimap(
                        bounds,
                        scene,
                        &context,
                        &self.appearance,
                        |node| {
                            let Some(resolve) = &self.minimap_style_resolver else {
                                return MiniMapNodeStyle::default();
                            };
                            resolve(&self.source, node, cx)
                        },
                        |context, window| {
                            if let Some(paint) = &self.minimap_overlay_painter {
                                paint(self.source.read(cx), context, window);
                            }
                        },
                        window,
                    )
                };
                paint_scene(&state.buffers.minimap, window);
            }
            if accepted && !frame.offscreen_indicators().is_empty() {
                paint_indicators(
                    bounds.origin,
                    frame,
                    &state.buffers.indicators,
                    &self.appearance,
                    window,
                    cx,
                );
            }
            edges_animated || preview_animated
        });
        if let jellyflow::DebugOverlayOptions::Active(layers) = self.debug_overlay {
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                paint_debug(
                    DebugPaint {
                        scale: self.appearance.resolved_ui_scale(window),
                        layers,
                        origin: bounds.origin,
                        engine: &self.engine.borrow(),
                        frame,
                        labels: &state.buffers.label_scratch,
                        source: &*self.pick_source.borrow(),
                    },
                    window,
                    cx,
                );
            });
        }
        // Phase B can start a handle fade or enqueue an exit snapshot.
        self.engine
            .borrow_mut()
            .set_animated_edges_visible(animated);
        let _ = self.canvas.update(cx, |canvas, cx| {
            canvas.publish_pending_events(cx);
            canvas.ensure_tick_scheduled(window, cx);
        });
        if let Some(frame) = state.frame.take().and_then(Rc::into_inner) {
            state.buffers.frame = frame;
        }
        self.buffers.replace(std::mem::take(&mut state.buffers));
        if let Some(hitbox) = &state.camera_hitbox {
            self.text_selection_host
                .paint_with_hitbox(bounds, hitbox, window);
        }
        self.install_capture_listeners(window, cx);
    }
}

impl<S: GraphCommandTarget + 'static> FlowCanvasViewport<S> {
    fn publish_hits(&self, frame: &mut FramePlan, hits: &mut FrameHits) -> bool {
        if self
            .engine
            .borrow_mut()
            .publish_frame_hits_reusing(frame, hits)
            == jellyflow::PublishHitsOutcome::Published
        {
            self.pick_source.borrow_mut().frame_rev = Some(frame.frame_rev);
            true
        } else {
            false
        }
    }

    fn prepaint_adornments(
        &self,
        frame: &FramePlan,
        mask: ContentMask<Pixels>,
        state: &mut ViewportPrepaintState,
        hits: &mut FrameHits,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(render) = &self.node_adornment_renderer else {
            return;
        };
        let clip = local_rect(
            mask.bounds.origin,
            window.content_mask().bounds.intersect(&mask.bounds),
        );
        for &item in frame.backdrop_nodes.iter().chain(&frame.foreground_nodes) {
            let context = crate::NodeAdornmentContext {
                hovered_slot: frame.hovered_adornment_slot(item.id),
                item,
                viewport: frame.viewport,
                zoom: frame.viewport.zoom,
                hull_top_left: frame.container_hull(item.id).and_then(|hull| {
                    frame
                        .viewport
                        .screen_point_for_canvas(hull.top_left_anchor())
                }),
                hull_top_right: frame.container_hull(item.id).and_then(|hull| {
                    frame
                        .viewport
                        .screen_point_for_canvas(hull.top_right_anchor())
                }),
            };
            for mut adornment in render(&self.source, &context, window, cx) {
                let layer = match adornment.layer {
                    NodeLayer::Backdrop => &mut state.backdrop_adornments,
                    NodeLayer::Foreground => &mut state.foreground_adornments,
                    NodeLayer::MeasureOnly => continue,
                };
                let measured = adornment.element.layout_as_root(
                    size(AvailableSpace::MaxContent, AvailableSpace::MaxContent),
                    window,
                    cx,
                );
                let size = ViewSize::new(measured.width.as_f32(), measured.height.as_f32());
                let top_left = adornment
                    .placement
                    .resolve_top_left(item.screen_rect(), size);
                let rect = ViewRect::new(top_left, size);
                if !rect.is_positive_finite() {
                    continue;
                }
                let origin = view_to_window(mask.bounds.origin, top_left);
                window.with_content_mask(Some(mask), |window| {
                    adornment.element.prepaint_at(origin, window, cx)
                });
                if adornment.interactive && adornment.layer == NodeLayer::Foreground {
                    let (visual, hit) =
                        clip_hit_rect(rect, clip, self.appearance.min_hit_sizes.adornment);
                    hits.push_adornment_rects(item.id, adornment.slot, visual, hit, adornment.role);
                } else if let Some(visual) = rect.intersect(clip) {
                    hits.push_passive_adornment(visual, adornment.role);
                }
                layer.push(adornment.element);
            }
        }
    }

    fn prepaint_labels(
        &self,
        frame: &FramePlan,
        mask: ContentMask<Pixels>,
        state: &mut ViewportPrepaintState,
        hits: &mut FrameHits,
        window: &mut Window,
        cx: &mut App,
    ) {
        let zoom = frame.viewport.zoom;
        let pass = &mut state.buffers.labels;
        let scratch = &mut state.buffers.label_scratch;
        let (attach_target, candidates) = pass.prepare_candidates_with_attach(
            frame,
            self.source.read(cx),
            &self.appearance.chrome,
            scratch,
        );
        if self.edge_label_renderer.is_none() && !self.appearance.default_edge_labels {
            // Publish suppressed slots to discard the previous frame's label hits.
            pass.finalize(scratch, hits);
            return;
        }
        let mut measured_labels = Vec::with_capacity(frame.edge_labels().len());
        for (index, (item, candidate)) in frame
            .edge_labels()
            .iter()
            .zip(candidates.iter_mut())
            .enumerate()
        {
            let attach_target = attach_target == Some((item.edge, item.label_index));
            let label = self.source.read(cx).edge(item.edge).and_then(|edge| {
                edge.label_at(item.label_index)
                    .map(|(text, _)| text.to_owned())
            });
            let mut element = if let Some(render) = &self.edge_label_renderer {
                render(
                    &self.source,
                    &EdgeLabelRenderContext {
                        item: *item,
                        attach_target,
                        tangent: item.tangent,
                        kind: item.kind,
                        label,
                        zoom,
                    },
                    window,
                    cx,
                )
            } else if let Some(text) = label.filter(|text| !text.is_empty()) {
                render_default_edge_label(text, *item, &self.appearance, zoom, attach_target)
            } else {
                continue;
            };
            let measured = element.layout_as_root(
                size(AvailableSpace::MaxContent, AvailableSpace::MaxContent),
                window,
                cx,
            );
            candidate.size = ViewSize::new(measured.width.as_f32(), measured.height.as_f32());
            measured_labels.push((index, element));
        }
        pass.resolve_layout_with_hits(frame, hits, scratch);
        state.labels.reserve(measured_labels.len());
        let clip_rect = local_rect(
            mask.bounds.origin,
            window.content_mask().bounds.intersect(&mask.bounds),
        );
        for (index, mut element) in measured_labels {
            let Some(label_rect) = pass.rect(index) else {
                continue;
            };
            let (visual, hit) = clip_hit_rect(
                label_rect,
                clip_rect,
                self.appearance.min_hit_sizes.edge_label,
            );
            if !visual.is_positive_finite() {
                continue;
            }
            pass.report_feedback(
                index,
                jellyflow::paint::EdgeLabelFeedback::Visible { visual, hit },
            );
            let origin = view_to_window(mask.bounds.origin, label_rect.origin);
            let bounds = crate::shared::paint::view_rect_to_window(mask.bounds.origin, visual);
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                element.prepaint_at(origin, window, cx)
            });
            state.labels.push((ContentMask { bounds }, element));
        }
        pass.finalize(scratch, hits);
        state.attach_label_rect = pass.attach_label_rect;
    }

    fn prepaint_drop_preview(
        &self,
        frame: &FramePlan,
        mask: ContentMask<Pixels>,
        attach_label_rect: Option<ViewRect>,
        window: &mut Window,
        cx: &mut App,
    ) -> (Option<AnyElement>, bool) {
        let Some(render) = &self.drop_preview_renderer else {
            return (None, true);
        };
        let Some(preview) = frame.presentation.drop_preview else {
            return (None, true);
        };
        let viewport = frame.viewport;
        let project_rect = |rect: CanvasRect| rect.to_view_rect(viewport);
        let mut drag_roots: Vec<_> = frame.presentation.drag_roots.iter().copied().collect();
        drag_roots.sort_unstable();
        let mut dragging_nodes: Vec<_> =
            frame.presentation.dragging_nodes.iter().copied().collect();
        dragging_nodes.sort_unstable();
        let context = DropPreviewRenderContext {
            preview,
            viewport,
            viewport_size: frame.viewport_size,
            zoom: viewport.zoom,
            drag_roots,
            dragging_nodes,
            external_payload_id: frame.presentation.external_payload_id.clone(),
            target_screen_rect: preview.target_rect.and_then(project_rect),
            badge_screen_rect: preview.badge_rect.and_then(project_rect),
            attach_label_rect,
        };
        let Some(mut overlay) = render(&self.source, &context, window, cx) else {
            return (None, true);
        };
        overlay.element.layout_as_root(
            size(
                AvailableSpace::Definite(mask.bounds.size.width),
                AvailableSpace::Definite(mask.bounds.size.height),
            ),
            window,
            cx,
        );
        window.with_content_mask(Some(mask), |window| {
            overlay.element.prepaint_at(mask.bounds.origin, window, cx);
        });
        (Some(overlay.element), overlay.show_default_preview)
    }

    fn prepaint_chrome(
        &self,
        content: AnyElement,
        context: ChromePrepaintContext,
        placement: impl FnOnce(ViewSize) -> Option<ViewRect>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<(AnyElement, ViewRect)> {
        let ChromePrepaintContext { mask, safe } = context;
        let host = self.text_selection_host.clone();
        let bounds = mask.bounds;
        let mut element = div()
            .max_w(px(safe.size.width))
            .max_h(px(safe.size.height))
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                window.prevent_default();
                host.suppress(window, cx);
            })
            .child(content)
            .into_any_element();
        let measured = element.layout_as_root(
            size(AvailableSpace::MaxContent, AvailableSpace::MaxContent),
            window,
            cx,
        );
        let rect = placement(ViewSize::new(
            measured.width.as_f32(),
            measured.height.as_f32(),
        ))?;
        window.with_content_mask(Some(mask), |window| {
            element.prepaint_at(view_to_window(bounds.origin, rect.origin), window, cx)
        });
        Some((element, rect))
    }

    fn prepaint_screen_chrome(
        &self,
        frame: &FramePlan,
        mask: ContentMask<Pixels>,
        hits: &mut FrameHits,
        buffers: &mut FrameBuffers,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<(ChromeOwner, AnyElement)> {
        let mut elements = Vec::new();
        let document = self.source.read(cx).document_key();
        let root = self.engine.borrow().view().focus_root();
        let memory = buffers.memory.for_focus(root);
        let pending = &mut buffers.pending;
        *pending = jellyflow::OverlayPlacementMemory::in_focus(document, root);
        let scratch = &mut buffers.placement;
        if frame.presentation.has_active_gesture() {
            return elements;
        }
        let zoom = frame.viewport.zoom;
        let safe = self.engine.borrow().safe_viewport_rect(frame.viewport_size);
        let margin = self.appearance.overlay_margin_px;
        if let Some(render) = &self.selection_overlay_renderer
            && let Some(bounds) = frame.selection_screen_bounds
        {
            let mut selected_nodes = std::mem::take(&mut buffers.selection_nodes);
            selected_nodes.clear();
            selected_nodes.extend(
                self.engine
                    .borrow()
                    .view()
                    .selection()
                    .nodes
                    .iter()
                    .copied(),
            );
            let kind = jellyflow::OverlayKind::selection(&selected_nodes);
            let context = SelectionOverlayContext {
                previous_placement: memory.outcome(document, kind),
                bounds,
                selected_nodes,
                zoom,
            };
            if let Some((element, bounds)) = self.prepaint_chrome(
                render(&self.source, &context, window, cx),
                ChromePrepaintContext { mask, safe },
                |size| {
                    let outcome = frame.place_selection_overlay_avoiding(
                        safe,
                        size,
                        margin,
                        memory.previous(document, kind),
                        hits,
                        pending.placed(),
                        scratch,
                    )?;
                    pending.record(kind, outcome)
                },
                window,
                cx,
            ) {
                hits.push_overlay(OverlayId::new(2), bounds, None);
                elements.push((ChromeOwner::Selection, element));
            }
            buffers.selection_nodes = context.selected_nodes;
        }
        if let Some(render) = &self.node_hover_chrome_renderer
            && let Some((node, rect)) = frame.hovered_node_rect
            && let Some(item) = frame
                .foreground_nodes
                .iter()
                .chain(&frame.backdrop_nodes)
                .find(|item| item.id == node && item.accepts_adornments())
        {
            let kind = jellyflow::OverlayKind::NodeHover(node);
            let context = NodeHoverChromeContext {
                previous_placement: memory.outcome(document, kind),
                item: *item,
                zoom,
            };
            if let Some((element, bounds)) = self.prepaint_chrome(
                render(&self.source, &context, window, cx),
                ChromePrepaintContext { mask, safe },
                |size| {
                    let (_, _, outcome) = frame.place_node_hover_chrome_avoiding(
                        safe,
                        size,
                        margin,
                        memory.previous(document, kind),
                        hits,
                        pending.placed(),
                        scratch,
                    )?;
                    pending.record(kind, outcome)
                },
                window,
                cx,
            ) {
                hits.push_overlay(OverlayId::new(0), bounds, Some((node, rect)));
                elements.push((ChromeOwner::NodeHover(node), element));
            }
        }
        if let Some(render) = &self.edge_hover_action_renderer
            && let Some((edge, screen_pos)) = frame.hovered_edge_midpoint
        {
            let kind = jellyflow::OverlayKind::EdgeHover(edge);
            let context = EdgeHoverActionContext {
                previous_placement: memory.outcome(document, kind),
                edge,
                screen_pos,
                zoom,
            };
            if let Some((element, bounds)) = self.prepaint_chrome(
                render(&self.source, &context, window, cx),
                ChromePrepaintContext { mask, safe },
                |size| {
                    let (_, _, outcome) = frame.place_edge_hover_action_avoiding(
                        safe,
                        size,
                        memory.previous(document, kind),
                        hits,
                        pending.placed(),
                        scratch,
                    )?;
                    pending.record(kind, outcome)
                },
                window,
                cx,
            ) {
                hits.push_edge_overlay(OverlayId::new(1), bounds, edge);
                elements.push((ChromeOwner::EdgeHover(edge), element));
            }
        }
        elements
    }

    fn resolve_edge_ink(&self, frame: &FramePlan, cx: &App, styles: &mut EdgeInkPlan<Hsla>) {
        let options = jellyflow::EdgeInkPlanOptions::default()
            .with_default_width_px(self.appearance.edge_width)
            .with_emphasis_mode(self.appearance.edge_emphasis)
            .with_dimmed_edge_opacity(self.appearance.chrome.dimmed_edge_opacity)
            .with_motion(
                self.engine.borrow().is_motion_disabled(),
                f64::from(self.edge_anim_phase.get()),
            );
        styles.resolve_frame_into(
            frame,
            &self.appearance.theme.edges,
            options,
            crate::shared::paint::scale_alpha,
            |c| c.a > 0.,
            |target| {
                self.edge_style_resolver
                    .as_ref()
                    .map_or_else(Default::default, |resolve| {
                        resolve(&self.source, target, cx)
                    })
            },
        );
    }

    fn install_camera_listeners(
        &self,
        window: &mut Window,
        hitbox: Hitbox,
        regions: &InputRegions,
    ) {
        // Observe blocked regions during capture so native children can consume the bubble
        // without hiding gesture starts and ends. Elsewhere preserve native bubble priority.
        let weak = self.canvas.clone();
        let wheel = regions.wheel.clone();
        let wheel_hitbox = hitbox.clone();
        window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
            if !wheel_hitbox.bounds.contains(&event.position) {
                // Release a captured stream even when another view consumes the bubble.
                if phase.capture()
                    && matches!(event.touch_phase, TouchPhase::Ended | TouchPhase::Cancelled)
                {
                    let _ = weak.update(cx, |canvas, cx| {
                        if canvas.ends_active_scroll(event) {
                            canvas.handle_scroll(
                                event,
                                InputContext::default().with_allow_wheel(false),
                                window,
                                cx,
                            );
                        }
                    });
                }
            } else {
                let allow = wheel_hitbox.should_handle_scroll(window)
                    && !wheel
                        .borrow()
                        .iter()
                        .any(|id| id.should_handle_scroll(window));
                let _ = weak.update(cx, |canvas, cx| {
                    let context = canvas
                        .camera_context(event.position)
                        .with_allow_wheel(allow);
                    if phase.capture() == (!allow || context.over_occluder) {
                        canvas.handle_scroll(event, context, window, cx);
                    }
                });
            }
        });
        let weak = self.canvas.clone();
        let pinch = regions.pinch.clone();
        window.on_mouse_event(move |event: &PinchEvent, phase, window, cx| {
            if !hitbox.bounds.contains(&event.position) {
                if phase.capture()
                    && matches!(event.phase, TouchPhase::Ended | TouchPhase::Cancelled)
                {
                    let _ = weak.update(cx, |canvas, cx| {
                        if canvas.pinch_active {
                            canvas.handle_pinch(
                                event,
                                InputContext::default().with_allow_pinch(false),
                                window,
                                cx,
                            );
                        }
                    });
                }
            } else {
                let allow = hitbox.is_hovered(window)
                    && !pinch.borrow().iter().any(|id| id.is_hovered(window));
                let _ = weak.update(cx, |canvas, cx| {
                    let context = canvas
                        .camera_context(event.position)
                        .with_allow_pinch(allow);
                    if phase.capture() == (!allow || context.over_occluder) {
                        canvas.handle_pinch(event, context, window, cx);
                    }
                });
            }
        });
    }

    fn install_capture_listeners(&self, window: &mut Window, cx: &App) {
        // Always install the listeners so a press and release between frames still use capture.
        let weak = self.canvas.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase.capture() {
                let _ = weak.update(cx, |canvas, cx| {
                    canvas.handle_captured_move(event, window, cx)
                });
            }
        });
        let weak = self.canvas.clone();
        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
            if phase.capture() {
                let _ = weak.update(cx, |canvas, cx| canvas.handle_mouse_up(event, window, cx));
            }
        });
        let weak = self.canvas.clone();
        window.on_mouse_event(move |event: &MouseExitEvent, phase, window, cx| {
            if phase.capture() {
                let _ = weak.update(cx, |canvas, cx| canvas.handle_mouse_exit(event, window, cx));
            }
        });
        if self.has_native_external_drag && !cx.has_active_drag() && window.is_visible() {
            let weak = self.canvas.clone();
            window.on_next_frame(move |window, cx| {
                let _ = weak.update(cx, |canvas, cx| {
                    if canvas.subscribed_window == Some(window.window_handle().window_id()) {
                        canvas.finish_external_drag(window, cx);
                    }
                });
            });
        }
    }
}

impl<S: GraphCommandTarget + 'static> FlowCanvas<S> {
    pub(super) fn sync_minimap(&self) {
        sync_minimap_override(&mut self.engine.borrow_mut(), self.viewport_size());
    }
}

pub(super) fn sync_minimap_override(engine: &mut CanvasEngine, size: ViewSize) {
    let layout = engine.profile().scene.minimap;
    engine.sync_minimap_override(size, &layout);
}

fn render_default_edge_label(
    text: String,
    item: jellyflow::EdgeLabelItem,
    appearance: &CanvasAppearance,
    zoom: f32,
    attach_target: bool,
) -> AnyElement {
    let theme = &appearance.theme;
    let border = if attach_target {
        theme.drop.attach
    } else if item.selected {
        theme.edges.selected
    } else if item.hovered {
        theme.edges.hover
    } else if item.proxied {
        theme.edges.proxied
    } else {
        theme.labels.border
    };
    let scale = zoom.clamp(0.65, 1.35);
    let font_px = (appearance.chrome.edge_label_font_size * scale).max(8.0);
    let pad_x = (appearance.chrome.edge_label_padding_x * scale).max(0.);
    let pad_y = (appearance.chrome.edge_label_padding_y * scale).max(0.);

    div()
        .px(px(pad_x))
        .py(px(pad_y))
        .rounded(px(appearance.chrome.edge_label_corner_radius))
        .bg(theme.labels.background)
        .border_1()
        .border_color(border)
        .opacity(
            if jellyflow::should_dim_edge_label(
                item.selected,
                item.hovered,
                attach_target,
                item.emphasis == NodeEmphasis::Dimmed,
            ) {
                crate::shared::paint::opacity(appearance.chrome.dimmed_label_opacity)
            } else {
                1.0
            },
        )
        .text_size(px(font_px))
        .text_color(theme.labels.text)
        .whitespace_nowrap()
        .child(text)
        .into_any_element()
}

fn measure_port(
    id: jellyflow::PortId,
    side: jellyflow::HandlePosition,
    bounds: Bounds<Pixels>,
    origin: Point<Pixels>,
    zoom: f32,
) -> Option<MeasuredPort> {
    MeasuredPort::from_view_rect(
        id,
        side,
        local_rect(origin, bounds),
        ViewPoint::default(),
        zoom,
    )
}

fn node_element_id(id: NodeId) -> ElementId {
    ElementId::Uuid(id.0)
}

fn fixed_node_screen_size(item: NodeLayoutItem, zoom: f32) -> Option<Size<Pixels>> {
    if item.container_collapsed || item.zoom_measurement_frozen {
        return Some(size(
            px(item.screen_size.width),
            px(item.screen_size.height),
        ));
    }
    let explicit = item.explicit_size.filter(|_| !item.resizing)?;
    Some(size(
        px((explicit.width * zoom).max(1.0)),
        px((explicit.height * zoom).max(1.0)),
    ))
}

fn node_available_space(item: NodeLayoutItem, zoom: f32) -> Size<AvailableSpace> {
    let axis_space = |axis: AxisSize| match axis {
        AxisSize::Fixed { value } => AvailableSpace::Definite(px((value * zoom).max(1.0))),
        AxisSize::Range { .. } | AxisSize::Auto => AvailableSpace::MaxContent,
    };
    if let Some(fixed) = fixed_node_screen_size(item, zoom) {
        size(
            AvailableSpace::Definite(fixed.width),
            AvailableSpace::Definite(fixed.height),
        )
    } else {
        size(
            axis_space(item.sizing.width),
            axis_space(item.sizing.height),
        )
    }
}

fn apply_node_sizing_for_layout(
    el: Stateful<Div>,
    item: NodeLayoutItem,
    zoom: f32,
) -> Stateful<Div> {
    if let Some(fixed) = fixed_node_screen_size(item, zoom) {
        return el.w(fixed.width).h(fixed.height).when(
            item.container_collapsed || item.zoom_measurement_frozen,
            |el| el.overflow_hidden(),
        );
    }
    let el = match item.sizing.width {
        AxisSize::Fixed { value } => el.w(px((value * zoom).max(1.0))),
        AxisSize::Range { min, max } => el
            .when_some(min, |d, v| d.min_w(px((v * zoom).max(1.0))))
            .when_some(max, |d, v| d.max_w(px((v * zoom).max(1.0)))),
        AxisSize::Auto => el,
    };
    match item.sizing.height {
        AxisSize::Fixed { value } => el.h(px((value * zoom).max(1.0))),
        AxisSize::Range { min, max } => el
            .when_some(min, |d, v| d.min_h(px((v * zoom).max(1.0))))
            .when_some(max, |d, v| d.max_h(px((v * zoom).max(1.0)))),
        AxisSize::Auto => el,
    }
}

#[cfg(test)]
mod tests {
    use super::{Bounds, CanvasRect, CanvasSize, measure_port, point, px, size};
    #[test]
    fn canonical_port_preserves_subunit_width_and_rejects_empty_bounds() {
        use jellyflow::{CanvasPoint, HandlePosition, PortId};
        let origin = point(px(20.), px(10.));
        let measure = |bounds| {
            measure_port(PortId::new(), HandlePosition::Left, bounds, origin, 4.)
                .map(|port| port.rect_in_node)
        };
        let bounds = |width| Bounds::new(point(px(32.), px(18.)), size(px(width), px(2.)));
        assert_eq!(
            measure(bounds(1.)),
            Some(CanvasRect::new(
                CanvasPoint::new(3., 2.),
                CanvasSize::new(0.25, 0.5)
            ))
        );
        assert!(measure(bounds(0.)).is_none());
    }
}
