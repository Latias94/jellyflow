use super::*;

impl FlowCanvasState {
    /// Configures the quiescence delay before [`FlowCanvasResponse::viewport_settled`] fires after
    /// wheel, pinch, or viewport-resize bursts. Continuous pan drags, minimap drags, smooth camera
    /// animations, and immediate programmatic camera moves settle at 0ms regardless of this delay.
    /// Defaults to 150ms. Passing `Duration::ZERO` disables debouncing.
    #[must_use]
    pub fn with_viewport_settle_delay(mut self, delay: Duration) -> Self {
        self.set_viewport_settle_delay(delay);
        self
    }

    /// Updates the debounce delay used for wheel, pinch, and viewport-resize settle notifications.
    pub fn set_viewport_settle_delay(&mut self, delay: Duration) {
        self.settle_delay = delay;
        self.settle.set_delay_secs(delay.as_secs_f32());
    }

    /// Returns the debounce delay used for wheel, pinch, and viewport-resize settle notifications.
    #[must_use]
    pub const fn viewport_settle_delay(&self) -> Duration {
        self.settle_delay
    }

    /// `true` while the camera is actively panning, animating, auto-panning, or within the
    /// post-wheel/pinch/resize settle debounce window.
    #[must_use]
    pub fn is_viewport_moving(&self) -> bool {
        self.engine.is_viewport_moving() || self.settle.is_pending()
    }

    #[must_use]
    pub fn can_navigate_back(&self) -> bool {
        self.engine.can_navigate_back()
    }

    #[must_use]
    pub fn can_navigate_forward(&self) -> bool {
        self.engine.can_navigate_forward()
    }

    pub fn navigate_to(
        &mut self,
        target: ViewportTransform,
        transition: Option<ViewportTransition>,
    ) {
        self.sync_reduce_motion();
        let effects = self.engine.navigate_to(target, transition);
        self.queue_camera_effects(effects);
    }

    pub fn navigate_back(&mut self, transition: Option<ViewportTransition>) -> bool {
        self.sync_reduce_motion();
        let can_navigate = self.engine.can_navigate_back();
        let effects = self.engine.navigate_back(transition);
        self.queue_camera_effects(effects);
        can_navigate
    }

    pub fn navigate_forward(&mut self, transition: Option<ViewportTransition>) -> bool {
        self.sync_reduce_motion();
        let can_navigate = self.engine.can_navigate_forward();
        let effects = self.engine.navigate_forward(transition);
        self.queue_camera_effects(effects);
        can_navigate
    }

    #[must_use]
    pub fn capture_bookmark(&self, name: impl Into<String>) -> ViewportBookmark {
        self.engine.capture_bookmark(name)
    }

    /// Save or replace a named camera and focus root in the engine's view.
    pub fn save_bookmark(&mut self, name: impl Into<String>) {
        self.engine.save_bookmark(name);
    }

    pub fn remove_bookmark(&mut self, name: &str) -> bool {
        self.engine.remove_bookmark(name)
    }

    #[must_use]
    pub fn bookmark(&self, name: &str) -> Option<&ViewportBookmark> {
        self.engine.bookmark(name)
    }

    #[must_use]
    pub fn bookmarks(&self) -> &[ViewportBookmark] {
        self.engine.bookmarks()
    }

