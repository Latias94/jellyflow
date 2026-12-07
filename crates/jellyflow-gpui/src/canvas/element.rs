use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Instant;

use gpui_kit::base::TextSelectionLayer;
use gpui_kit::{
    AnyElement, App, AvailableSpace, Bounds, ContentMask, Context, Element, ElementId, Entity,
    FocusHandle, GlobalElementId, Hsla, InspectorElementId, InteractiveElement as _, IntoElement,
    LayoutId, MouseButton, MouseDownEvent, MouseExitEvent, MouseMoveEvent, MouseUpEvent,
    ParentElement as _, Pixels, Point, Render, SharedString, Size, Stateful,
    StatefulInteractiveElement as _, Style, Styled as _, WeakEntity, Window, div, point,
    prelude::FluentBuilder as _, px, relative, size,
};
use jellyflow::{
    AxisSize, CanvasEngine, CanvasPoint, CanvasRect, CanvasSize, ConnectionEndpoint,
    ConnectionValidator, EdgeId, EdgeKind, EdgePaintPlan, GraphPolicy, InteractionPresentation,
    MeasuredPort, MeasurementKind, MiniMapProjection, NodeEmphasis, NodeId, NodeLayoutItem,
    PointerButton, PortId, RenderLayoutOptions, RenderLayoutPlan, ToolMode, ViewPoint, ViewRect,
    ViewSize,
};
use rustc_hash::FxHashMap;

use crate::node::{
    EdgeHoverActionContext, EdgeHoverActionRenderer, EdgeLabelRenderContext, EdgeLabelRenderer,
    EdgeStyle, EdgeStyleResolver, EdgeStyleTarget, MiniMapNodeStyle, MiniMapNodeTarget,
    MiniMapStyleResolver, NodeHoverChromeContext, NodeHoverChromeRenderer, NodeRenderContext,
    NodeRenderer, PortRecorder, SelectionOverlayContext, SelectionOverlayRenderer,
};
use crate::paint::{paint_background_and_grid, paint_edges, paint_overlays};
use crate::source::{CanvasAppearance, CanvasDataSource, MiniMapPlacement};

use super::input::{convert_cursor_hint, convert_mouse_button, resolve_cursor};
use super::{FlowCanvas, FlowCanvasEvent};

impl<S: CanvasDataSource> Render for FlowCanvas<S> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.window_subscriptions.is_empty() {
            let focus = self.focus_handle.clone();
            self.window_subscriptions
                .push(cx.on_blur(&focus, window, |this, window, cx| {
                    this.cancel_all_gestures(window, cx);
                }));
            self.window_subscriptions.push(cx.observe_window_activation(
                window,
                |this, window, cx| {
                    if !window.is_window_active() {
                        this.cancel_all_gestures(window, cx);
                    }
                },
            ));
        }

        // Refresh cursor & tick pump without invoking host `NodeRenderer` during `FlowCanvas`
        // entity lease — rendering happens inside `FlowCanvasViewport::prepaint`.
        let needs_tick = {
            let mut engine = self.engine.borrow_mut();
            engine.session.layout_animator_mut().reduce_motion = cx.reduce_motion();
            let base_cursor = engine.session.controller().cursor_hint();
            self.cursor = resolve_cursor(&engine.session, base_cursor);
            engine.session.needs_tick()
        };
        if needs_tick {
            self.ensure_tick_scheduled(window, cx);
        }

        let viewport_element = FlowCanvasViewport {
            canvas: cx.entity().downgrade(),
            source: self.source.clone(),
            engine: self.engine.clone(),
            policy_override: self.policy_override,
            appearance: self.appearance,
            render_options: self.render_options,
            renderer: self.renderer.clone(),
            edge_label_renderer: self.edge_label_renderer.clone(),
            selection_overlay_renderer: self.selection_overlay_renderer.clone(),
            node_hover_chrome_renderer: self.node_hover_chrome_renderer.clone(),
            edge_hover_action_renderer: self.edge_hover_action_renderer.clone(),
            editing_node: self.editing_node,
            edge_style_resolver: self.edge_style_resolver.clone(),
            minimap_style_resolver: self.minimap_style_resolver.clone(),
            viewport_bounds: self.viewport_bounds.clone(),
            last_layout_plan: self.last_layout_plan.clone(),
            last_presentation: self.last_presentation.clone(),
            edge_anim_scheduled: self.edge_anim_scheduled.clone(),
            edge_anim_phase: self.edge_anim_phase.clone(),
            last_edge_anim_at: self.last_edge_anim_at.clone(),
            focus_before_press: self.focus_before_press.clone(),
            captured_button: self.captured_button,
            minimap_drag: self.minimap_drag,
            has_external_drag: self.active_external_drag.is_some(),
        };

        div()
            .id(self.id.clone())
            .relative()
            .size_full()
            .overflow_hidden()
            .track_focus(&self.focus_handle)
            .cursor(convert_cursor_hint(self.cursor))
            .on_hover(cx.listener(Self::handle_hover))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::handle_mouse_down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::handle_mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::handle_mouse_down))
            .on_mouse_move(cx.listener(Self::handle_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::handle_mouse_up))
            .on_mouse_up(MouseButton::Middle, cx.listener(Self::handle_mouse_up))
            .on_mouse_up(MouseButton::Right, cx.listener(Self::handle_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::handle_mouse_up_out))
            .on_mouse_up_out(MouseButton::Middle, cx.listener(Self::handle_mouse_up_out))
            .on_mouse_up_out(MouseButton::Right, cx.listener(Self::handle_mouse_up_out))
            .on_scroll(cx.listener(Self::handle_scroll))
            .on_pinch(cx.listener(Self::handle_pinch))
            .on_key_down(cx.listener(Self::handle_key_down))
            .on_key_up(cx.listener(Self::handle_key_up))
            .on_drag_move(cx.listener(Self::handle_external_drag_move))
            .on_drop(cx.listener(Self::handle_external_drop))
            .child(TextSelectionLayer)
            .child(viewport_element)
    }
}

