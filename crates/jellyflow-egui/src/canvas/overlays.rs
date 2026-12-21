use super::*;
use crate::{MiniMapOverlayPainter, MiniMapPaintContext};
use egui::pos2;
use jellyflow::{
    EdgeLabelCandidate, PopoverPlacement, place_popover_in_safe_area, resolve_edge_label_rects,
};

impl FlowCanvasState {
    /// Clamps a canvas-local overlay origin to the safe area around the minimap.
    pub fn clamp_overlay_pos(&self, pos: ViewPoint, size: ViewSize, margin_px: f32) -> ViewPoint {
        self.place_overlay(size, |safe| {
            safe.clamp_child(ViewRect::new(pos, size), margin_px)
        })
        .map_or(pos, |rect| rect.origin)
    }

    /// Places a canvas-local popover beside the node's current visible rectangle.
    pub fn place_popover_for_node<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        node: NodeId,
        size: ViewSize,
        placement: PopoverPlacement,
        gap_px: f32,
        margin_px: f32,
    ) -> Option<ViewRect> {
        if self.engine.document_key() != Some(source.document_key()) {
            return None;
        }
        let presentation = self.engine.presentation(source);
        let anchor = self
            .engine
            .view()
            .effective_node_rect(node, &presentation)?
            .to_view_rect(self.engine.viewport())?;
        self.place_popover(anchor, size, placement, gap_px, margin_px)
    }

    /// Places a popover around a canvas-local point, flipping sides if needed.
    pub fn place_popover_at_point(
        &self,
        pos: ViewPoint,
        size: ViewSize,
        placement: PopoverPlacement,
        gap_px: f32,
        margin_px: f32,
    ) -> Option<ViewRect> {
        self.place_popover(
            ViewRect::new(pos, ViewSize::default()),
            size,
            placement,
            gap_px,
            margin_px,
        )
    }

    fn place_popover(
        &self,
        anchor: ViewRect,
        size: ViewSize,
        placement: PopoverPlacement,
        gap_px: f32,
        margin_px: f32,
    ) -> Option<ViewRect> {
        self.place_overlay(size, |safe| {
            place_popover_in_safe_area(anchor, size, safe, placement, gap_px, margin_px)
        })
    }

    fn place_overlay(
        &self,
        size: ViewSize,
        place: impl Fn(ViewRect) -> ViewRect,
    ) -> Option<ViewRect> {
        let safe = self.safe_insets().inset_rect(self.camera_size()?)?;
        let preferred = place(safe);
        if !preferred.is_positive_finite() {
            return None;
        }
        let Some(panel) = self
            .minimap_bounds()
            .and_then(|panel| safe.intersect(panel))
            .filter(|panel| preferred.intersects(*panel))
        else {
            return Some(preferred);
        };

        // These strips cover every axis-aligned placement that avoids the panel.
        [
            ViewRect::new(
                safe.origin,
                ViewSize::new(panel.left() - safe.left(), safe.size.height),
            ),
            ViewRect::new(
                ViewPoint::new(panel.right(), safe.top()),
                ViewSize::new(safe.right() - panel.right(), safe.size.height),
            ),
            ViewRect::new(
                safe.origin,
                ViewSize::new(safe.size.width, panel.top() - safe.top()),
            ),
            ViewRect::new(
                ViewPoint::new(safe.left(), panel.bottom()),
                ViewSize::new(safe.size.width, safe.bottom() - panel.bottom()),
            ),
        ]
        .into_iter()
        .filter(|area| area.is_positive_finite())
        .map(place)
        .filter(|rect| {
            rect.is_positive_finite()
                && !rect.intersects(panel)
                && rect.left() >= safe.left()
                && rect.top() >= safe.top()
                && rect.right() <= safe.right()
                && rect.bottom() <= safe.bottom()
        })
        .max_by(|a, b| {
            let fit = |rect: &ViewRect| {
                (rect.size.width / size.width).min(rect.size.height / size.height)
            };
            fit(a).total_cmp(&fit(b)).then_with(|| {
                b.origin
                    .distance_to(preferred.origin)
                    .total_cmp(&a.origin.distance_to(preferred.origin))
            })
        })
        .or(Some(preferred))
    }

    pub(super) fn sync_scene_settings(&mut self, viewport: ViewSize) {
        let scene = self.engine.profile().scene;
        let style = self.appearance.minimap_style;
        let size = style
            .size
            .map(|size| ViewSize::new(size.x, size.y))
            .unwrap_or(scene.minimap_size);
        let min = style
            .min_viewport
            .map(|size| ViewSize::new(size.x, size.y))
            .unwrap_or(scene.minimap_min_viewport);
        let insets = style.insets.or(scene.minimap_insets).or_else(|| {
            scene
                .minimap_margin_px
                .is_finite()
                .then(|| ViewInsets::all(scene.minimap_margin_px))
        });
        let panel = insets.and_then(|insets| {
            resolve_minimap_panel_rect(viewport, self.appearance.minimap, size, min, insets)
        });
        // Freeze only visible-to-visible changes. Removing a panel releases capture
        // before input dispatch, including a release in this very frame.
        if panel.is_some() && self.input.captured_minimap && self.engine.captured_button().is_some()
        {
            return;
        }
        self.engine.set_minimap_override(
            Some(panel),
            Some(self.appearance.minimap_style.inner_padding_px),
        );
    }

    pub(super) fn paint_minimap<T: GraphSource + ?Sized>(
        &mut self,
        painter: &egui::Painter,
        target: &T,
        frame: &FramePlan,
        projection: Projection,
        callbacks: &mut FlowCanvasCallbacks<'_, T>,
        overlay: Option<&mut MiniMapOverlayPainter<'_, T>>,
    ) {
        let minimap = frame.minimap_projection;
        self.minimap_bounds = minimap.map(|map| map.panel_rect);
        if let Some(map) = minimap {
            let mut options = self
                .appearance
                .minimap_options
                .with_safe_insets(self.safe_insets());
            if let Some(show) = self.appearance.minimap_style.show_edges {
                options.show_edges = show;
            }
            let scene = build_minimap_scene(
                target,
                self.engine.view(),
                &frame.presentation,
                frame.viewport_size,
                map,
                options,
            );
            let frozen = self.input.captured_minimap && self.engine.captured_button().is_some();
            let context = MiniMapPaintContext::new(map, projection.rect.min, frozen);
            paint::minimap(
                painter,
                target,
                context,
                scene,
                self.appearance,
                callbacks,
                overlay,
            );
        }
    }
}

