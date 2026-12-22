use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Instant;

use jellyflow::{
    AxisSize, CanvasEngine, CanvasPoint, CanvasRect, CanvasSize, EdgeId, EdgeLabelCandidate,
    FrameHits, FramePlan, GraphCommandTarget, InputContext, MeasuredPort, NodeEmphasis, NodeId,
    NodeLayer, NodeLayoutItem, NodeMeasurement, OverlayId, PortMeasurement, ViewPoint, ViewRect,
    ViewSize, clip_hit_rect, resolve_edge_label_rects, resolve_edge_visual_state,
};
use rustc_hash::FxHashMap;

use crate::backend::{prelude::FluentBuilder as _, *};
use crate::shared::node::{
    InputRegions, MiniMapOverlayPainter, NodeRenderInputs, PortRecorder, local_rect,
};
use crate::shared::paint::{
    DebugPaint, EdgePaintContext, OverlayPaintContext, ResolvedEdgeStyles, paint_backdrop_dim,
    paint_background_and_grid, paint_debug, paint_edges, paint_exiting_nodes, paint_indicators,
    paint_minimap, paint_overlays, view_to_window,
};
use crate::{
    CanvasAppearance, CanvasLayerPainter, CanvasPaintContext, CanvasPaintLayer,
    DropPreviewRenderContext, DropPreviewRenderer, EdgeHoverActionContext, EdgeHoverActionRenderer,
    EdgeLabelRenderContext, EdgeLabelRenderer, EdgeStyleTarget, EdgeVisualStyleResolver,
    MiniMapNodeStyle, MiniMapNodeTarget, MiniMapPaintContext, MiniMapStyleResolver,
    NodeHoverChromeContext, NodeHoverChromeRenderer, NodeRenderContext, NodeRenderer,
    SelectionOverlayContext, SelectionOverlayRenderer,
};

use super::{FlowCanvas, FlowCanvasEvent};