// ---------------------------------------------------------------------------
// Custom Same-Frame Two-Phase GPUI Element
// ---------------------------------------------------------------------------

struct FlowCanvasViewport<S: CanvasDataSource> {
    canvas: WeakEntity<FlowCanvas<S>>,
    source: Entity<S>,
    engine: Rc<RefCell<CanvasEngine>>,
    policy_override: Option<GraphPolicy>,
    appearance: CanvasAppearance,
    render_options: RenderLayoutOptions,
    renderer: NodeRenderer<S>,
    edge_label_renderer: Option<EdgeLabelRenderer<S>>,
    selection_overlay_renderer: Option<SelectionOverlayRenderer<S>>,
    node_hover_chrome_renderer: Option<NodeHoverChromeRenderer<S>>,
    edge_hover_action_renderer: Option<EdgeHoverActionRenderer<S>>,
    editing_node: Option<NodeId>,
    edge_style_resolver: Option<EdgeStyleResolver<S>>,
    minimap_style_resolver: Option<MiniMapStyleResolver<S>>,
    viewport_bounds: Rc<Cell<Bounds<Pixels>>>,
    last_layout_plan: Rc<RefCell<RenderLayoutPlan>>,
    last_presentation: Rc<RefCell<InteractionPresentation>>,
    edge_anim_scheduled: Rc<Cell<bool>>,
    edge_anim_phase: Rc<Cell<f32>>,
    last_edge_anim_at: Rc<Cell<Option<Instant>>>,
    focus_before_press: Rc<RefCell<Option<FocusHandle>>>,
    captured_button: Option<PointerButton>,
    minimap_drag: Option<MiniMapProjection>,
    has_external_drag: bool,
}

struct ViewportPrepaintState {
    backdrop_elements: Vec<AnyElement>,
    foreground_elements: Vec<AnyElement>,
    edge_label_elements: Vec<AnyElement>,
    chrome_elements: Vec<AnyElement>,
    edge_plan: EdgePaintPlan,
    layout_plan: RenderLayoutPlan,
    presentation: InteractionPresentation,
}

impl<S: CanvasDataSource> Element for FlowCanvasViewport<S> {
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
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.viewport_bounds.set(bounds);
        let vp_size = ViewSize::new(bounds.size.width.as_f32(), bounds.size.height.as_f32());
        if !vp_size.is_positive_finite() {
            return ViewportPrepaintState {
                backdrop_elements: Vec::new(),
                foreground_elements: Vec::new(),
                edge_label_elements: Vec::new(),
                chrome_elements: Vec::new(),
                edge_plan: EdgePaintPlan::default(),
                layout_plan: RenderLayoutPlan::default(),
                presentation: InteractionPresentation::default(),
            };
        }

