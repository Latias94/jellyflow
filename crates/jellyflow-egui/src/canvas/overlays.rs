use super::*;
use crate::{MiniMapOverlayPainter, MiniMapPaintContext};
use egui::pos2;
use jellyflow::{PopoverPlacement, place_popover_in_safe_area};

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
        jellyflow::place_overlay_avoiding_panel(safe, size, self.minimap_bounds(), 0., |area| {
            Some(place(area))
        })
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
            let frozen = self.input.captured_minimap && self.engine.captured_button().is_some();
            jellyflow::build_minimap_scene_into(
                target,
                self.engine.view(),
                &frame.presentation,
                frame.viewport_size,
                map,
                options,
                &mut self.minimap_scene,
            );
            let context = MiniMapPaintContext::new(map, projection.rect.min, frozen);
            paint::minimap(
                painter,
                target,
                context,
                &self.minimap_scene,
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
        pass: &mut jellyflow::paint::EdgeLabelPass,
        scratch: &mut jellyflow::paint::EdgeLabelPassScratch,
    ) -> Option<Rect> {
        let mut chrome = jellyflow::paint::CanvasChromeStyle::egui_defaults();
        chrome.bend_handle_radius = self.bend_handle_radius;
        let candidates = pass.prepare_candidates(frame, source, &chrome, scratch);
        let Some(overlay) = callbacks.edge_label.as_mut() else {
            pass.finalize(scratch, hits);
            return None;
        };
        let projection = self.projection;
        let zoom = frame.viewport.zoom;
        let clip = projection.rect.intersect(self.ui.clip_rect());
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
        let mut contexts = Vec::with_capacity(candidates.len());
        for (index, (&item, candidate)) in frame.edge_labels().iter().zip(candidates).enumerate() {
            let edge = source.edge(item.edge);
            let Some((text, _)) = edge.as_ref().and_then(|edge| {
                edge.label_at(item.label_index)
                    .or_else(|| (item.label_index == 0).then_some(("", edge.label_placement)))
            }) else {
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
            candidate.size = ViewSize::new(size.x, size.y);
            contexts.push((index, context));
        }
        pass.resolve_layout(frame, scratch);
        for (index, mut context) in contexts {
            let item = context.item;
            let Some(label_rect) = pass.rect(index) else {
                continue;
            };
            let rect = projection.screen_rect(label_rect);
            context.rect = rect;
            let id = self
                .canvas_id
                .with(("edge-label", item.edge, item.label_index));
            let Some(mut child) = self.overlay_ui(id, rect) else {
                continue;
            };
            let visible = child.clip_rect();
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
            pass.report_feedback(
                index,
                jellyflow::paint::EdgeLabelFeedback::Visible { visual, hit },
            );
        }
        pass.finalize(scratch, hits);
        pass.attach_label_rect
            .map(|rect| projection.screen_rect(rect))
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
                jellyflow::EdgePathRef::Dynamic(_) => frame
                    .edge_plan
                    .path(item, self.engine.view())
                    .map(|path| path.label.point),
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
            .new_child(UiBuilder::new().scope_id(id).max_rect(rect));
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
