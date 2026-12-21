use super::*;

pub(super) struct CardRenderer<'a> {
    pub(super) engine: &'a CanvasEngine,
    pub(super) presentation: &'a InteractionPresentation,
    pub(super) projection: Projection,
    pub(super) is_viewport_moving: bool,
    pub(super) motion_kind: jellyflow::ViewportMotionKind,
    pub(super) settled_zoom: f32,
    pub(super) suppress_text: bool,
    pub(super) canvas_id: Id,
}

impl CardRenderer<'_> {
    pub(super) fn render<T: GraphCommandTarget + ?Sized>(
        &self,
        ui: &mut Ui,
        source: &T,
        item: &NodeLayoutItem,
        callbacks: &mut FlowCanvasCallbacks<'_, T>,
        widgets: Option<&mut WidgetRegions>,
    ) -> Option<NodeMeasurement> {
        let sizing_pass = widgets.is_none();
        let projection = self.projection;
        let origin = projection.screen(item.screen_top_left);
        let init_size = vec2(
            item.screen_size.width.max(1.0),
            item.screen_size.height.max(1.0),
        );
        let node_rect = Rect::from_min_size(origin, init_size);
        let zoom = projection.viewport.zoom.max(0.001);
        let compatibility = |port| self.engine.port_compatibility(source, port);
        let mut ctx = NodeRenderContext {
            item: *item,
            zoom,
            viewport: projection.viewport,
            rect: node_rect,
            hovered_connect_side: match self.presentation.hovered_target {
                HitTarget::Connect(node, side) if node == item.id => Some(side),
                _ => None,
            },
            hovered_port: self
                .presentation
                .hovered_port
                .filter(|_| self.presentation.hovered_node == Some(item.id)),
            is_connection_target: self
                .presentation
                .connection_preview
                .as_ref()
                .and_then(|wire| wire.target.as_ref())
                .is_some_and(|(end, _)| end.node == item.id),
            editing: self.engine.editing_node() == Some(item.id),
            is_dragged: self.presentation.dragging_nodes.contains(&item.id),
            is_drag_root: self.presentation.drag_roots.contains(&item.id),
            is_viewport_moving: self.is_viewport_moving,
            is_zooming: self.motion_kind == jellyflow::ViewportMotionKind::Zooming,
            is_panning: self.motion_kind == jellyflow::ViewportMotionKind::Panning,
            settled_zoom: self.settled_zoom,
            selected_count: self.engine.view().selection().nodes.len(),
            drop_intent: self
                .presentation
                .drop_preview
                .filter(|preview| preview.target_node == Some(item.id))
                .map(|preview| preview.intent),
            active_connection: self.presentation.connection_preview.as_ref(),
            suppress_text: self.suppress_text,
            ports: PortMeasurement::Empty,
            widgets: WidgetRegions::default(),
            accessible_label: None,
            port_enabled: &|port| {
                item.lod != NodeLod::Overview
                    && !source.policy().is_read_only()
                    && matches!(
                        self.engine.tool_mode(),
                        ToolMode::Select | ToolMode::Connect
                    )
                    && source.port(port).is_some_and(|p| p.node == item.id)
            },
            compatibility: &compatibility,
        };
        let canonical = item.accepts_canonical_measurement();
        let extent = |axis, known: f32, available: f32| {
            if matches!(axis, AxisSize::Fixed { .. }) || !canonical {
                known
            } else {
                available.max(known)
            }
        };
        let child_rect = Rect::from_min_size(
            origin,
            vec2(
                extent(item.sizing.width, init_size.x, projection.rect.width()),
                extent(item.sizing.height, init_size.y, projection.rect.height()),
            ),
        );
        let mut builder = UiBuilder::new()
            .id_salt(self.canvas_id.with(("node", item.id, sizing_pass)))
            .max_rect(child_rect);
        if sizing_pass {
            builder = builder.sizing_pass().invisible();
        }
        let mut clip_rect = projection.rect.intersect(ui.clip_rect());
        if item.container_collapsed || item.zoom_measurement_frozen {
            // Egui's layout bounds are a hint. Keep overflowing native content inside collapsed headers
            // and frozen zoom-pass cards (matching GPUI's overflow_hidden wrapper).
            clip_rect = clip_rect.intersect(node_rect);
        }
        let mut child_ui = ui.new_child(builder);
        let spacing = child_ui.spacing_mut();
        spacing.item_spacing *= zoom;
        spacing.button_padding *= zoom;
        spacing.interact_size *= zoom;
        spacing.indent *= zoom;
        child_ui.set_clip_rect(clip_rect);
        (callbacks.node)(&mut child_ui, source, &mut ctx);
        let used = child_ui.min_rect();
        let child_id = child_ui.unique_id();
        drop(child_ui);

        if let Some(widgets) = widgets {
            widgets.extend_clipped(ctx.widgets, clip_rect);
            a11y::describe_card(ui, child_id, item, ctx.accessible_label);
        }
        if !canonical {
            return None;
        }
        let measure = |axis: AxisSize, used: f32| {
            axis.fixed_value().unwrap_or_else(|| (used / zoom).max(1.0))
        };
        let size = CanvasSize::new(
            measure(item.sizing.width, used.width()),
            measure(item.sizing.height, used.height()),
        );
        size.is_positive_finite()
            .then_some(NodeMeasurement::new(item.id, size, ctx.ports))
    }
}

pub(super) fn adornments<T: GraphSource + ?Sized>(
    target: &T,
    frame: &FramePlan,
    projection: Projection,
    callbacks: &mut FlowCanvasCallbacks<'_, T>,
    hits: &mut jellyflow::FrameHits,
    clip: Rect,
    min_hit_size: Vec2,
) -> (Vec<Shape>, Vec<Shape>) {
    let mut backdrop = Vec::new();
    let mut foreground = Vec::new();
    if let Some(adorn) = callbacks.node_adornments.as_mut() {
        for &item in frame.backdrop_nodes.iter().chain(&frame.foreground_nodes) {
            let context = NodeAdornmentContext {
                item,
                zoom: frame.viewport.zoom,
                viewport: frame.viewport,
                node_rect: projection.screen_rect(item.screen_rect()),
                hovered_slot: frame.hovered_adornment_slot(item.id),
                hull_top_right: frame
                    .container_hull(item.id)
                    .and_then(|hull| projection.canvas(hull.top_right_anchor())),
            };
            adorn(
                target,
                &context,
                &mut NodeAdornments {
                    item,
                    projection,
                    backdrop: &mut backdrop,
                    foreground: &mut foreground,
                    hits,
                    clip,
                    min_hit_size,
                },
            );
        }
    }
    (backdrop, foreground)
}