        // Phase A: sync and plan visible nodes using THIS frame's exact viewport bounds.
        let mut options = self.render_options;
        options.viewport_size = vp_size;
        let (policy, mut presentation, mut layout_plan, selected_count, canvas_claims_primary_drag) = {
            let mut engine = self.engine.borrow_mut();
            let src = self.source.read(cx);
            let policy = self.policy_override.unwrap_or_else(|| src.policy());
            let (pres, plan) = engine.plan_frame(src, &policy, options);
            let sel_count = engine.view.selection.nodes.len();
            let claims_drag = engine.session.should_intercept_canvas_left_down()
                || matches!(engine.session.tool_mode(), ToolMode::Lasso | ToolMode::Cut);
            (policy, pres, plan, sel_count, claims_drag)
        };
        let accent = self.appearance.theme.edge_selected;
        let selection_highlight = Hsla { a: 0.28, ..accent };

        let viewport = layout_plan.viewport;
        let zoom = viewport.zoom;
        let mut measurement_changed = false;
        let mut live_resize_adjusted = false;
        let mut backdrop_elements = Vec::with_capacity(layout_plan.backdrop_nodes.len());
        let mut foreground_elements = Vec::with_capacity(layout_plan.foreground_nodes.len());

        let content_mask = ContentMask { bounds };

        // Evaluate O(1) port compatibility for all ports on visible mounted nodes while a
        // connection wire is active, BEFORE invoking host `NodeRenderer` (zero extra work at rest).
        let port_compat: Rc<FxHashMap<PortId, bool>> = if presentation.connection_preview.is_some()
        {
            let mut map = FxHashMap::default();
            let engine = self.engine.borrow();
            let src = self.source.read(cx);
            let validate = |from: ConnectionEndpoint, to: ConnectionEndpoint, kind: EdgeKind| {
                src.validate_custom_connection(from, to, kind)
            };
            let validator: Option<ConnectionValidator<'_>> = Some(&validate);
            for item in layout_plan
                .backdrop_nodes
                .iter()
                .chain(layout_plan.foreground_nodes.iter())
            {
                src.for_each_node_port(item.id, &mut |port| {
                    if let Some(valid) = engine
                        .session
                        .controller()
                        .port_compatibility(src, port.id, &policy, validator)
                    {
                        map.insert(port.id, valid);
                    }
                });
            }
            Rc::new(map)
        } else {
            Rc::new(FxHashMap::default())
        };
        let active_connection = presentation.connection_preview.clone();