    /// Restores a bookmark and returns whether its camera or focus changed.
    /// The next response carries the resulting events.
    pub fn goto_bookmark<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        name: &str,
        transition: Option<ViewportTransition>,
    ) -> bool {
        self.sync_reduce_motion();
        let viewport = self.engine.viewport();
        let destination = self.engine.viewport_destination();
        let Some(effects) = self.engine.goto_bookmark(source, name, transition) else {
            return false;
        };
        let changed = self.engine.viewport() != viewport
            || self.engine.viewport_destination() != destination
            || effects
                .events
                .iter()
                .any(|event| matches!(event, CanvasEvent::FocusRootChanged { .. }));
        self.queue_camera_effects(effects);
        changed
    }

    pub fn restore_bookmark<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        bookmark: &ViewportBookmark,
        transition: Option<ViewportTransition>,
    ) {
        self.sync_reduce_motion();
        let effects = self.engine.restore_bookmark(source, bookmark, transition);
        self.queue_camera_effects(effects);
    }

    /// Unfold ancestors and center a node using the last shown viewport.
    pub fn focus_node<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        node: NodeId,
        min_zoom: f32,
        transition: Option<ViewportTransition>,
    ) {
        self.sync_reduce_motion();
        let effects = self.engine.focus_node(source, node, min_zoom, transition);
        self.queue_camera_effects(effects);
    }

    /// Begin a camera scrub that can be committed as a single navigation.
    pub fn begin_camera_preview(&mut self) -> bool {
        self.sync_reduce_motion();
        self.engine.begin_camera_preview()
    }

    #[must_use]
    pub const fn is_camera_preview_active(&self) -> bool {
        self.engine.is_camera_preview_active()
    }

    pub fn preview_viewport(&mut self, target: ViewportTransform) {
        let effects = self.engine.preview_viewport(target);
        self.queue_camera_effects(effects);
    }

    pub fn commit_camera_preview(&mut self, transition: Option<ViewportTransition>) {
        self.sync_reduce_motion();
        let effects = self.engine.commit_camera_preview(transition);
        self.queue_camera_effects(effects);
    }

    pub fn cancel_camera_preview(&mut self, transition: Option<ViewportTransition>) {
        self.sync_reduce_motion();
        let effects = self.engine.cancel_camera_preview(transition);
        self.queue_camera_effects(effects);
    }

    /// Reveal a node using the last shown viewport. Returns `None` before the first frame.
    pub fn reveal_node<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        node: NodeId,
        options: RevealOptions,
        transition: Option<ViewportTransition>,
    ) -> Option<RevealPlan> {
        self.reveal_target(source, RevealTarget::Node(node), options, transition)
    }

    /// Apply a reveal and return the plan, including the camera and visibility state to restore.
    pub fn reveal_target<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        target: RevealTarget,
        options: RevealOptions,
        transition: Option<ViewportTransition>,
    ) -> Option<RevealPlan> {
        self.sync_reduce_motion();
        let size = self.camera_size()?;
        self.engine.sync(source);
        let plan = self.engine.plan_reveal(source, target, size, options)?;
        let _ = self.apply_reveal_checked(source, &plan, transition);
        Some(plan)
    }

    /// Temporarily reveal a target using the last valid canvas viewport. Chained peeks
    /// share one return point. Returns None before the first frame or during a camera preview.
    pub fn begin_peek_reveal<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        target: RevealTarget,
        options: RevealOptions,
        transition: Option<ViewportTransition>,
    ) -> Option<RevealPlan> {
        self.sync_reduce_motion();
        self.camera_size()
            .filter(|size| size.is_positive_finite())?;
        let (plan, effects) = self
            .engine
            .begin_peek_reveal(source, target, options, transition)?;
        self.queue_camera_effects(effects);
        Some(plan)
    }

    /// Restore the original return point, if this document owns the active peek.
    pub fn end_peek_reveal<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        transition: Option<ViewportTransition>,
    ) -> bool {
        self.sync_reduce_motion();
        let Some(effects) = self.engine.end_peek_reveal(source, transition) else {
            return false;
        };
        self.queue_camera_effects(effects);
        true
    }

    /// Keep the destination and transfer the return point to the host's reveal stack.
    #[must_use]
    pub fn commit_peek_reveal(&mut self) -> Option<RevealRestore> {
        self.engine.commit_peek_reveal()
    }

    #[must_use]
    pub const fn is_peek_reveal_active(&self) -> bool {
        self.engine.is_peek_reveal_active()
    }

    /// Apply a previously planned reveal and queue its camera events for the next frame.
    #[must_use]
    pub fn apply_reveal_checked<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        plan: &RevealPlan,
        transition: Option<ViewportTransition>,
    ) -> RevealOutcome {
        self.sync_reduce_motion();
        let (outcome, effects) = self.engine.apply_reveal_checked(source, plan, transition);
        self.queue_camera_effects(effects);
        outcome
    }

    /// Undo the temporary fold, focus and camera changes recorded by a reveal.
    pub fn restore_reveal<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        restore: &RevealRestore,
        transition: Option<ViewportTransition>,
    ) {
        self.sync_reduce_motion();
        let effects = self.engine.restore_reveal(source, restore, transition);
        self.queue_camera_effects(effects);
    }

    /// Offset a world-space layout shift so the shifted content stays in place on screen.
    pub fn compensate_world_shift(&mut self, world_delta: CanvasPoint) {
        let effects = self.engine.compensate_world_shift(world_delta);
        self.queue_camera_effects(effects);
    }

    fn camera_size(&self) -> Option<ViewSize> {
        self.projection().map(Projection::size)
    }

    /// Current camera and safe area using the size of the last shown canvas.
    #[must_use]
    pub fn viewport_metrics(&self) -> Option<ViewportMetrics> {
        Some(self.engine.viewport_metrics(self.camera_size()?))
    }

    pub fn fit_bounds(
        &mut self,
        bounds: CanvasRect,
        padding_px: f32,
        transition: Option<ViewportTransition>,
    ) -> bool {
        let Some(size) = self.camera_size() else {
            return false;
        };
        self.sync_reduce_motion();
        self.engine.fit_bounds(bounds, size, padding_px, transition)
    }

    /// Fit visible content around the last painted minimap.
    pub fn fit_content_avoiding_panel<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        viewport_size: ViewSize,
        padding: f32,
        transition: Option<ViewportTransition>,
    ) -> bool {
        self.sync_reduce_motion();
        self.engine.fit_content_avoiding_panel(
            source,
            viewport_size,
            self.minimap_bounds(),
            padding,
            transition,
        )
    }

    pub fn fit_bounds_with_insets(
        &mut self,
        bounds: CanvasRect,
        insets: ViewInsets,
        transition: Option<ViewportTransition>,
    ) -> bool {
        let Some(size) = self.camera_size() else {
            return false;
        };
        self.sync_reduce_motion();
        self.engine
            .fit_bounds_with_insets(bounds, size, insets, transition)
    }

    pub fn fit_view_with_insets<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        insets: ViewInsets,
        transition: Option<ViewportTransition>,
    ) -> bool {
        let Some(size) = self.camera_size() else {
            return false;
        };
        self.sync_reduce_motion();
        self.engine
            .fit_view_with_insets(source, size, insets, transition)
    }

    pub fn fit_nodes_with_insets<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        nodes: &[NodeId],
        insets: ViewInsets,
        transition: Option<ViewportTransition>,
    ) -> bool {
        let Some(size) = self.camera_size() else {
            return false;
        };
        self.sync_reduce_motion();
        self.engine
            .fit_nodes_with_insets(source, nodes, size, insets, transition)
    }

    pub fn center_on_with_insets(
        &mut self,
        world: CanvasPoint,
        zoom: f32,
        insets: ViewInsets,
        transition: Option<ViewportTransition>,
    ) -> bool {
        let Some(size) = self.camera_size() else {
            return false;
        };
        self.sync_reduce_motion();
        self.engine
            .center_on_with_insets(size, world, zoom, insets, transition)
    }

    pub fn back_to_content_with_insets<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        insets: ViewInsets,
        transition: Option<ViewportTransition>,
    ) -> bool {
        let Some(size) = self.camera_size() else {
            return false;
        };
        self.sync_reduce_motion();
        self.engine
            .back_to_content_with_insets(source, size, insets, transition)
    }

    pub fn fit_view<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        padding_px: f32,
        transition: Option<ViewportTransition>,
    ) -> bool {
        let Some(size) = self.camera_size() else {
            return false;
        };
        self.sync_reduce_motion();
        self.engine.fit_view(source, size, padding_px, transition)
    }

    /// Sets the zoom around the center of the safe area of the last shown canvas.
    pub fn set_zoom(&mut self, zoom: f32, transition: Option<ViewportTransition>) -> bool {
        let Some(size) = self.camera_size() else {
            return false;
        };
        self.sync_reduce_motion();
        let before = self.engine.viewport();
        let was_ticking = self.engine.needs_tick();
        let changed = self.engine.set_zoom(size, zoom, transition);
        self.finish_programmatic_camera(before, was_ticking, changed)
    }

    pub fn reset_zoom(&mut self, transition: Option<ViewportTransition>) -> bool {
        self.set_zoom(1.0, transition)
    }

    pub fn zoom_by(&mut self, factor: f32, transition: Option<ViewportTransition>) -> bool {
        let Some(size) = self.camera_size() else {
            return false;
        };
        self.sync_reduce_motion();
        let before = self.engine.viewport();
        let was_ticking = self.engine.needs_tick();
        let changed = self.engine.zoom_by(size, factor, transition);
        self.finish_programmatic_camera(before, was_ticking, changed)
    }

    fn finish_programmatic_camera(
        &mut self,
        before: ViewportTransform,
        was_ticking: bool,
        changed: bool,
    ) -> bool {
        let after = self.engine.viewport();
        if after != before {
            self.queue_events([CanvasEvent::ViewportChanged {
                viewport: after,
                origin: jellyflow::ChangeOrigin::Programmatic,
            }]);
        }
        if !was_ticking && self.engine.needs_tick() {
            self.input.clear_timebase();
        }
        changed
    }

    /// Pans by a delta in view points relative to the camera destination.
    pub fn pan_by(&mut self, delta: ViewDelta, transition: Option<ViewportTransition>) {
        self.sync_reduce_motion();
        let effects = self.engine.pan_by(delta, transition);
        self.queue_camera_effects(effects);
    }

    /// Centers the camera on `world` at `zoom` (clamped to the active interaction config).
    pub fn center_on(
        &mut self,
        world: CanvasPoint,
        zoom: f32,
        transition: Option<ViewportTransition>,
    ) -> bool {
        let Some(size) = self.camera_size() else {
            return false;
        };
        self.sync_reduce_motion();
        self.engine.center_on(size, world, zoom, transition)
    }

    /// Tests the last canvas viewport against live node geometry, including animated nodes.
    pub fn has_visible_nodes<S: GraphSource + ?Sized>(&mut self, source: &S) -> bool {
        let Some(size) = self.camera_size() else {
            return false;
        };
        self.engine.sync(source);
        self.engine.has_visible_nodes(size)
    }

    /// Returns true when the document has visible content entirely outside the last viewport.
    pub fn is_content_offscreen<S: GraphSource + ?Sized>(&mut self, source: &S) -> bool {
        let Some(size) = self.camera_size() else {
            return false;
        };
        self.engine.sync(source);
        self.engine.is_content_offscreen(size)
    }

    /// Returns to visible content, with a nearest-card fallback for widely separated clusters.
    pub fn back_to_content<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        padding_px: f32,
        transition: Option<ViewportTransition>,
    ) -> bool {
        let Some(size) = self.camera_size() else {
            return false;
        };
        self.sync_reduce_motion();
        self.engine
            .back_to_content(source, size, padding_px, transition)
    }

    pub(super) fn reconcile_viewport_settle(
        &mut self,
        size: ViewSize,
        now: f64,
        debounce: bool,
    ) -> Option<ViewportSettled> {
        let viewport = self.engine.viewport();
        let lod = self.engine.lod();
        let moving = self.engine.is_viewport_moving();
        match self.settle.reconcile(viewport, size, lod, moving, debounce) {
            ViewportSettleAction::ScheduleAfterSecs(secs) => {
                self.viewport_settle_deadline = Some(now + f64::from(secs));
            }
            ViewportSettleAction::Settled(snapshot) => {
                self.viewport_settle_deadline = None;
                return Some(snapshot);
            }
            _ if !self.settle.is_pending() => self.viewport_settle_deadline = None,
            _ if self
                .viewport_settle_deadline
                .is_some_and(|deadline| now + 1e-4 >= deadline) =>
            {
                self.viewport_settle_deadline = None;
                return self.settle.on_timer_elapsed(viewport, size, lod, moving);
            }
            _ => {}
        }
        None
    }

    fn queue_camera_effects(&mut self, effects: jellyflow::CanvasEffects) {
        if effects
            .events
            .iter()
            .any(|event| matches!(event, CanvasEvent::FocusRootChanged { .. }))
        {
            self.input.reset_after_gesture_cancel();
        }
        self.queue_events(effects.events);
    }

    pub(super) fn sync_reduce_motion(&mut self) {
        if self.engine.reduce_motion() != self.reduce_motion {
            // Camera helpers may synchronize the preference between two show calls.
            let effects = self
                .engine
                .set_reduce_motion_with_effects(self.reduce_motion);
            self.queue_camera_effects(effects);
        }
    }
}
