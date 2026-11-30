use std::rc::Rc;

use jellyflow::{NodeId, NodeLayer, NodeLayoutItem, RenderLayoutOptions, ViewSize};
use open_gpui::accesskit::Role;
use open_gpui::{
    AnyElement, AnyView, Context, InteractiveElement, IntoElement, MouseButton, MouseDownEvent,
    ParentElement, Point, Render, ScrollWheelIntent, Size, StatefulInteractiveElement, Styled,
    SubtreeClipExt, SubtreePresentation, SubtreePresentationExt, SubtreeTransform,
    SubtreeTransformExt, SubtreeTransformOrigin, TargetedEvent, Window, div, px,
};

use crate::controls::render_controls_overlay;
use crate::minimap::render_minimap_overlay;
use crate::node::{NodeContext, NodeFrameElement, NodeSelectHandler};
use crate::port::port_hit_layout_size;
use crate::scene::{GeometryFlushElement, render_edge_layer, render_grid_layer, render_overlay};

use super::{
    CanvasDataSource, GraphCanvas,
    chrome::{
        render_edge_bend_handles, render_reconnect_knobs, render_rejection_badge,
        render_resize_handles,
    },
};

impl<S: CanvasDataSource + 'static> Render for GraphCanvas<S> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pointer_capture = *self
            .pointer_capture
            .get_or_insert_with(|| window.new_pointer_capture_handle());
        if self.minimap.is_some() && self.minimap_capture.is_none() {
            self.minimap_capture = Some(window.new_pointer_capture_handle());
        }
        self.observe_window(window, cx);
        self.schedule_tick(window, cx);

        let theme = self.theme_provider.resolve_in_render(window, cx);
        let theme = self.apply_background_variant(theme);
        self.resolved_theme = theme;
        self.sync_from_source(cx);

        let viewport = self.viewport();
        let measured = self.geometry.begin_frame(viewport);
        let viewport_size = if measured.is_positive_finite() {
            measured
        } else {
            let size = window.viewport_size();
            ViewSize::new(size.width.as_f32(), size.height.as_f32())
        };
        // Phase A mounts retained views and positions screen-space elements. The barrier below
        // resolves the painted paths after those views have registered their measurements.
        let (plan, presentation) = {
            let source = self.source.read(cx);
            let mut view = self.view.borrow_mut();
            view.set_min_measured_port_hit_size(Some(port_hit_layout_size(
                theme.port_hit_diameter,
                viewport.zoom,
            )));
            let presentation = self
                .session
                .borrow()
                .controller()
                .presentation(source, &view);
            let plan = view.build_render_layout_plan(
                source,
                &presentation,
                &source.policy(),
                RenderLayoutOptions {
                    viewport_size,
                    include_unmeasured_offscreen: self.fit_on_first_frame.get(),
                    overview_zoom_threshold: self.overview_zoom_threshold,
                    include_unlabeled_edge_labels: self.slots.edge_label.is_some(),
                    ..RenderLayoutOptions::default()
                },
            );
            (plan, presentation)
        };

        let toolbar = self.mount_node_toolbar(&plan, &presentation, viewport_size, cx);
        let has_element_chrome = plan.has_edge_chrome() || toolbar.is_some();
        let select_weak = cx.weak_entity();
        let on_select: NodeSelectHandler = Rc::new(move |id, _, mods, window, cx| {
            if let Some(canvas) = select_weak.upgrade() {
                canvas.update(cx, |this, cx| {
                    this.handle_node_select_only(id, mods, window, cx)
                });
            }
        });
        let transform = if (viewport.zoom - 1.0).abs() > 1e-4 {
            SubtreeTransform::try_new(
                Size::new(viewport.zoom, viewport.zoom),
                Point::default(),
                SubtreeTransformOrigin::TOP_LEFT,
            )
            .ok()
        } else {
            None
        };
        let backdrop: Vec<_> = plan
            .backdrop_nodes
            .into_iter()
            .filter_map(|item| {
                self.mount_node(item, plan.overview_mode, transform, &on_select, window, cx)
            })
            .collect();
        let foreground: Vec<_> = plan
            .foreground_nodes
            .into_iter()
            .chain(plan.measure_only_nodes)
            .filter_map(|item| {
                self.mount_node(item, plan.overview_mode, transform, &on_select, window, cx)
            })
            .collect();

        let grid = render_grid_layer(
            Rc::clone(&self.view),
            self.geometry.clone(),
            Rc::clone(&self.grid_cache),
            theme,
        );
        let edges = |elevated| {
            render_edge_layer(
                self.source.clone(),
                Rc::clone(&self.view),
                Rc::clone(&self.frame_scene),
                Rc::clone(&self.edge_cache),
                self.edge_style.clone(),
                theme,
                elevated,
            )
        };
        let flush = GeometryFlushElement {
            source: self.source.clone(),
            view: Rc::clone(&self.view),
            session: Rc::clone(&self.session),
            bridge: self.geometry.clone(),
            frame_scene: Rc::clone(&self.frame_scene),
            fit_on_first_frame: Rc::clone(&self.fit_on_first_frame),
            has_element_chrome,
            canvas_weak: cx.weak_entity(),
        };
        let overlay = render_overlay(
            cx.weak_entity(),
            Rc::clone(&self.session),
            pointer_capture,
            Rc::clone(&self.frame_scene),
            Rc::clone(&self.view),
            theme,
            self.slots.connection_style.clone(),
        );
        let labels = self.mount_edge_labels(plan.edge_labels, viewport.zoom, cx);
        let resize = render_resize_handles(plan.resize_handles, theme, cx.weak_entity());
        let reconnect = render_reconnect_knobs(plan.reconnect_knobs, theme, cx.weak_entity());
        let bend = render_edge_bend_handles(plan.bend_handles, theme, cx.weak_entity());

        let scroll_weak = cx.weak_entity();
        let mut root = div()
            .id("jellyflow-canvas")
            .relative()
            .size_full()
            .bg(theme.background)
            .track_focus(self.focus.handle())
            .track_pointer_capture(&pointer_capture)
            .capture_any_mouse_down(cx.listener(Self::capture_mouse_down))
            .on_any_mouse_down(cx.listener(Self::handle_canvas_mouse_down))
            .on_scroll(move |ev, window, cx| {
                let Some(canvas) = scroll_weak.upgrade() else {
                    return ScrollWheelIntent::allow_default();
                };
                let ev = ev.window_event();
                canvas.update(cx, |this, cx| {
                    this.handle_scroll(ev.delta, ev.position, ev.modifiers, window, cx)
                })
            })
            .on_pinch(cx.listener(Self::handle_pinch))
            .on_key_down(cx.listener(Self::handle_key_down))
            .on_key_up(cx.listener(|this, event, _, _| this.handle_key_up(event)))
            .child(grid)
            .children(self.mount_background(viewport_size, cx))
            .children(backdrop)
            .child(edges(false))
            .children(foreground)
            .child(flush)
            .child(edges(true))
            .child(overlay)
            .children(labels)
            .children(resize)
            .children(reconnect)
            .children(bend)
            .children(toolbar);

        if let Some(badge) = render_rejection_badge(&presentation, viewport, theme) {
            root = root.child(badge);
        }
        if let Some(config) = self.minimap {
            root = root.child(render_minimap_overlay(
                self.source.clone(),
                Rc::clone(&self.view),
                Rc::clone(&self.frame_scene),
                self.geometry.clone(),
                cx.weak_entity(),
                theme,
                config,
                Rc::clone(&self.minimap_drag),
                self.minimap_capture,
            ));
        }
        if let Some(config) = self.controls {
            root = root.child(render_controls_overlay(
                cx.weak_entity(),
                viewport.zoom,
                theme,
                config,
            ));
        }
        root.children(self.mount_hud_overlays(viewport_size, cx))
            .clip_to_border_box()
    }
}

