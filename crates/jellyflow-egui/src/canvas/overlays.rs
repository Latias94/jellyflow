use super::*;
use crate::{MiniMapOverlayPainter, MiniMapPaintContext};
use egui::pos2;
use jellyflow::PopoverPlacement;

impl FlowCanvasState {
    /// Read the last published placement, including dock requests omitted from paint.
    pub fn overlay_placement(
        &self,
        document: jellyflow::DocumentKey,
        kind: jellyflow::OverlayKind,
    ) -> Option<jellyflow::OverlayPlacementOutcome> {
        self.frame_buffers
            .as_ref()?
            .memory
            .for_focus(self.engine.view().focus_root())
            .outcome(document, kind)
    }

    /// Clamp the overlay inside the safe area around HUD panels and the minimap.
    pub fn clamp_overlay_pos(&self, pos: ViewPoint, size: ViewSize, margin_px: f32) -> ViewPoint {
        let Some(viewport_size) = self.camera_size() else {
            return pos;
        };
        self.engine
            .clamp_overlay_pos(viewport_size, pos, size, margin_px)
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
        self.engine.place_popover_for_node(
            source,
            node,
            self.camera_size()?,
            size,
            placement,
            gap_px,
            margin_px,
        )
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
        self.engine.place_popover_at_point(
            self.camera_size()?,
            pos,
            size,
            placement,
            gap_px,
            margin_px,
        )
    }

    pub(super) fn sync_scene_settings(&mut self, viewport: ViewSize) {
        self.engine.sync_minimap_override(
            viewport,
            self.appearance.minimap,
            &self.appearance.minimap_style,
        );
    }