        // Measure and prepaint every mounted node completely independently of screen offset so
        // panning can never alter Auto-width wrapping or canonical sizes, and non-zero node
        // origins align with edges on the exact same frame.
        let mut process_node =
            |item: &mut NodeLayoutItem,
             is_measure_only: bool,
             out_elements: Option<&mut Vec<AnyElement>>,
             presentation: &mut InteractionPresentation| {
                let drop_intent = presentation
                    .drop_preview
                    .filter(|p| p.target_node == Some(item.id))
                    .map(|p| p.intent);
                let port_recorder = PortRecorder::new();
                let render_ctx = NodeRenderContext::new(
                    *item,
                    viewport,
                    selected_count,
                    presentation.dragging_nodes.contains(&item.id),
                    drop_intent,
                    active_connection.clone(),
                    port_compat.clone(),
                    port_recorder.clone(),
                    selection_highlight,
                    canvas_claims_primary_drag,
                    self.editing_node == Some(item.id),
                );

                // Invoke host `NodeRenderer` while neither `FlowCanvas` nor `engine` is borrowed!
                let content = (self.renderer)(&self.source, &render_ctx, window, cx);
                let mut wrapper =
                    apply_node_sizing_for_layout(div().id(node_element_id(item.id)), *item, zoom)
                        .child(content)
                        .into_any_element();

                let avail = node_available_space(*item, zoom);
                let measured_px = wrapper.layout_as_root(avail, window, cx);
                let measured_canvas = if zoom.is_finite() && zoom > 0.0 {
                    CanvasSize::new(
                        measured_px.width.as_f32() / zoom,
                        measured_px.height.as_f32() / zoom,
                    )
                } else {
                    CanvasSize::default()
                };

                let effective_canvas_size = if measured_canvas.is_positive_finite()
                    && (item.accepts_canonical_measurement() || item.resizing)
                {
                    item.sizing.resolve(Some(measured_canvas), item.known_size)
                } else {
                    item.known_size
                };

                let actual_top_left = viewport
                    .screen_point_for_canvas(CanvasPoint::new(
                        item.pos.x - effective_canvas_size.width * item.origin.0,
                        item.pos.y - effective_canvas_size.height * item.origin.1,
                    ))
                    .unwrap_or(item.screen_top_left);

                item.screen_top_left = actual_top_left;
                item.screen_size = ViewSize::new(
                    effective_canvas_size.width * zoom,
                    effective_canvas_size.height * zoom,
                );
                if item.resizing
                    && effective_canvas_size.is_positive_finite()
                    && let Some(ref mut resize_prev) = presentation.resizing_node
                    && resize_prev.node == item.id
                {
                    let new_origin = CanvasPoint::new(
                        item.pos.x - effective_canvas_size.width * item.origin.0,
                        item.pos.y - effective_canvas_size.height * item.origin.1,
                    );
                    let new_rect = CanvasRect::new(new_origin, effective_canvas_size);
                    if new_rect != resize_prev.rect {
                        resize_prev.rect = new_rect;
                        live_resize_adjusted = true;
                    }
                }

                let node_origin_px = point(
                    bounds.origin.x + px(actual_top_left.x),
                    bounds.origin.y + px(actual_top_left.y),
                );
                window.with_content_mask(Some(content_mask), |window| {
                    wrapper.prepaint_at(node_origin_px, window, cx);
                });

                // Flush post-layout canonical size + any tracked port bounds before Phase B!
                if zoom.is_finite() && zoom > 0.0 && measured_canvas.is_positive_finite() {
                    let recorded_ports = port_recorder.take();
                    let measured_ports: Vec<MeasuredPort> = recorded_ports
                        .into_iter()
                        .filter_map(|(pid, side, pb)| {
                            let lx = (pb.origin.x - node_origin_px.x).as_f32() / zoom;
                            let ly = (pb.origin.y - node_origin_px.y).as_f32() / zoom;
                            let lw = (pb.size.width.as_f32() / zoom).max(1.0);
                            let lh = (pb.size.height.as_f32() / zoom).max(1.0);
                            let rect_in_node =
                                CanvasRect::new(CanvasPoint::new(lx, ly), CanvasSize::new(lw, lh));
                            rect_in_node.is_positive_finite().then_some(MeasuredPort {
                                id: pid,
                                side,
                                rect_in_node,
                            })
                        })
                        .collect();
                    let ports_arg =
                        (!measured_ports.is_empty()).then_some(measured_ports.as_slice());
                    let kind = if item.accepts_canonical_measurement() {
                        MeasurementKind::Canonical
                    } else {
                        MeasurementKind::PresentationOnly
                    };
                    let mut engine = self.engine.borrow_mut();
                    let src = self.source.read(cx);
                    if engine.view.set_node_geometry(
                        src,
                        item.id,
                        CanvasRect::new(item.canonical_pos, measured_canvas),
                        ports_arg,
                        kind,
                    ) {
                        measurement_changed = true;
                    }
                }

                if !is_measure_only && let Some(out) = out_elements {
                    out.push(wrapper);
                }
            };

        for item in &mut layout_plan.backdrop_nodes {
            process_node(item, false, Some(&mut backdrop_elements), &mut presentation);
        }
        for item in &mut layout_plan.foreground_nodes {
            process_node(
                item,
                false,
                Some(&mut foreground_elements),
                &mut presentation,
            );
        }
        for item in &mut layout_plan.measure_only_nodes {
            process_node(item, true, None, &mut presentation);
        }

        // Phase B: build post-flush edge routes, handles, connection preview, drop preview, and
        // edge label positions so overlays and hit-testing match this frame's measurements exactly.
        let (post_presentation, post_layout_plan, edge_plan) = {
            let mut engine = self.engine.borrow_mut();
            let src = self.source.read(cx);
            let mut post_pres = if measurement_changed {
                engine.session.presentation(src, &engine.view)
            } else {
                presentation.clone()
            };
            if live_resize_adjusted {
                post_pres.resizing_node = presentation.resizing_node;
            }
            let post_plan = if measurement_changed || live_resize_adjusted {
                engine
                    .view
                    .build_render_layout_plan(src, &post_pres, &policy, options)
            } else {
                layout_plan
            };
            let edge_plan = engine.plan_edges_from_layout(src, vp_size, &post_pres, &post_plan);
            (post_pres, post_plan, edge_plan)
        };