impl<S: CanvasDataSource + 'static> GraphCanvas<S> {
    fn observe_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.blur_subscription.is_none() {
            self.blur_subscription =
                Some(cx.on_blur(self.focus.handle(), window, Self::handle_pointer_cancel));
        }
        if self.activation_subscription.is_none() {
            self.activation_subscription =
                Some(cx.observe_window_activation(window, |this, window, cx| {
                    if !window.is_window_active() {
                        this.handle_pointer_cancel(window, cx);
                        this.handle_pointer_leave(cx);
                    }
                }));
        }
        if self.appearance_subscription.is_none() {
            self.appearance_subscription =
                Some(cx.observe_window_appearance(window, |_, _, cx| cx.notify()));
        }
    }

    fn node_view(
        &mut self,
        node_id: NodeId,
        kind: &str,
        retain: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyView> {
        if let Some((existing_kind, view)) = self.mounted_nodes.get(&node_id)
            && existing_kind == kind
        {
            return Some(view.clone());
        }
        let def = self.registry.get(kind)?;
        let ctx = NodeContext::new(
            node_id,
            kind.to_owned(),
            self.source.clone(),
            cx.weak_entity(),
        );
        let view = def.create_view(ctx, window, cx);
        if retain {
            self.mounted_nodes
                .insert(node_id, (kind.to_owned(), view.clone()));
        }
        Some(view)
    }

    fn mount_node(
        &mut self,
        item: NodeLayoutItem,
        overview: bool,
        transform: Option<SubtreeTransform>,
        on_select: &NodeSelectHandler,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let kind = self.source.read(cx).node(item.id)?.kind.into_owned();
        let theme = self.resolved_theme;
        let measure_only = item.layer == NodeLayer::MeasureOnly;
        let inner = if overview {
            self.overview_card(item, &kind, cx)
        } else if let Some(view) = self.node_view(item.id, &kind, !measure_only, window, cx) {
            view.into_any_element()
        } else {
            div()
                .p(px(10.0))
                .rounded(px(theme.node_radius))
                .bg(theme.node_bg)
                .border_1()
                .border_color(theme.edge_preview_invalid)
                .text_xs()
                .text_color(theme.node_title)
                .child(format!("Unregistered node: {kind}"))
                .into_any_element()
        };
        let inner = if measure_only {
            inner
                .with_subtree_presentation(SubtreePresentation::Hidden)
                .into_any_element()
        } else {
            inner
        };
        let raw = item.id.as_u128();
        let mut framed = div()
            .id(("jellyflow-node", (raw as u64) ^ ((raw >> 64) as u64)))
            .relative()
            .child(NodeFrameElement::new(
                item.id,
                item.canonical_pos,
                item.origin,
                overview || measure_only,
                item.layer != NodeLayer::Foreground,
                self.geometry.clone(),
                Rc::clone(on_select),
                inner,
            ));
        if !measure_only {
            let title = self
                .registry
                .get(&kind)
                .map_or(kind.as_str(), |def| def.title.as_str());
            framed = framed
                .role(Role::Group)
                .aria_label(title.to_owned())
                .aria_selected(item.selected);
        }
        if let Some(size) = item.explicit_size {
            framed = framed.w(px(size.width)).h(px(size.height));
        }
        let element = if measure_only {
            div().absolute().left_0().top_0().child(framed)
        } else {
            let positioned = div()
                .absolute()
                .left(px(item.screen_top_left.x))
                .top(px(item.screen_top_left.y));
            if let Some(transform) = transform {
                positioned.child(framed.with_subtree_transform(transform))
            } else {
                positioned.child(framed)
            }
        };
        Some(element.into_any_element())
    }

    fn overview_card(
        &self,
        item: NodeLayoutItem,
        kind: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.resolved_theme;
        let title = self
            .registry
            .get(kind)
            .map_or(kind, |def| def.title.as_str())
            .to_owned();
        let on_drag = cx.listener(
            move |this, ev: &TargetedEvent<MouseDownEvent>, window, cx| {
                let ev = ev.window_event();
                cx.stop_propagation();
                this.handle_node_drag_mouse_down(item.id, ev.position, ev.modifiers, window, cx);
            },
        );
        let card = div()
            .w(px(item.known_size.width))
            .h(px(item.known_size.height))
            .rounded(px(theme.node_radius))
            .border_2()
            .border_color(if item.selected {
                theme.node_selected_border
            } else {
                theme.node_border
            })
            .flex()
            .text_sm()
            .text_color(theme.node_title);
        if item.layer == NodeLayer::Backdrop {
            card.flex_col()
                .bg(theme.node_header_bg.opacity(0.35))
                .child(
                    div()
                        .px(px(10.0))
                        .py(px(6.0))
                        .cursor_grab()
                        .on_mouse_down(MouseButton::Left, on_drag)
                        .child(title),
                )
                .into_any_element()
        } else {
            card.bg(theme.node_header_bg)
                .items_center()
                .justify_center()
                .cursor_grab()
                .on_mouse_down(MouseButton::Left, on_drag)
                .child(title)
                .into_any_element()
        }
    }
}