    pub(super) fn sync_scene_settings_if_known(&mut self) -> bool {
        if let Some(size) = self.camera_size().or_else(|| {
            let size = self.engine.viewport_size();
            size.is_positive_finite().then_some(size)
        }) {
            self.sync_scene_settings(size);
            true
        } else {
            false
        }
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
            options.show_edges = self
                .appearance
                .minimap_style
                .show_edges_or(options.show_edges);
            let frozen = self.engine.is_minimap_dragging();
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
        let (attach_target, candidates) =
            pass.prepare_candidates_with_attach(frame, source, &self.chrome, scratch);
        let Some(overlay) = callbacks.edge_label.as_mut() else {
            pass.finalize(scratch, hits);
            return None;
        };
        let projection = self.projection;
        let zoom = frame.viewport.zoom;
        let clip = projection.rect.intersect(self.ui.clip_rect());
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
            let context = EdgeLabelContext {
                item,
                attach_target: attach_target == Some((item.edge, item.label_index)),
                zoom,
                rect: Rect::from_center_size(center, Vec2::ZERO),
                text: text.to_owned(),
            };
            let size = overlay.measure(self.ui.painter(), source, &context);
            candidate.size = ViewSize::new(size.x, size.y);
            contexts.push((index, context));
        }
        pass.resolve_layout_with_hits(frame, hits, scratch);
        for (index, mut context) in contexts {
            context.attach_target = pass.is_attach_target(index);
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

    pub(super) fn measure_and_place_chrome<T: GraphSource + ?Sized>(
        &mut self,
        source: &T,
        frame: &FramePlan,
        callbacks: &mut FlowCanvasCallbacks<'_, T>,
        hits: &jellyflow::FrameHits,
        memory: &jellyflow::OverlayPlacementMemory,
        scratch: &mut jellyflow::PlacementScratch,
    ) -> MeasuredChrome {
        let document = source.document_key();
        let root = self.engine.view().focus_root();
        let memory = memory.for_focus(root);
        let mut measured = MeasuredChrome {
            pending: jellyflow::OverlayPlacementMemory::in_focus(document, root),
            ..Default::default()
        };
        let projection = self.projection;
        let zoom = frame.viewport.zoom;
        let safe = self.engine.safe_viewport_rect(frame.viewport_size);
        if frame.presentation.has_active_gesture() || !safe.is_positive_finite() {
            return measured;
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
                let kind = jellyflow::OverlayKind::selection(&selected_nodes);
                let mut context = SelectionOverlayContext {
                    placement: None,
                    selected_nodes,
                    bounds,
                    rect: Rect::from_min_size(pos2(bounds.center().x, bounds.top()), Vec2::ZERO),
                    zoom,
                };
                let extent = overlay.measure(self.ui.painter(), source, &context);
                if let Some(outcome) = frame.place_selection_overlay_avoiding(
                    safe,
                    size(extent),
                    self.overlay_margin_px,
                    memory.previous(document, kind),
                    hits,
                    measured.pending.placed(),
                    scratch,
                ) && let Some(panel) = measured.pending.record(kind, outcome)
                {
                    context.placement = Some(outcome);
                    context.rect = projection.screen_rect(panel);
                    measured.selection = Some(context);
                }
            }
        }
        if let Some(overlay) = callbacks.node_hover_chrome.as_mut()
            && let Some((node, owner_rect)) = frame.hovered_node_rect
            && let Some(item) = frame
                .foreground_nodes
                .iter()
                .chain(&frame.backdrop_nodes)
                .find(|item| item.id == node && item.accepts_adornments())
        {
            let kind = jellyflow::OverlayKind::NodeHover(node);
            let mut context = NodeHoverChromeContext {
                placement: None,
                item: *item,
                rect: Rect::from_min_size(
                    projection.screen_rect(owner_rect).right_top(),
                    Vec2::ZERO,
                ),
                zoom,
            };
            let extent = overlay.measure(self.ui.painter(), source, &context);
            if let Some((_, _, outcome)) = frame.place_node_hover_chrome_avoiding(
                safe,
                size(extent),
                self.overlay_margin_px,
                memory.previous(document, kind),
                hits,
                measured.pending.placed(),
                scratch,
            ) && let Some(panel) = measured.pending.record(kind, outcome)
            {
                context.placement = Some(outcome);
                context.rect = projection.screen_rect(panel);
                measured.node = Some((context, owner_rect));
            }
        }
        if let Some(overlay) = callbacks.edge_hover_action.as_mut()
            && let Some((edge, midpoint)) = frame.hovered_edge_midpoint
            && projection.rect.contains(projection.screen(midpoint))
        {
            let screen_pos = projection.screen(midpoint);
            let kind = jellyflow::OverlayKind::EdgeHover(edge);
            let mut context = EdgeHoverActionContext {
                placement: None,
                edge,
                screen_pos,
                rect: Rect::from_min_size(screen_pos, Vec2::ZERO),
                zoom,
            };
            let extent = overlay.measure(self.ui.painter(), source, &context);
            if let Some((_, _, outcome)) = frame.place_edge_hover_action_avoiding(
                safe,
                size(extent),
                memory.previous(document, kind),
                hits,
                measured.pending.placed(),
                scratch,
            ) && let Some(panel) = measured.pending.record(kind, outcome)
            {
                context.placement = Some(outcome);
                context.rect = projection.screen_rect(panel);
                measured.edge = Some(context);
            }
        }
        measured
    }
    pub(super) fn paint_chrome<T: GraphSource + ?Sized>(
        &mut self,
        source: &T,
        frame: &FramePlan,
        callbacks: &mut FlowCanvasCallbacks<'_, T>,
        measured: MeasuredChrome,
    ) {
        if let (Some(overlay), Some(context)) =
            (callbacks.selection_overlay.as_mut(), measured.selection)
        {
            self.paint(
                "selection-overlay",
                context.rect,
                OverlayInput::None,
                source,
                overlay,
                context,
            );
        }
        if let (Some(overlay), Some((context, owner_rect))) =
            (callbacks.node_hover_chrome.as_mut(), measured.node)
            && frame.hovered_node_rect == Some((context.item.id, owner_rect))
        {
            let node = context.item.id;
            self.paint(
                ("node-hover-chrome", node),
                context.rect,
                OverlayInput::Node(node, owner_rect),
                source,
                overlay,
                context,
            );
        }
        if let (Some(overlay), Some(context)) =
            (callbacks.edge_hover_action.as_mut(), measured.edge)
            && frame
                .hovered_edge_midpoint
                .is_some_and(|(id, _)| id == context.edge)
        {
            self.paint(
                ("edge-hover-action", context.edge),
                context.rect,
                OverlayInput::Edge(context.edge),
                source,
                overlay,
                context,
            );
        }
    }
}
#[derive(Default)]
pub(super) struct MeasuredChrome {
    pub(super) pending: jellyflow::OverlayPlacementMemory,
    selection: Option<SelectionOverlayContext>,
    node: Option<(NodeHoverChromeContext, ViewRect)>,
    edge: Option<EdgeHoverActionContext>,
}

pub(super) struct OverlayPainter<'a> {
    pub(super) ui: &'a mut Ui,
    pub(super) canvas_id: Id,
    pub(super) projection: Projection,
    pub(super) chrome: jellyflow::CanvasChromeStyle,
    pub(super) label_min_hit_size: Vec2,
    pub(super) overlay_margin_px: f32,
    pub(super) engine: &'a mut CanvasEngine,
    pub(super) widgets: &'a mut WidgetRegions,
}

enum OverlayInput {
    None,
    Node(NodeId, ViewRect),
    /// Edge-owned overlays keep `hovered_edge` active and let egui widgets own clicks.
    Edge(EdgeId),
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
        let bounds = self.projection.local_rect(clip);
        let overlay_id = OverlayId::new(id.value());
        match input {
            OverlayInput::None => self.engine.register_overlay(overlay_id, bounds, None),
            OverlayInput::Node(node, owner_rect) => {
                self.engine
                    .register_overlay(overlay_id, bounds, Some((node, owner_rect)));
            }
            OverlayInput::Edge(edge) => {
                self.widgets.push(clip, None, None);
                self.engine.register_edge_overlay(overlay_id, bounds, edge);
            }
        }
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