        // Mount & prepaint visible edge label pills centered on post-flush label anchors.
        let mut edge_label_elements = Vec::with_capacity(post_layout_plan.edge_labels.len());
        for label_item in &post_layout_plan.edge_labels {
            let label_text = self
                .source
                .read(cx)
                .edge(label_item.edge)
                .and_then(|e| e.label.map(|c| c.into_owned()));

            let mut label_el = if let Some(custom) = &self.edge_label_renderer {
                let ctx = EdgeLabelRenderContext {
                    item: *label_item,
                    label: label_text,
                    zoom,
                };
                custom(&self.source, &ctx, window, cx)
            } else if (post_layout_plan.lod != jellyflow::NodeLod::Overview
                || label_item.selected
                || label_item.hovered)
                && let Some(text) = label_text.filter(|t| !t.is_empty())
            {
                render_default_edge_label(text, *label_item, &self.appearance, zoom)
            } else {
                continue;
            };

            let measured_label = label_el.layout_as_root(
                size(AvailableSpace::MaxContent, AvailableSpace::MaxContent),
                window,
                cx,
            );
            let label_origin = point(
                bounds.origin.x + px(label_item.screen_pos.x) - measured_label.width * 0.5,
                bounds.origin.y + px(label_item.screen_pos.y) - measured_label.height * 0.5,
            );
            window.with_content_mask(Some(content_mask), |window| {
                label_el.prepaint_at(label_origin, window, cx);
            });
            edge_label_elements.push(label_el);
        }

        let chrome_elements = self.prepaint_screen_chrome(
            &post_layout_plan,
            &post_presentation,
            content_mask,
            window,
            cx,
        );
        *self.last_layout_plan.borrow_mut() = post_layout_plan.clone();
        *self.last_presentation.borrow_mut() = post_presentation.clone();

        if measurement_changed {
            let weak = self.canvas.clone();
            window.on_next_frame(move |_, cx| {
                let _ = weak.update(cx, |_, cx| {
                    cx.emit(FlowCanvasEvent::GeometryMeasured);
                    cx.notify();
                });
            });
        }

