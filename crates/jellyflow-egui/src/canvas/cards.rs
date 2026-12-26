use super::*;

pub(super) struct CardRenderer<'a> {
    pub(super) hits: &'a RefCell<jellyflow::FrameHits>,
    pub(super) engine: &'a CanvasEngine,
    pub(super) lock_simplified: bool,
    pub(super) accessibility: &'a a11y::Accessibility<'a>,
    pub(super) editor: &'a std::cell::Cell<Option<Id>>,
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
        let init_size = vec2(item.screen_size.width, item.screen_size.height);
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
            is_camera_active: self.engine.is_camera_active(),
            is_viewport_settling: self.engine.is_viewport_settling(),
            formatter: self.accessibility.formatter,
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
            chrome_hint: Default::default(),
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
        let locked = self.lock_simplified && item.lod != NodeLod::Full;
        let extent = |axis, known: f32, available: f32| {
            if locked {
                return (known, known);
            }
            if !canonical {
                return (0., known);
            }
            match axis {
                AxisSize::Fixed { .. } => (known, known),
                AxisSize::Range { min, max } => {
                    let min = min.unwrap_or_default().max(0.) * zoom;
                    let max = max.map_or(available.max(known), |limit| limit * zoom);
                    (min, max.max(min))
                }
                _ => (0., available.max(known)),
            }
        };
        let (min_w, max_w) = extent(item.sizing.width, init_size.x, projection.rect.width());
        let (min_h, max_h) = extent(item.sizing.height, init_size.y, projection.rect.height());
        let mut builder = UiBuilder::new()
            .scope_id(self.canvas_id.with(("node", item.id, sizing_pass)))
            .max_rect(Rect::from_min_size(origin, vec2(max_w, max_h)));
        if sizing_pass {
            builder = builder.sizing_pass().invisible();
        }
        let mut clip_rect = projection.rect.intersect(ui.clip_rect());
        if locked || item.container_collapsed || item.zoom_measurement_frozen {
            // Layout bounds are a hint. Clip native overflow to the displayed card.
            clip_rect = clip_rect.intersect(node_rect);
        }
        let mut child_ui = ui.new_child(builder);
        child_ui.set_min_size(vec2(min_w, min_h));
        let spacing = child_ui.spacing_mut();
        spacing.item_spacing *= zoom;
        spacing.button_padding *= zoom;
        spacing.interact_size *= zoom;
        spacing.indent *= zoom;
        child_ui.set_clip_rect(clip_rect);
        let track_edit = ctx.editing && !sizing_pass;
        let before = track_edit.then(|| ui.memory(|m| m.focused())).flatten();
        (callbacks.node)(&mut child_ui, source, &mut ctx);
        if track_edit
            && let Some(id) = ui.memory(|m| m.focused())
            && (Some(id) != before || ctx.widgets.owns(id))
        {
            self.editor.set(Some(id));
        }
        let used = child_ui.min_rect();
        let child_id = child_ui.unique_id();
        drop(child_ui);

        if let Some(widgets) = widgets {
            if ctx.chrome_hint.corner_radius.is_some() {
                self.hits
                    .borrow_mut()
                    .set_node_chrome_hint(item.id, ctx.chrome_hint);
            }
            widgets.extend_clipped(ctx.widgets, clip_rect);
            self.accessibility
                .describe_card(ui, child_id, item, ctx.accessible_label, source);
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
                hull_top_left: frame.container_hull(item.id).and_then(|hull| {
                    frame
                        .viewport
                        .screen_point_for_canvas(hull.top_left_anchor())
                }),
                hull_top_right: frame
                    .container_hull(item.id)
                    .and_then(|hull| projection.canvas(hull.top_right_anchor())),
            };
            adorn(
                target,
                &context,
                &mut NodeAdornments {
                    role: Default::default(),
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