impl OverlayPainter<'_> {
    pub(super) fn paint_edge_labels<T: GraphSource + ?Sized>(
        &mut self,
        source: &T,
        frame: &FramePlan,
        callbacks: &mut FlowCanvasCallbacks<'_, T>,
        hits: &mut jellyflow::FrameHits,
    ) -> (paint::LabelBounds, Option<Rect>) {
        let mut bounds = paint::LabelBounds::default();
        let Some(overlay) = callbacks.edge_label.as_mut() else {
            for item in &frame.edge_labels {
                hits.push_label(item.edge, item.label_index, None);
            }
            return (bounds, None);
        };
        let projection = self.projection;
        let zoom = frame.viewport.zoom;
        let viewport = ViewRect::new(ViewPoint::default(), frame.viewport_size);
        let clip = projection.rect.intersect(self.ui.clip_rect());
        let clearance = (self.bend_handle_radius + 6.0)
            .max(self.engine.profile().scene.handle_hit_radius_px + 1.0);
        let bend_handles: FxHashMap<_, _> = frame
            .bend_handles
            .iter()
            .map(|handle| (handle.edge, (handle.screen_pos, clearance)))
            .collect();
        // Resolve once per targeted wire, never by indexing a compacted list of visible pills.
        let target = frame
            .presentation
            .edge_attach_target()
            .and_then(|(edge, slot)| {
                slot?;
                let item = frame
                    .edge_plan
                    .resting_edges
                    .iter()
                    .chain(&frame.edge_plan.elevated_edges)
                    .find(|item| item.authored_edge() == Some(edge))?;
                Some((
                    edge,
                    jellyflow::resolve_edge_visual_state(item, &frame.presentation),
                ))
            });
        let mut contexts = Vec::with_capacity(frame.edge_labels.len());
        let mut candidates = Vec::with_capacity(frame.edge_labels.len());
        for &item in &frame.edge_labels {
            let edge = source.edge(item.edge);
            let Some((text, placement)) = edge.as_ref().and_then(|edge| {
                edge.label_at(item.label_index)
                    .or_else(|| (item.label_index == 0).then_some(("", edge.label_placement)))
            }) else {
                hits.push_label(item.edge, item.label_index, None);
                continue;
            };
            let center = projection.screen(item.screen_pos);
            let attach_target = target.is_some_and(|(id, role)| {
                id == item.edge && role.highlights_label(item.label_index)
            });
            let context = EdgeLabelContext {
                item,
                attach_target,
                zoom,
                rect: Rect::from_center_size(center, Vec2::ZERO),
                text: text.to_owned(),
            };
            let size = overlay.measure(self.ui.painter(), source, &context);
            let dragging = frame
                .presentation
                .dragging_edge_label
                .is_some_and(|drag| drag.edge == item.edge && drag.label_index == item.label_index);
            candidates.push(
                EdgeLabelCandidate::new(item.screen_pos, ViewSize::new(size.x, size.y))
                    .with_bend_handle(bend_handles.get(&item.edge).copied())
                    .with_pinned(dragging || !placement.is_auto()),
            );
            contexts.push(context);
        }
        if candidates.is_empty() {
            return (bounds, None);
        }

        let obstacles: Vec<_> = frame
            .backdrop_nodes
            .iter()
            .chain(&frame.foreground_nodes)
            .filter(|item| !item.is_container || item.container_collapsed)
            .map(NodeLayoutItem::screen_rect)
            .collect();
        let solved = resolve_edge_label_rects(viewport, &candidates, &obstacles);
        let mut attach_rect = None;
        for (mut context, label_rect) in contexts.into_iter().zip(solved) {
            let item = context.item;
            let Some(label_rect) = label_rect else {
                hits.push_label(item.edge, item.label_index, None);
                continue;
            };
            let rect = projection.screen_rect(label_rect);
            context.rect = rect;
            let id = self
                .canvas_id
                .with(("edge-label", item.edge, item.label_index));
            let Some(mut child) = self.overlay_ui(id, rect) else {
                hits.push_label(item.edge, item.label_index, None);
                continue;
            };
            let visible = child.clip_rect();
            let attach_target = context.attach_target;
            // An observer alone must not claim the overlay rectangle.
            let layer = child.layer_id();
            child.style_mut().interaction.selectable_labels = false;
            let before = child
                .ctx()
                .graphics(|g| g.get(layer).map_or(0, |list| list.next_idx().0));
            (overlay.render)(&mut child, source, context);
            let painted = child.ctx().graphics(|g| {
                g.get(layer).is_some_and(|list| {
                    list.all_entries().skip(before).any(|entry| {
                        entry
                            .clip_rect
                            .intersects(entry.shape.visual_bounding_rect())
                    })
                })
            });
            let interactive = self.track_label_widgets(&child);
            if !painted && !interactive {
                hits.push_label(item.edge, item.label_index, None);
                continue;
            }
            let visual = if visible == rect {
                label_rect
            } else {
                projection.local_rect(visible)
            };
            let (_, hit) = jellyflow::clip_hit_rect(
                visual,
                projection.local_rect(clip),
                ViewSize::new(self.label_min_hit_size.x, self.label_min_hit_size.y),
            );
            hits.push_label_with_hit(
                item.edge,
                item.label_index,
                Some(visual),
                hit.is_positive_finite().then_some(hit),
            );
            if attach_target {
                attach_rect = Some(visible);
            }
            bounds.entry(item.edge).or_default().push(visual);
        }
        (bounds, attach_rect)
    }

    // Passive space selects the edge. Only interactive widgets added by the label own clicks.
    fn track_label_widgets(&mut self, child: &Ui) -> bool {
        let clip = child.clip_rect();
        child.ctx().viewport(|viewport| {
            let widgets = &viewport.this_pass.widgets;
            let Some((layer, start)) = widgets.order(child.unique_id()) else {
                return false;
            };
            let Some((_, entries)) = widgets.layers().find(|(id, _)| **id == layer) else {
                return false;
            };
            let mut interactive = false;
            for widget in &entries[start + 1..] {
                let rect = widget.interact_rect.intersect(clip);
                if widget.enabled && widget.sense.interactive() && rect.is_positive() {
                    interactive = true;
                    self.widgets.push(rect, Some(widget.id), None);
                }
            }
            interactive
        })
    }

    /// Once the button occludes its wire, the pointer can no longer hover the wire
    /// directly. Keep its anchor only while the pointer is still inside the button.
    pub(super) fn retain_edge_action(&mut self, frame: &mut FramePlan, pointer: Option<Pos2>) {
        let Some((edge, rect)) = self.edge_action.take() else {
            return;
        };
        if frame.hovered_edge_midpoint.is_none()
            && !frame.presentation.has_active_gesture()
            && pointer.is_some_and(|p| rect.contains(p))
            && let Some(item) = frame
                .edge_plan
                .resting_edges
                .iter()
                .chain(&frame.edge_plan.elevated_edges)
                .find(|item| item.authored_edge() == Some(edge) && !item.proxied)
            && let Some(point) = match &item.path {
                jellyflow::EdgePathRef::Dynamic(path) => path
                    .sample(jellyflow::EdgePathAnchor::Center)
                    .ok()
                    .map(|sample| sample.point),
                jellyflow::EdgePathRef::Cached(id) => self
                    .engine
                    .view()
                    .edge_route(*id)
                    .map(|route| route.geometry_midpoint),
                jellyflow::EdgePathRef::Structural(_) => None,
            }
            && let Some(midpoint) = frame.viewport.screen_point_for_canvas(point)
        {
            frame.hovered_edge_midpoint = Some((edge, midpoint));
        }
    }

    pub(super) fn paint_chrome<T: GraphSource + ?Sized>(
        &mut self,
        source: &T,
        frame: &FramePlan,
        callbacks: &mut FlowCanvasCallbacks<'_, T>,
    ) {
        let projection = self.projection;
        let zoom = frame.viewport.zoom;
        let safe = self.engine.safe_viewport_rect(frame.viewport_size);
        if frame.presentation.has_active_gesture() || !safe.is_positive_finite() {
            return;
        }
        let size = |v: Vec2| ViewSize::new(v.x, v.y);
        if let Some(overlay) = callbacks.selection_overlay.as_mut()
            && let Some(sel_bounds) = frame.selection_screen_bounds
        {
            let selected_nodes: Vec<_> = self
                .engine
                .view()
                .selection()
                .nodes
                .iter()
                .copied()
                .collect();
            if !selected_nodes.is_empty() {
                let bounds = projection.screen_rect(sel_bounds);
                let mut context = SelectionOverlayContext {
                    selected_nodes,
                    bounds,
                    rect: Rect::from_min_size(pos2(bounds.center().x, bounds.top()), Vec2::ZERO),
                    zoom,
                };
                let extent = overlay.measure(self.ui.painter(), source, &context);
                if let Some(panel) =
                    frame.place_selection_overlay(safe, size(extent), self.overlay_margin_px)
                {
                    context.rect = projection.screen_rect(panel);
                    self.paint(
                        "selection-overlay",
                        context.rect,
                        OverlayInput::Canvas(None),
                        source,
                        overlay,
                        context,
                    );
                }
            }
        }
        if let Some(overlay) = callbacks.node_hover_chrome.as_mut()
            && let Some((node, owner_rect)) = frame.hovered_node_rect
            && let Some(item) = frame
                .foreground_nodes
                .iter()
                .chain(&frame.backdrop_nodes)
                .find(|item| item.id == node)
        {
            let mut context = NodeHoverChromeContext {
                item: *item,
                rect: Rect::from_min_size(
                    projection.screen_rect(owner_rect).right_top(),
                    Vec2::ZERO,
                ),
                zoom,
            };
            let extent = overlay.measure(self.ui.painter(), source, &context);
            if let Some((_, _, panel)) =
                frame.place_node_hover_chrome(safe, size(extent), self.overlay_margin_px)
            {
                context.rect = projection.screen_rect(panel);
                self.paint(
                    ("node-hover-chrome", node),
                    context.rect,
                    OverlayInput::Canvas(Some((node, owner_rect))),
                    source,
                    overlay,
                    context,
                );
            }
        }
        if let Some(overlay) = callbacks.edge_hover_action.as_mut()
            && let Some((edge, midpoint)) = frame.hovered_edge_midpoint
            && projection.rect.contains(projection.screen(midpoint))
        {
            let screen_pos = projection.screen(midpoint);
            let mut context = EdgeHoverActionContext {
                edge,
                screen_pos,
                rect: Rect::from_min_size(screen_pos, Vec2::ZERO),
                zoom,
            };
            let extent = overlay.measure(self.ui.painter(), source, &context);
            if let Some((_, _, panel)) = frame.place_edge_hover_action(safe, size(extent)) {
                context.rect = projection.screen_rect(panel);
                *self.edge_action = Some((edge, context.rect));
                self.paint(
                    ("edge-hover-action", edge),
                    context.rect,
                    OverlayInput::Child,
                    source,
                    overlay,
                    context,
                );
            }
        }
    }
}