        ViewportPrepaintState {
            backdrop_elements,
            foreground_elements,
            edge_label_elements,
            chrome_elements,
            edge_plan,
            layout_plan: post_layout_plan,
            presentation: post_presentation,
        }
    }

    fn paint(
        &mut self,
        _global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        state: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        // Pre-resolve custom per-edge and live-wire styles BEFORE taking any `self.engine` borrow
        // so host `EdgeStyleResolver` callbacks can freely inspect the canvas without `RefCell`
        // re-entrancy panics.
        let mut resolved_edge_styles: FxHashMap<EdgeId, EdgeStyle> = FxHashMap::default();
        let mut resolved_preview_style: Option<EdgeStyle> = None;
        if let Some(resolver) = &self.edge_style_resolver {
            for item in state
                .edge_plan
                .resting_edges
                .iter()
                .chain(state.edge_plan.elevated_edges.iter())
            {
                let marked_for_cut = state.presentation.cut_edges.contains(&item.edge);
                let splice_target = state
                    .presentation
                    .drop_preview
                    .is_some_and(|p| p.target_edge == Some(item.edge));
                let style = resolver(
                    &self.source,
                    &EdgeStyleTarget::Edge {
                        edge: item.edge,
                        kind: item.kind,
                        selected: item.selected,
                        hovered: item.hovered,
                        proxied: item.proxied,
                        marked_for_cut,
                        splice_target,
                        emphasis: item.emphasis,
                    },
                    cx,
                );
                resolved_edge_styles.insert(item.edge, style);
            }
            if let Some(conn) = &state.presentation.connection_preview {
                resolved_preview_style = Some(resolver(
                    &self.source,
                    &EdgeStyleTarget::ConnectionPreview(conn.clone()),
                    cx,
                ));
            }
        }

        // Pre-resolve optional semantic minimap node colors BEFORE taking any paint-phase borrow
        // on `self.engine`, guaranteeing zero re-entrancy panics.
        let mut resolved_minimap_styles: FxHashMap<NodeId, MiniMapNodeStyle> = FxHashMap::default();
        if let Some(resolver) = &self.minimap_style_resolver
            && self.appearance.minimap != MiniMapPlacement::Hidden
        {
            let minimap_targets: Vec<MiniMapNodeTarget> = {
                let engine = self.engine.borrow();
                let src = self.source.read(cx);
                let emphasis_reach = engine.view.resolve_emphasis(src);
                engine
                    .view
                    .draw_order
                    .iter()
                    .copied()
                    .filter(|&id| engine.view.is_node_effectively_visible(id))
                    .filter_map(|id| {
                        let node = src.node(id)?;
                        Some(MiniMapNodeTarget {
                            node: id,
                            selected: engine.view.selection.nodes.contains(&id),
                            is_container: node.z_index < 0 || node.is_container,
                            emphasis: emphasis_reach
                                .as_ref()
                                .map_or(NodeEmphasis::Normal, |r| r.node_emphasis(id)),
                        })
                    })
                    .collect()
            };
            for target in &minimap_targets {
                let style = resolver(&self.source, target, cx);
                resolved_minimap_styles.insert(target.node, style);
            }
        }

        // Render stack clipped to the canvas viewport: 0A Grid -> 0B Backdrop containers
        // -> 0C Phase B Edges -> 1 Foreground cards -> 2A Edge labels -> 2B Overlays & MiniMap
        // -> 2C Screen-space chrome.
        let content_mask = ContentMask { bounds };
        let mut any_visible_animated = false;
        window.with_content_mask(Some(content_mask), |window| {
            // Layer 0A: Background & Grid.
            {
                let engine = self.engine.borrow();
                paint_background_and_grid(bounds, engine.view.viewport, &self.appearance, window);
            }

            // Layer 0B: Backdrop containers (z_index < 0).
            for el in &mut state.backdrop_elements {
                el.paint(window, cx);
            }

            // Layer 0C: Phase B Edges (above containers, beneath foreground cards).
            let edges_animated = {
                let engine = self.engine.borrow();
                paint_edges(
                    bounds,
                    &engine.view,
                    &state.edge_plan,
                    &state.presentation,
                    &self.appearance,
                    &resolved_edge_styles,
                    self.edge_anim_phase.get(),
                    window,
                )
            };
            any_visible_animated |= edges_animated;

            // Layer 1: Foreground cards (z_index >= 0).
            for el in &mut state.foreground_elements {
                el.paint(window, cx);
            }

            // Layer 2A: Post-flush edge label pills.
            for el in &mut state.edge_label_elements {
                el.paint(window, cx);
            }

            // Layer 2B: Interactive chrome, drop previews, handles, and minimap.
            let preview_animated = {
                let engine = self.engine.borrow();
                let src = self.source.read(cx);
                paint_overlays(
                    bounds,
                    src,
                    &engine.view,
                    &state.layout_plan,
                    &state.presentation,
                    &self.appearance,
                    resolved_preview_style,
                    &resolved_minimap_styles,
                    self.edge_anim_phase.get(),
                    self.minimap_drag,
                    window,
                )
            };
            any_visible_animated |= preview_animated;

            // Layer 2C: Host chrome using the post-flush screen-space anchors.
            for el in &mut state.chrome_elements {
                el.paint(window, cx);
            }
        });

        // Paint-driven single-shot decorative flow animation pump:
        // Only schedules ONE next-frame redraw when an animated edge or preview actually intersected
        // the painted viewport AND OS `reduce_motion` is off. If the canvas is detached/hidden (e.g.
        // inactive tab), `paint` stops running and zero frames are scheduled!
        if any_visible_animated && !cx.reduce_motion() {
            if !self.edge_anim_scheduled.replace(true) {
                if self.last_edge_anim_at.get().is_none() {
                    self.last_edge_anim_at.set(Some(Instant::now()));
                }
                let weak = self.canvas.clone();
                let scheduled = self.edge_anim_scheduled.clone();
                let phase = self.edge_anim_phase.clone();
                let last_at = self.last_edge_anim_at.clone();
                window.on_next_frame(move |_window, cx| {
                    scheduled.set(false);
                    if cx.reduce_motion() {
                        last_at.set(None);
                        return;
                    }
                    let now = Instant::now();
                    let dt = last_at
                        .get()
                        .map_or(1.0 / 60.0, |prev| {
                            now.saturating_duration_since(prev).as_secs_f32()
                        })
                        .clamp(0.001, 0.05);
                    last_at.set(Some(now));
                    phase.set((phase.get() + dt).rem_euclid(10_000.0));
                    let _ = weak.update(cx, |_, cx| cx.notify());
                });
            }
        } else {
            self.last_edge_anim_at.set(None);
        }

        // Capture-phase focus snapshot so embedded focusable children inside cards are never
        // hijacked by parent mouse-down focus calls.
        let focus_before_press = self.focus_before_press.clone();
        window.on_mouse_event(move |_ev: &MouseDownEvent, phase, window, cx| {
            if phase.capture() {
                *focus_before_press.borrow_mut() = window.focused(cx);
            }
        });

        // True pointer capture across sibling panes for active button gestures and minimap drags.
        if self.captured_button.is_some() || self.minimap_drag.is_some() {
            let captured = self.captured_button.or(Some(PointerButton::Left));
            let weak_move = self.canvas.clone();
            window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
                if phase.capture() && !bounds.contains(&ev.position) {
                    let _ = weak_move.update(cx, |this, cx| {
                        this.handle_mouse_move(ev, window, cx);
                    });
                }
            });

            let weak_up = self.canvas.clone();
            window.on_mouse_event(move |ev: &MouseUpEvent, phase, window, cx| {
                if phase.capture()
                    && !bounds.contains(&ev.position)
                    && captured == Some(convert_mouse_button(ev.button))
                {
                    let _ = weak_up.update(cx, |this, cx| {
                        this.handle_mouse_up(ev, window, cx);
                    });
                }
            });
        }

        // External drag safety net: if the user releases in a sibling pane or exits the window,
        // clear the preview and stop edge auto-pan immediately.
        if self.has_external_drag {
            if !cx.has_active_drag() {
                let weak = self.canvas.clone();
                window.on_next_frame(move |window, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.cancel_external_drag(window, cx);
                    });
                });
            } else {
                let weak_up = self.canvas.clone();
                window.on_mouse_event(move |ev: &MouseUpEvent, phase, window, cx| {
                    if phase.capture() && !bounds.contains(&ev.position) {
                        let _ = weak_up.update(cx, |this, cx| {
                            this.cancel_external_drag(window, cx);
                        });
                    }
                });
                let weak_exit = self.canvas.clone();
                window.on_mouse_event(move |_ev: &MouseExitEvent, phase, window, cx| {
                    if phase.capture() {
                        let _ = weak_exit.update(cx, |this, cx| {
                            this.cancel_external_drag(window, cx);
                        });
                    }
                });
            }
        }
    }
}