impl<S: GraphCommandTarget + 'static> Render for FlowCanvas<S> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let window_id = window.window_handle().window_id();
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
            self.edge_anim_scheduled.clear();
            self.last_edge_anim_at.set(None);
            let weak = cx.entity().downgrade();
            self.window_subscriptions
                .push(
                    window.observe_window_visibility(move |visibility, window, cx| {
                        let _ = weak.update(cx, |canvas, cx| {
                            if canvas.subscribed_window != Some(window_id) {
                                return;
                            }
                            canvas.tick_scheduled.clear();
                            canvas.edge_anim_scheduled.clear();
                            canvas.last_edge_anim_at.set(None);
                            if visibility.is_visible() {
                                canvas.ensure_tick_scheduled(window, cx);
                                // Animated edges are resolved during paint.
                                cx.notify();
                            }
                        });
                    }),
                );
            self.window_subscriptions.push(cx.on_blur(
                &self.focus_handle,
                window,
                Self::handle_focus_lost,
            ));
            self.window_subscriptions.push(cx.observe_window_activation(
                window,
                |this, window, cx| {
                    if !window.is_window_active() {
                        this.handle_focus_lost(window, cx);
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
            minimap_focus: self.minimap_focus_handle.clone(),
            document_generation: self.document_generation,
            canvas: cx.entity().downgrade(),
            text_selection_host: self.text_selection_host.clone(),
            source: self.source.clone(),
            engine: self.engine.clone(),
            appearance: self.appearance,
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
            minimap_style_resolver: self.minimap_style_resolver.clone(),
            minimap_overlay_painter: self.minimap_overlay_painter.clone(),
            viewport_bounds: self.viewport_bounds.clone(),
            frame_stats: self.frame_stats.clone(),
            pick_source: self.pick_source.clone(),
            edge_anim_scheduled: self.edge_anim_scheduled.clone(),
            edge_anim_phase: self.edge_anim_phase.clone(),
            last_edge_anim_at: self.last_edge_anim_at.clone(),
            press_over_child: self.press_over_child.clone(),
            viewport_settle_pending: self.engine().pending_viewport_settle_wake().is_some(),
            has_native_external_drag: self.drag_host.native(),
        };
        div()
            .size_full()
            // Selection layers paint before the input region so canvas-owned presses can
            // suppress the layer during bubble dispatch.
            .children(self.text_selection_host.standalone_layer(window))
            .child(
                bind_copy_action(
                    div().id(self.id.clone()),
                    cx.listener(Self::handle_copy_action),
                )
                .relative()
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
    appearance: CanvasAppearance,
    debug_overlay: jellyflow::DebugOverlayOptions,
    renderer: NodeRenderer<S>,
    node_adornment_renderer: Option<crate::NodeAdornmentRenderer<S>>,
    layer_painter: Option<CanvasLayerPainter<S>>,
    edge_label_renderer: Option<EdgeLabelRenderer<S>>,
    selection_overlay_renderer: Option<SelectionOverlayRenderer<S>>,
    node_hover_chrome_renderer: Option<NodeHoverChromeRenderer<S>>,
    edge_hover_action_renderer: Option<EdgeHoverActionRenderer<S>>,
    drop_preview_renderer: Option<DropPreviewRenderer<S>>,
    edge_style_resolver: Option<EdgeVisualStyleResolver<S>>,
    minimap_style_resolver: Option<MiniMapStyleResolver<S>>,
    minimap_overlay_painter: Option<Rc<MiniMapOverlayPainter<S>>>,
    viewport_bounds: Rc<Cell<Bounds<Pixels>>>,
    frame_stats: Rc<Cell<jellyflow::FrameStats>>,
    pick_source: Rc<RefCell<super::picking::PickSource>>,
    edge_anim_scheduled: super::NextFrameLatch,
    formatter: Rc<dyn jellyflow::CanvasA11yFormatter>,
    minimap_focus: FocusHandle,
    document_generation: u64,
    edge_anim_phase: Rc<Cell<f32>>,
    last_edge_anim_at: Rc<Cell<Option<Instant>>>,
    press_over_child: Rc<Cell<bool>>,
    viewport_settle_pending: bool,
    has_native_external_drag: bool,
}

#[derive(Default)]
struct ViewportPrepaintState {
    backdrop: Vec<AnyElement>,
    foreground: Vec<AnyElement>,
    backdrop_adornments: Vec<AnyElement>,
    foreground_adornments: Vec<AnyElement>,
    attach_label_rect: Option<ViewRect>,
    label_rects: FxHashMap<EdgeId, Vec<ViewRect>>,
    labels: Vec<AnyElement>,
    drop_preview: Option<AnyElement>,
    show_default_drop_preview: bool,
    chrome: Vec<AnyElement>,
    frame: Option<Rc<FramePlan>>,
    hits: Option<Rc<RefCell<FrameHits>>>,
    camera_hitbox: Option<Hitbox>,
    input_regions: InputRegions,
}

struct ChromePrepaintContext {
    mask: ContentMask<Pixels>,
    safe: ViewRect,
    preserve_edge_hover: bool,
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
        sync_minimap_override(&mut self.engine.borrow_mut(), size, &self.appearance);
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
                self.viewport_settle_pending =
                    canvas.engine().pending_viewport_settle_wake().is_some();
            });
        }
        let camera_hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        let input_regions = InputRegions::default();
        let mask = ContentMask { bounds };
        let (mount, selected_count, editing_node, port_compat) = {
            let mut engine = self.engine.borrow_mut();
            let source = self.source.read(cx);
            let mount = engine.begin_frame(source, size);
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
        let mut measurements = Vec::new();
        let mut titles = FxHashMap::default();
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
                        ..self.appearance.theme.edge_selected
                    },
                    press_over_child: self.press_over_child.clone(),
                    input_regions: input_regions.clone(),
                    editing_node,
                },
            );
            let content = (self.renderer)(&self.source, &mut context, window, cx);
            let mut card = div().id(node_element_id(item.id));
            if item.layer != NodeLayer::MeasureOnly {
                let title = context.accessible_label.filter(|s| !s.trim().is_empty());
                if window.is_a11y_active() {
                    card = card.role(Role::Group).aria_label(self.formatter.node_label(
                        jellyflow::NodeA11yContext::new(&item, title.as_deref(), None),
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
            let top_left = if canonical {
                // Anchor Auto-sized nodes using their measured dimensions on the first frame.
                let size = item.sizing.resolve(Some(measured), item.known_size);
                viewport
                    .screen_point_for_canvas(CanvasPoint::new(
                        item.pos.x - size.width * item.origin.0,
                        item.pos.y - size.height * item.origin.1,
                    ))
                    .unwrap_or(item.screen_top_left)
            } else {
                item.screen_top_left
            };
            let origin = point(
                bounds.origin.x + px(top_left.x),
                bounds.origin.y + px(top_left.y),
            );
            window.with_content_mask(Some(mask), |window| wrapper.prepaint_at(origin, window, cx));
            let ports = if canonical && !context.skip_ports {
                let ports: Vec<_> = recorder
                    .take()
                    .into_iter()
                    .filter_map(|(id, side, bounds)| {
                        let rect_in_node = CanvasRect::new(
                            CanvasPoint::new(
                                (bounds.origin.x - origin.x).as_f32() / zoom,
                                (bounds.origin.y - origin.y).as_f32() / zoom,
                            ),
                            CanvasSize::new(
                                (bounds.size.width.as_f32() / zoom).max(1.0),
                                (bounds.size.height.as_f32() / zoom).max(1.0),
                            ),
                        );
                        rect_in_node.is_positive_finite().then_some(MeasuredPort {
                            id,
                            side,
                            rect_in_node,
                        })
                    })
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

        let mut frame =
            self.engine
                .borrow_mut()
                .finish_frame(self.source.read(cx), mount, measurements);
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
            ..Default::default()
        };
        let mut hits = FrameHits::default();
        self.prepaint_adornments(&frame, mask, &mut state, &mut hits, window, cx);
        self.prepaint_labels(&frame, mask, &mut state, &mut hits, window, cx);
        (state.drop_preview, state.show_default_drop_preview) =
            self.prepaint_drop_preview(&frame, mask, state.attach_label_rect, window, cx);
        state.chrome = self.prepaint_screen_chrome(&frame, mask, window, cx);
        let panel = self.engine.borrow().minimap_panel_rect();
        if frame.minimap_projection.is_some()
            && let Some(rect) = panel
        {
            let panel = crate::shared::paint::view_rect_to_window(bounds.origin, rect);
            let label = self
                .formatter
                .minimap_label(jellyflow::MiniMapA11ySummary::new(
                    self.frame_stats.get().visible_nodes,
                    self.frame_stats.get().total_nodes,
                    frame.viewport.zoom,
                ));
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
            state.chrome.push(landmark);
        }
        if self.layer_painter.is_some() || !frame.offscreen_indicators.is_empty() {
            // Publishing a partial set here would cancel a held host press on every redraw.
            state.hits = Some(Rc::new(RefCell::new(hits)));
        } else {
            self.publish_hits(&mut frame, hits);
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
        let edge_styles = self.resolve_edge_styles(frame, cx);
        let phase = self.edge_anim_phase.get();
        let reduce_motion = self.engine.borrow().is_motion_disabled();
        let visible_canvas = self.layer_painter.as_ref().and_then(|_| {
            ViewRect::new(ViewPoint::default(), frame.viewport_size).to_canvas_rect(frame.viewport)
        });
        let paint_layer = |layer, window: &mut Window, cx: &mut App| {
            if let (Some(paint), Some(hits)) = (&self.layer_painter, &state.hits) {
                let context = CanvasPaintContext {
                    frame: frame.clone(),
                    hits: hits.clone(),
                    min_hit_size: self.appearance.min_hit_size,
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
            paint_layer(CanvasPaintLayer::BehindBackdrop, window, cx);
            for el in &mut state.backdrop {
                el.paint(window, cx);
            }
            paint_backdrop_dim(bounds, frame, &self.appearance, window);
            paint_layer(CanvasPaintLayer::AboveBackdrop, window, cx);
            for el in &mut state.backdrop_adornments {
                el.paint(window, cx);
            }
            let edges_animated = paint_edges(
                EdgePaintContext {
                    bounds,
                    view: self.engine.borrow().view(),
                    plan: &frame.edge_plan,
                    exiting: &frame.exiting_edges,
                    presentation: &frame.presentation,
                    appearance: &self.appearance,
                    resolved_styles: &edge_styles,
                    label_rects: &state.label_rects,
                    edge_anim_phase: phase,
                    reduce_motion,
                },
                window,
            );
            paint_exiting_nodes(bounds, frame, &self.appearance.theme, window);
            for el in state
                .foreground
                .iter_mut()
                .chain(&mut state.foreground_adornments)
                .chain(&mut state.labels)
            {
                el.paint(window, cx);
            }
            paint_layer(CanvasPaintLayer::AboveForeground, window, cx);
            let preview_animated = paint_overlays(
                OverlayPaintContext {
                    bounds,
                    frame,
                    appearance: &self.appearance,
                    preview_style: edge_styles.preview,
                    edge_anim_phase: phase,
                    reduce_motion,
                    show_drop_preview: state.show_default_drop_preview,
                    attach_label: state.attach_label_rect,
                },
                window,
            );
            if let Some(overlay) = &mut state.drop_preview {
                overlay.paint(window, cx);
            }
            for el in &mut state.chrome {
                el.paint(window, cx);
            }
            if let Some(projection) = frame.minimap_projection {
                let mut engine = self.engine.borrow_mut();
                let frozen = engine.is_minimap_dragging();
                let mut options =
                    jellyflow::MiniMapOptions::with_edges(self.appearance.minimap_style.show_edges)
                        .with_safe_insets(engine.profile().camera.safe_insets);
                options.max_edges = self.appearance.minimap_max_edges;
                let scene = engine.build_minimap_scene_cached(
                    self.source.read(cx),
                    &frame.presentation,
                    frame.viewport_size,
                    projection,
                    options,
                );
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
                            resolve(
                                &self.source,
                                &MiniMapNodeTarget {
                                    node: node.node,
                                    selected: node.selected,
                                    is_container: node.is_container,
                                    emphasis: node.emphasis,
                                },
                                cx,
                            )
                        },
                        |context, window| {
                            if let Some(paint) = &self.minimap_overlay_painter {
                                paint(self.source.read(cx), context, window);
                            }
                        },
                        window,
                    )
                };
                // Host callbacks may read the engine. Release the mutable cache borrow
                // before invoking them. The built-in path borrows all projected arrays.
                if self.minimap_style_resolver.is_some() || self.minimap_overlay_painter.is_some() {
                    let snapshot = scene.clone();
                    drop(engine);
                    paint_scene(&snapshot, window);
                } else {
                    paint_scene(scene, window);
                }
            }
            if !frame.offscreen_indicators.is_empty()
                && let Some(hits) = &state.hits
            {
                let safe = self.engine.borrow().safe_viewport_rect(frame.viewport_size);
                paint_indicators(
                    bounds.origin,
                    frame,
                    safe,
                    &self.appearance,
                    &mut hits.borrow_mut(),
                    window,
                    cx,
                );
            }
            edges_animated || preview_animated
        });
        if let Some(hits) = state.hits.take() {
            self.publish_hits(Rc::make_mut(frame), hits.take());
        }
        if let jellyflow::DebugOverlayOptions::Active(layers) = self.debug_overlay {
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                paint_debug(
                    DebugPaint {
                        scale: self.appearance.resolved_ui_scale(window),
                        layers,
                        origin: bounds.origin,
                        engine: &self.engine.borrow(),
                        frame,
                        labels: &state.label_rects,
                        source: &*self.pick_source.borrow(),
                    },
                    window,
                    cx,
                );
            });
        }
        // Phase B can start a handle fade or enqueue an exit snapshot.
        if self.engine.borrow().needs_visual_frame() {
            let _ = self
                .canvas
                .update(cx, |canvas, cx| canvas.ensure_tick_scheduled(window, cx));
        }
        self.schedule_edge_animation(animated, window, cx);
        if let Some(hitbox) = &state.camera_hitbox {
            self.text_selection_host
                .paint_with_hitbox(bounds, hitbox, window);
        }
        self.install_capture_listeners(window, cx);
    }
}