pub(super) struct OverlayPainter<'a> {
    pub(super) ui: &'a mut Ui,
    pub(super) canvas_id: Id,
    pub(super) projection: Projection,
    pub(super) edge_action: &'a mut Option<(EdgeId, Rect)>,
    pub(super) label_min_hit_size: Vec2,
    pub(super) bend_handle_radius: f32,
    pub(super) overlay_margin_px: f32,
    pub(super) engine: &'a mut CanvasEngine,
    pub(super) widgets: &'a mut WidgetRegions,
}

enum OverlayInput {
    Canvas(Option<(NodeId, jellyflow::ViewRect)>),
    /// Native edge widgets also own input in egui.
    Child,
}

impl OverlayPainter<'_> {
    fn overlay_ui(&mut self, id: Id, rect: Rect) -> Option<Ui> {
        let clip = rect
            .intersect(self.projection.rect)
            .intersect(self.ui.clip_rect());
        if !clip.is_positive() {
            return None;
        }
        let mut child = self
            .ui
            .new_child(UiBuilder::new().id_salt(id).max_rect(rect));
        child.set_clip_rect(clip);
        Some(child)
    }

    fn paint<S: GraphSource + ?Sized, C>(
        &mut self,
        salt: impl egui::AsIdSalt,
        rect: Rect,
        input: OverlayInput,
        source: &S,
        overlay: &mut ScreenOverlay<'_, S, C>,
        context: C,
    ) {
        let id = self.canvas_id.with(salt);
        let Some(mut child) = self.overlay_ui(id, rect) else {
            return;
        };
        let clip = child.clip_rect();
        let owner = match input {
            OverlayInput::Canvas(owner) => owner,
            OverlayInput::Child => {
                self.widgets.push(clip, None, None);
                None
            }
        };
        self.engine.register_overlay(
            OverlayId::new(id.value()),
            self.projection.local_rect(clip),
            owner,
        );
        (overlay.render)(&mut child, source, context);
    }
}

pub(super) fn paint_drag_ghost(
    ui: &Ui,
    response: &Response,
    payload: &ExternalDragPayload,
    pos: Pos2,
    appearance: CanvasAppearance,
) {
    let painter = ui.ctx().layer_painter(egui::LayerId::new(
        Order::Tooltip,
        response.id.with("jellyflow-external-drag-ghost"),
    ));
    let galley = painter.layout_no_wrap(
        payload.title.clone(),
        FontId::proportional(11.5),
        Color32::WHITE,
    );
    let origin = pos + vec2(14.0, 14.0);
    let rect = Rect::from_min_size(origin, galley.size() + vec2(18.0, 10.0));
    painter.rect(
        rect,
        6,
        Color32::from_rgba_unmultiplied(30, 42, 66, 232),
        Stroke::new(1.2, appearance.theme.accent),
        StrokeKind::Inside,
    );
    painter.galley(origin + vec2(9.0, 5.0), galley, Color32::WHITE);
}