impl<S: CanvasDataSource> FlowCanvasViewport<S> {
    fn prepaint_screen_chrome(
        &self,
        plan: &RenderLayoutPlan,
        presentation: &InteractionPresentation,
        mask: ContentMask<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<AnyElement> {
        let mut elements = Vec::new();
        if self.minimap_drag.is_some() || presentation.has_active_gesture() {
            return elements;
        }
        let zoom = plan.viewport.zoom;
        let view_rect = ViewRect::new(ViewPoint::default(), plan.viewport_size);
        if let Some(render) = &self.node_hover_chrome_renderer
            && let Some(item) = plan
                .foreground_nodes
                .iter()
                .chain(&plan.backdrop_nodes)
                .find(|item| item.hovered && item.screen_rect().intersects(view_rect))
        {
            let context = NodeHoverChromeContext { item: *item, zoom };
            let rect = item.screen_rect();
            elements.push(prepaint_chrome(
                render(&self.source, &context, window, cx),
                mask,
                |size| {
                    point(
                        px(rect.origin.x + rect.size.width) - size.width,
                        px(rect.origin.y),
                    )
                },
                window,
                cx,
            ));
        }
        if let Some(render) = &self.edge_hover_action_renderer
            && let Some((edge, screen_pos)) = plan.hovered_edge_midpoint
        {
            let context = EdgeHoverActionContext {
                edge,
                screen_pos,
                zoom,
            };
            elements.push(prepaint_chrome(
                render(&self.source, &context, window, cx),
                mask,
                |size| {
                    point(
                        px(screen_pos.x) - size.width * 0.5,
                        px(screen_pos.y) - size.height * 0.5,
                    )
                },
                window,
                cx,
            ));
        }
        if let Some(render) = &self.selection_overlay_renderer
            && let Some(bounds) = plan.selection_screen_bounds
        {
            let selected_nodes = self
                .engine
                .borrow()
                .view
                .selection
                .nodes
                .iter()
                .copied()
                .collect();
            let context = SelectionOverlayContext {
                bounds,
                selected_nodes,
                zoom,
            };
            elements.push(prepaint_chrome(
                render(&self.source, &context, window, cx),
                mask,
                |size| {
                    point(
                        px(bounds.origin.x + bounds.size.width * 0.5) - size.width * 0.5,
                        px(bounds.origin.y) - size.height,
                    )
                },
                window,
                cx,
            ));
        }
        elements
    }
}

fn prepaint_chrome(
    content: AnyElement,
    mask: ContentMask<Pixels>,
    placement: impl FnOnce(Size<Pixels>) -> Point<Pixels>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let bounds = mask.bounds;
    let mut element = div()
        .max_w(bounds.size.width)
        .max_h(bounds.size.height)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_move(|event, _, cx| {
            // Keep the hover target alive while an idle pointer is inside its chrome.
            if event.pressed_button.is_none() {
                cx.stop_propagation();
            }
        })
        .child(content)
        .into_any_element();
    let measured = element.layout_as_root(
        size(AvailableSpace::MaxContent, AvailableSpace::MaxContent),
        window,
        cx,
    );
    let desired = placement(measured);
    let clamp =
        |offset: Pixels, extent: Pixels, element: Pixels| offset.min(extent - element).max(px(0.0));
    let origin = point(
        bounds.origin.x + clamp(desired.x, bounds.size.width, measured.width),
        bounds.origin.y + clamp(desired.y, bounds.size.height, measured.height),
    );
    window.with_content_mask(Some(mask), |window| element.prepaint_at(origin, window, cx));
    element
}

fn render_default_edge_label(
    text: String,
    item: jellyflow::EdgeLabelItem,
    appearance: &CanvasAppearance,
    zoom: f32,
) -> AnyElement {
    let theme = &appearance.theme;
    let border = if item.selected {
        theme.edge_selected
    } else if item.hovered {
        theme.edge_hover
    } else if item.proxied {
        theme.edge_proxied
    } else {
        theme.edge_label_border
    };
    let font_px = (10.5 * zoom.clamp(0.65, 1.35)).max(8.0);
    let pad_x = (6.5 * zoom.clamp(0.65, 1.35)).max(4.0);
    let pad_y = (2.0 * zoom.clamp(0.65, 1.35)).max(1.5);

    div()
        .px(px(pad_x))
        .py(px(pad_y))
        .rounded(px(99.0))
        .bg(theme.edge_label_bg)
        .border_1()
        .border_color(border)
        .opacity(
            if item.emphasis == NodeEmphasis::Dimmed && !item.selected && !item.hovered {
                0.28
            } else {
                1.0
            },
        )
        .text_size(px(font_px))
        .text_color(theme.edge_label_text)
        .whitespace_nowrap()
        .child(text)
        .into_any_element()
}

fn node_element_id(id: NodeId) -> ElementId {
    ElementId::Name(SharedString::from(format!("jf-node-{id}")))
}

fn node_available_space(item: NodeLayoutItem, zoom: f32) -> Size<AvailableSpace> {
    let axis_space = |axis: AxisSize| match axis {
        AxisSize::Fixed { value } => AvailableSpace::Definite(px((value * zoom).max(1.0))),
        AxisSize::Range { .. } | AxisSize::Auto => AvailableSpace::MaxContent,
    };
    if item.resizing {
        size(
            axis_space(item.sizing.width),
            axis_space(item.sizing.height),
        )
    } else if let Some(explicit) = item.explicit_size {
        size(
            AvailableSpace::Definite(px((explicit.width * zoom).max(1.0))),
            AvailableSpace::Definite(px((explicit.height * zoom).max(1.0))),
        )
    } else {
        size(
            axis_space(item.sizing.width),
            axis_space(item.sizing.height),
        )
    }
}

fn apply_node_sizing_for_layout(
    el: Stateful<gpui_kit::Div>,
    item: NodeLayoutItem,
    zoom: f32,
) -> Stateful<gpui_kit::Div> {
    if !item.resizing
        && let Some(explicit) = item.explicit_size
    {
        return el
            .w(px((explicit.width * zoom).max(1.0)))
            .h(px((explicit.height * zoom).max(1.0)));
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