impl<S: GraphCommandTarget + 'static> FlowCanvasViewport<S> {
    fn publish_hits(&self, frame: &mut FramePlan, hits: FrameHits) {
        if self.engine.borrow_mut().publish_frame_hits(frame, hits) {
            self.pick_source.borrow_mut().frame_rev = Some(frame.frame_rev);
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
                    let (_, hit) = clip_hit_rect(rect, clip, self.appearance.min_hit_size);
                    hits.push_adornment(item.id, adornment.slot, hit);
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
        if frame.edge_labels.is_empty() {
            return;
        }
        let zoom = frame.viewport.zoom;
        let viewport = ViewRect::new(ViewPoint::default(), frame.viewport_size);
        let clearance = (self.appearance.chrome.bend_handle_radius + 6.0)
            .max(self.engine.borrow().profile().scene.handle_hit_radius_px + 1.0);
        let bend_handles: FxHashMap<_, _> = frame
            .bend_handles
            .iter()
            .map(|handle| (handle.edge, (handle.screen_pos, clearance)))
            .collect();
        let attach = frame
            .presentation
            .edge_attach_target()
            .and_then(|(edge, slot)| {
                let slot = slot?;
                let item = frame
                    .edge_plan
                    .resting_edges
                    .iter()
                    .chain(&frame.edge_plan.elevated_edges)
                    .find(|item| item.authored_edge() == Some(edge))?;
                resolve_edge_visual_state(item, &frame.presentation)
                    .highlights_label(slot)
                    .then_some((edge, slot))
            });
        let mut measured_labels = Vec::with_capacity(frame.edge_labels.len());
        let mut candidates = Vec::with_capacity(frame.edge_labels.len());
        for item in &frame.edge_labels {
            let attach_target = attach == Some((item.edge, item.label_index));
            let (label, positioned) =
                self.source
                    .read(cx)
                    .edge(item.edge)
                    .map_or((None, false), |edge| {
                        match edge.label_at(item.label_index) {
                            Some((text, placement)) => {
                                (Some(text.to_owned()), !placement.is_auto())
                            }
                            None => (
                                None,
                                item.label_index == 0 && !edge.label_placement.is_auto(),
                            ),
                        }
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
                hits.push_label_with_min_hit(
                    item.edge,
                    item.label_index,
                    None,
                    self.appearance.min_hit_size,
                );
                continue;
            };
            let measured = element.layout_as_root(
                size(AvailableSpace::MaxContent, AvailableSpace::MaxContent),
                window,
                cx,
            );
            let dragged = frame
                .presentation
                .dragging_edge_label
                .is_some_and(|drag| drag.edge == item.edge && drag.label_index == item.label_index);
            candidates.push(
                EdgeLabelCandidate::new(
                    item.screen_pos,
                    ViewSize::new(measured.width.as_f32(), measured.height.as_f32()),
                )
                .with_bend_handle(bend_handles.get(&item.edge).copied())
                .with_pinned(positioned || dragged),
            );
            measured_labels.push((item, element, attach_target));
        }
        if measured_labels.is_empty() {
            return;
        }
        let obstacles: Vec<_> = frame
            .backdrop_nodes
            .iter()
            .chain(&frame.foreground_nodes)
            .filter(|item| !item.is_container || item.container_collapsed)
            .map(NodeLayoutItem::screen_rect)
            .collect();
        let label_rects = resolve_edge_label_rects(viewport, &candidates, &obstacles);
        state.labels.reserve(measured_labels.len());
        let clip_rect = local_rect(
            mask.bounds.origin,
            window.content_mask().bounds.intersect(&mask.bounds),
        );
        for ((item, mut element, attach_target), label_rect) in
            measured_labels.into_iter().zip(label_rects)
        {
            let Some(label_rect) = label_rect else {
                hits.push_label_with_min_hit(
                    item.edge,
                    item.label_index,
                    None,
                    self.appearance.min_hit_size,
                );
                continue;
            };
            let (clipped, hit) = clip_hit_rect(label_rect, clip_rect, self.appearance.min_hit_size);
            hits.push_label_with_hit(
                item.edge,
                item.label_index,
                clipped.is_positive_finite().then_some(clipped),
                hit.is_positive_finite().then_some(hit),
            );
            if attach_target {
                state.attach_label_rect = Some(label_rect);
            }
            state
                .label_rects
                .entry(item.edge)
                .or_default()
                .push(label_rect);
            let origin = view_to_window(mask.bounds.origin, label_rect.origin);
            window.with_content_mask(Some(mask), |window| element.prepaint_at(origin, window, cx));
            state.labels.push(element);
        }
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
        let context = DropPreviewRenderContext {
            preview,
            viewport,
            viewport_size: frame.viewport_size,
            zoom: viewport.zoom,
            drag_roots: frame.presentation.drag_roots.iter().copied().collect(),
            dragging_nodes: frame.presentation.dragging_nodes.iter().copied().collect(),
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
        let ChromePrepaintContext {
            mask,
            safe,
            preserve_edge_hover,
        } = context;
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
            .when(preserve_edge_hover, |el| {
                el.on_mouse_move(|_, _, cx| cx.stop_propagation())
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
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<AnyElement> {
        let mut elements = Vec::new();
        if frame.presentation.has_active_gesture() {
            return elements;
        }
        let zoom = frame.viewport.zoom;
        let safe = self.engine.borrow().safe_viewport_rect(frame.viewport_size);
        let margin = self.appearance.overlay_margin_px;
        if let Some(render) = &self.selection_overlay_renderer
            && let Some(bounds) = frame.selection_screen_bounds
        {
            let selected_nodes = self
                .engine
                .borrow()
                .view()
                .selection()
                .nodes
                .iter()
                .copied()
                .collect();
            let context = SelectionOverlayContext {
                bounds,
                selected_nodes,
                zoom,
            };
            if let Some((element, bounds)) = self.prepaint_chrome(
                render(&self.source, &context, window, cx),
                ChromePrepaintContext {
                    mask,
                    safe,
                    preserve_edge_hover: false,
                },
                |size| frame.place_selection_overlay(safe, size, margin),
                window,
                cx,
            ) {
                self.engine
                    .borrow_mut()
                    .register_overlay(OverlayId::new(2), bounds, None);
                elements.push(element);
            }
        }
        if let Some(render) = &self.node_hover_chrome_renderer
            && let Some((node, rect)) = frame.hovered_node_rect
            && let Some(item) = frame
                .foreground_nodes
                .iter()
                .chain(&frame.backdrop_nodes)
                .find(|item| item.id == node)
        {
            let context = NodeHoverChromeContext { item: *item, zoom };
            if let Some((element, bounds)) = self.prepaint_chrome(
                render(&self.source, &context, window, cx),
                ChromePrepaintContext {
                    mask,
                    safe,
                    preserve_edge_hover: false,
                },
                |size| {
                    frame
                        .place_node_hover_chrome(safe, size, margin)
                        .map(|(_, _, rect)| rect)
                },
                window,
                cx,
            ) {
                self.engine.borrow_mut().register_overlay(
                    OverlayId::new(0),
                    bounds,
                    Some((node, rect)),
                );
                elements.push(element);
            }
        }
        if let Some(render) = &self.edge_hover_action_renderer
            && let Some((edge, screen_pos)) = frame.hovered_edge_midpoint
        {
            let context = EdgeHoverActionContext {
                edge,
                screen_pos,
                zoom,
            };
            if let Some((element, bounds)) = self.prepaint_chrome(
                render(&self.source, &context, window, cx),
                ChromePrepaintContext {
                    mask,
                    safe,
                    preserve_edge_hover: true,
                },
                |size| {
                    frame
                        .place_edge_hover_action(safe, size)
                        .map(|(_, _, rect)| rect)
                },
                window,
                cx,
            ) {
                self.engine
                    .borrow_mut()
                    .register_overlay(OverlayId::new(1), bounds, None);
                elements.push(element);
            }
        }
        elements
    }

    fn resolve_edge_styles(&self, frame: &FramePlan, cx: &App) -> ResolvedEdgeStyles {
        let mut styles = ResolvedEdgeStyles::default();
        let Some(resolve) = &self.edge_style_resolver else {
            return styles;
        };
        let presentation = &frame.presentation;
        let plan = &frame.edge_plan;
        styles.items.reserve_exact(
            plan.resting_edges.len() + plan.elevated_edges.len() + plan.summary_brackets.len(),
        );
        for item in frame
            .edge_plan
            .resting_edges
            .iter()
            .chain(&frame.edge_plan.elevated_edges)
        {
            let role = jellyflow::resolve_edge_visual_state(item, presentation);
            let style = resolve(
                &self.source,
                &EdgeStyleTarget::Edge {
                    view_edge: item.view_edge,
                    source: item.source,
                    target: item.target,
                    effective_source: item.effective_source,
                    effective_target: item.effective_target,
                    branch_depth: item.branch_depth,
                    root_branch: item.root_branch,
                    kind: item.kind,
                    selected: item.selected,
                    hovered: item.hovered,
                    proxied: item.proxied,
                    marked_for_cut: role == jellyflow::EdgeVisualRole::KnifeCut,
                    splice_target: role == jellyflow::EdgeVisualRole::SpliceTarget,
                    emphasis: item.emphasis,
                },
                Some(role),
                cx,
            );
            styles.items.push(style);
        }
        for item in &frame.edge_plan.summary_brackets {
            let target = EdgeStyleTarget::SummaryBracket {
                summary_node: item.summary_node,
                parent: item.parent,
                branch_depth: item.branch_depth,
                root_branch: item.root_branch,
                selected: item.selected,
                hovered: item.hovered,
                emphasis: item.emphasis,
            };
            styles.items.push(resolve(&self.source, &target, None, cx));
        }
        styles.preview = presentation.connection_preview.clone().map(|preview| {
            resolve(
                &self.source,
                &EdgeStyleTarget::ConnectionPreview(preview),
                None,
                cx,
            )
        });
        styles
    }

    fn schedule_edge_animation(&self, animated: bool, window: &mut Window, cx: &App) {
        if !animated || self.engine.borrow().is_motion_disabled() {
            self.last_edge_anim_at.set(None);
            self.edge_anim_scheduled.clear();
            return;
        }
        let weak = self.canvas.clone();
        self.edge_anim_scheduled
            .schedule(window, cx, move |_, cx, _| {
                let _ = weak.update(cx, |canvas, cx| {
                    canvas.sync_reduce_motion(cx);
                    if canvas.is_motion_disabled() {
                        canvas.last_edge_anim_at.set(None);
                        return;
                    }
                    let now = cx.background_executor().now();
                    let dt = canvas
                        .last_edge_anim_at
                        .replace(Some(now))
                        .map_or(1. / 60., |prev| {
                            now.saturating_duration_since(prev).as_secs_f32().min(0.05)
                        });
                    let phase = &canvas.edge_anim_phase;
                    phase.set((phase.get() + dt).rem_euclid(10_000.));
                    cx.notify();
                });
            });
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
            if hitbox.bounds.contains(&event.position) {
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
        sync_minimap_override(
            &mut self.engine.borrow_mut(),
            self.viewport_size(),
            &self.appearance,
        );
    }
}

pub(super) fn sync_minimap_override(
    engine: &mut CanvasEngine,
    size: ViewSize,
    appearance: &CanvasAppearance,
) {
    let style = appearance.minimap_style;
    let scene = engine.profile().scene;
    let insets = style.insets.or(scene.minimap_insets).or_else(|| {
        scene
            .minimap_margin_px
            .is_finite()
            .then(|| jellyflow::ViewInsets::all(scene.minimap_margin_px))
    });
    let panel = insets.and_then(|insets| {
        jellyflow::resolve_minimap_panel_rect(
            size,
            appearance.minimap,
            style.size.unwrap_or(scene.minimap_size),
            style.min_viewport.unwrap_or(scene.minimap_min_viewport),
            insets,
        )
    });
    // Replacing the override cancels a captured projection. Defer visible panel changes
    // during a minimap drag, but always honor a hidden or collapsed panel.
    if panel.is_some() && engine.minimap_panel_rect().is_some() && engine.is_minimap_dragging() {
        return;
    }
    engine.set_minimap_override(Some(panel), Some(style.inner_padding_px));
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
        theme.drop_attach
    } else if item.selected {
        theme.edge_selected
    } else if item.hovered {
        theme.edge_hover
    } else if item.proxied {
        theme.edge_proxied
    } else {
        theme.edge_label_border
    };
    let font_px = (appearance.chrome.edge_label_font_size * zoom.clamp(0.65, 1.35)).max(8.0);
    let pad_x = (6.5 * zoom.clamp(0.65, 1.35)).max(4.0);
    let pad_y = (2.0 * zoom.clamp(0.65, 1.35)).max(1.5);

    div()
        .px(px(pad_x))
        .py(px(pad_y))
        .rounded(px(appearance.chrome.edge_label_corner_radius))
        .bg(theme.edge_label_bg)
        .border_1()
        .border_color(border)
        .opacity(
            if !attach_target
                && item.emphasis == NodeEmphasis::Dimmed
                && !item.selected
                && !item.hovered
            {
                crate::shared::paint::opacity(appearance.chrome.dimmed_label_opacity)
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
