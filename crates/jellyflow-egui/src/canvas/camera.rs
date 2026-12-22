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
        let secs = delay.as_secs_f32();
        self.mutate_engine(|state| state.engine.set_viewport_settle_delay_secs(secs));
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
        self.engine.is_viewport_moving()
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
        self.mutate_engine(|state| {
            let effects = state.engine.navigate_to(target, transition);
            state.queue_effects(effects);
        });
    }

    pub fn navigate_back(&mut self, transition: Option<ViewportTransition>) -> bool {
        self.mutate_engine(|state| {
            let can_navigate = state.engine.can_navigate_back();
            let effects = state.engine.navigate_back(transition);
            state.queue_effects(effects);
            can_navigate
        })
    }

    pub fn navigate_forward(&mut self, transition: Option<ViewportTransition>) -> bool {
        self.mutate_engine(|state| {
            let can_navigate = state.engine.can_navigate_forward();
            let effects = state.engine.navigate_forward(transition);
            state.queue_effects(effects);
            can_navigate
        })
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
        self.mutate_document(source, |state| {
            let viewport = state.engine.viewport();
            let destination = state.engine.viewport_destination();
            let was_moving = state.engine.is_viewport_moving();
            let Some(effects) = state.engine.goto_bookmark(source, name, transition) else {
                return false;
            };
            let changed = state.engine.viewport() != viewport
                || state.engine.viewport_destination() != destination
                || state.engine.is_viewport_moving() != was_moving
                || effects
                    .events
                    .iter()
                    .any(|event| matches!(event, CanvasEvent::FocusRootChanged { .. }));
            state.queue_effects(effects);
            changed
        })
    }

    pub fn restore_bookmark<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        bookmark: &ViewportBookmark,
        transition: Option<ViewportTransition>,
    ) {
        self.mutate_document(source, |state| {
            let effects = state.engine.restore_bookmark(source, bookmark, transition);
            state.queue_effects(effects);
        });
    }

    /// Unfold ancestors and center a node using the last shown viewport.
    pub fn focus_node<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        node: NodeId,
        min_zoom: f32,
        transition: Option<ViewportTransition>,
    ) {
        self.mutate_document(source, |state| {
            let effects = state.engine.focus_node(source, node, min_zoom, transition);
            state.queue_effects(effects);
        });
    }

    /// Begin a camera scrub that can be committed as a single navigation.
    pub fn begin_camera_preview(&mut self) -> bool {
        self.mutate_engine(|state| state.engine.begin_camera_preview())
    }

    #[must_use]
    pub const fn is_camera_preview_active(&self) -> bool {
        self.engine.is_camera_preview_active()
    }

    pub fn preview_viewport(&mut self, target: ViewportTransform) {
        self.mutate_engine(|state| {
            let effects = state.engine.preview_viewport(target);
            state.queue_effects(effects);
        });
    }

    pub fn commit_camera_preview(&mut self, transition: Option<ViewportTransition>) {
        self.mutate_engine(|state| {
            let effects = state.engine.commit_camera_preview(transition);
            state.queue_effects(effects);
        });
    }

    pub fn cancel_camera_preview(&mut self, transition: Option<ViewportTransition>) {
        self.mutate_engine(|state| {
            let effects = state.engine.cancel_camera_preview(transition);
            state.queue_effects(effects);
        });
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
        let size = self.camera_size()?;
        self.mutate_document(source, |state| {
            let plan = state.engine.plan_reveal(source, target, size, options)?;
            let (_, effects) = state.engine.apply_reveal_checked(source, &plan, transition);
            state.queue_effects(effects);
            Some(plan)
        })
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
        self.camera_size()
            .filter(|size| size.is_positive_finite())?;
        self.mutate_document(source, |state| {
            let (plan, effects) = state
                .engine
                .begin_peek_reveal(source, target, options, transition)?;
            state.queue_effects(effects);
            Some(plan)
        })
    }

    /// Restore the original return point, if this document owns the active peek.
    pub fn end_peek_reveal<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        transition: Option<ViewportTransition>,
    ) -> bool {
        self.mutate_document(source, |state| {
            let Some(effects) = state.engine.end_peek_reveal(source, transition) else {
                return false;
            };
            state.queue_effects(effects);
            true
        })
    }

    /// Keep the destination and transfer the return point to the host's reveal stack.
    #[must_use]
    pub fn commit_peek_reveal(&mut self) -> Option<RevealRestore> {
        self.mutate_engine(|state| state.engine.commit_peek_reveal())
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
        self.mutate_document(source, |state| {
            let (outcome, effects) = state.engine.apply_reveal_checked(source, plan, transition);
            state.queue_effects(effects);
            outcome
        })
    }

    /// Undo the temporary fold, focus and camera changes recorded by a reveal.
    pub fn restore_reveal<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        restore: &RevealRestore,
        transition: Option<ViewportTransition>,
    ) {
        self.mutate_document(source, |state| {
            let effects = state.engine.restore_reveal(source, restore, transition);
            state.queue_effects(effects);
        });
    }

    /// Offset a world-space layout shift so the shifted content stays in place on screen.
    pub fn compensate_world_shift(&mut self, world_delta: CanvasPoint) {
        self.mutate_engine(|state| {
            let effects = state.engine.compensate_world_shift(world_delta);
            state.queue_effects(effects);
        });
    }

    pub(super) fn camera_size(&self) -> Option<ViewSize> {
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
        self.mutate_engine(|state| {
            state
                .engine
                .fit_bounds(bounds, size, padding_px, transition)
        })
    }

    /// Fit visible content around a canvas-local panel.
    pub fn fit_content_avoiding_panel<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        panel: Option<ViewRect>,
        padding: f32,
        transition: Option<ViewportTransition>,
    ) -> bool {
        let Some(size) = self.camera_size() else {
            return false;
        };
        self.mutate_document(source, |state| {
            state
                .engine
                .fit_content_avoiding_panel(source, size, panel, padding, transition)
        })
    }

    pub fn fit_content_avoiding_minimap<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        padding: f32,
        transition: Option<ViewportTransition>,
    ) -> bool {
        self.fit_content_avoiding_panel(source, self.minimap_bounds(), padding, transition)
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
        self.mutate_engine(|state| {
            state
                .engine
                .fit_bounds_with_insets(bounds, size, insets, transition)
        })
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
        self.mutate_document(source, |state| {
            state
                .engine
                .fit_view_with_insets(source, size, insets, transition)
        })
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
        self.mutate_document(source, |state| {
            state
                .engine
                .fit_nodes_with_insets(source, nodes, size, insets, transition)
        })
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
        self.mutate_engine(|state| {
            state
                .engine
                .center_on_with_insets(size, world, zoom, insets, transition)
        })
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
        self.mutate_document(source, |state| {
            state
                .engine
                .back_to_content_with_insets(source, size, insets, transition)
        })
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
        self.mutate_document(source, |state| {
            state.engine.fit_view(source, size, padding_px, transition)
        })
    }

    pub fn fit_nodes<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        nodes: &[NodeId],
        padding_px: f32,
        transition: Option<ViewportTransition>,
    ) -> bool {
        let Some(size) = self.camera_size() else {
            return false;
        };
        self.mutate_document(source, |state| {
            state
                .engine
                .fit_nodes(source, nodes, size, padding_px, transition)
        })
    }

    /// Frames selected nodes, or the full view when no nodes are selected.
    pub fn fit_selection<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        padding_px: f32,
        transition: Option<ViewportTransition>,
    ) -> bool {
        let nodes: Vec<_> = self.mutate_document(source, |state| {
            state
                .engine
                .view()
                .selection()
                .nodes
                .iter()
                .copied()
                .collect()
        });
        if nodes.is_empty() {
            self.fit_view(source, padding_px, transition)
        } else {
            self.fit_nodes(source, &nodes, padding_px, transition)
        }
    }

    pub fn fit_selection_with_insets<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        insets: ViewInsets,
        transition: Option<ViewportTransition>,
    ) -> bool {
        let nodes: Vec<_> = self.mutate_document(source, |state| {
            state
                .engine
                .view()
                .selection()
                .nodes
                .iter()
                .copied()
                .collect()
        });
        if nodes.is_empty() {
            self.fit_view_with_insets(source, insets, transition)
        } else {
            self.fit_nodes_with_insets(source, &nodes, insets, transition)
        }
    }

    /// Sets the zoom around the center of the safe area of the last shown canvas.
    pub fn set_zoom(&mut self, zoom: f32, transition: Option<ViewportTransition>) -> bool {
        let Some(size) = self.camera_size() else {
            return false;
        };
        self.mutate_engine(|state| state.engine.set_zoom(size, zoom, transition))
    }

    pub fn reset_zoom(&mut self, transition: Option<ViewportTransition>) -> bool {
        self.set_zoom(1.0, transition)
    }

    pub fn zoom_by(&mut self, factor: f32, transition: Option<ViewportTransition>) -> bool {
        let Some(size) = self.camera_size() else {
            return false;
        };
        self.mutate_engine(|state| state.engine.zoom_by(size, factor, transition))
    }

    pub(super) fn mutate_document<S: GraphSource + ?Sized, R>(
        &mut self,
        source: &S,
        update: impl FnOnce(&mut Self) -> R,
    ) -> R {
        self.mutate_engine(|state| {
            state.engine.sync(source);
            update(state)
        })
    }

    pub(super) fn mutate_engine<R>(&mut self, update: impl FnOnce(&mut Self) -> R) -> R {
        self.drain_engine_events();
        let document = self.engine.document_key();
        let scene = self.engine.view().scene_rev();
        let previous_wake = self.engine.pending_viewport_settle_wake();
        let before = self.engine.viewport();
        let was_ticking = self.engine.needs_tick();
        let motion_disabled = self.engine.is_motion_disabled();
        let was_visual = self.engine.needs_visual_frame();
        let event_start = self.pending_motion_events.len();
        self.sync_reduce_motion();
        let result = update(self);
        self.drain_engine_events();
        let after = self.engine.viewport();
        let reported = |(_, event): &(_, CanvasEvent)| {
            matches!(event,
            CanvasEvent::ViewportChanged { viewport, .. } if *viewport == after)
        };
        if after != before
            && !self.pending_motion_events[event_start..]
                .iter()
                .any(reported)
        {
            self.queue_events(vec![CanvasEvent::ViewportChanged {
                viewport: after,
                origin: jellyflow::ChangeOrigin::Programmatic,
            }]);
        }
        // A new physical transition also needs frame zero during an existing hover fade.
        let started_tick = !was_ticking && self.engine.needs_tick();
        if was_visual && started_tick && self.engine.captured_button().is_none() {
            self.input.clear_timebase();
        }
        let switched = document != self.engine.document_key();
        let wake = self.engine.pending_viewport_settle_wake();
        self.viewport_settle_deadline = self.viewport_settle_deadline.filter(|(generation, _)| {
            !switched && wake.is_some_and(|w| w.generation == *generation)
        });
        if self.engine.is_viewport_moving() {
            self.queued_settle = None;
        }
        self.wake_for_motion(
            was_visual,
            switched
                || motion_disabled != self.engine.is_motion_disabled()
                || previous_wake != wake
                || started_tick
                || scene != self.engine.view().scene_rev()
                || before != after
                || was_visual != self.engine.needs_visual_frame()
                || self.pending_motion_events.len() != event_start,
        );
        result
    }

    /// Pans by a delta in view points relative to the camera destination.
    pub fn pan_by(&mut self, delta: ViewDelta, transition: Option<ViewportTransition>) {
        self.mutate_engine(|state| {
            let effects = state.engine.pan_by(delta, transition);
            state.queue_effects(effects);
        });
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
        self.mutate_engine(|state| state.engine.center_on(size, world, zoom, transition))
    }

    /// Tests the last canvas viewport against live node geometry, including animated nodes.
    pub fn has_visible_nodes<S: GraphSource + ?Sized>(&mut self, source: &S) -> bool {
        let Some(size) = self.camera_size() else {
            return false;
        };
        self.mutate_document(source, |state| state.engine.has_visible_nodes(size))
    }

    /// Returns true when the document has visible content entirely outside the last viewport.
    pub fn is_content_offscreen<S: GraphSource + ?Sized>(&mut self, source: &S) -> bool {
        let Some(size) = self.camera_size() else {
            return false;
        };
        self.mutate_document(source, |state| state.engine.is_content_offscreen(size))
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
        self.mutate_document(source, |state| {
            state
                .engine
                .back_to_content(source, size, padding_px, transition)
        })
    }

    pub(super) fn reconcile_viewport_settle(
        &mut self,
        document: DocumentKey,
        now: f64,
        immediate: Option<ViewportSettled>,
    ) -> Option<ViewportSettled> {
        // A newer wake or input supersedes any between-frame camera snap.
        let queued = self
            .queued_settle
            .take()
            .and_then(|(key, snapshot)| key.is_none_or(|key| key == document).then_some(snapshot));
        if let Some(wake) = self
            .engine
            .pending_viewport_settle_wake()
            .filter(|wake| wake.document == Some(document))
        {
            let deadline = self
                .viewport_settle_deadline
                .filter(|(generation, _)| *generation == wake.generation)
                .map_or(now + f64::from(wake.delay_secs), |(_, deadline)| deadline);
            if now + 1e-7 < deadline {
                self.viewport_settle_deadline = Some((wake.generation, deadline));
                return None;
            }
            self.viewport_settle_deadline = None;
            let effects = self
                .engine
                .on_viewport_settle_timer_elapsed_for(wake.generation);
            return match effects.viewport_settle {
                ViewportSettleAction::Settled(snapshot) => Some(snapshot),
                _ => None,
            };
        }
        self.viewport_settle_deadline = None;
        immediate.or(queued).filter(|snapshot| {
            !self.engine.is_viewport_moving()
                && snapshot.viewport == self.engine.viewport()
                && snapshot.viewport_size == self.engine.viewport_size()
        })
    }

    pub(super) fn queue_effects(&mut self, effects: jellyflow::CanvasEffects) {
        if let (Some(document), Some(jellyflow::ApplyOutcome::Applied(receipt))) =
            (self.engine.document_key(), effects.apply_outcome)
        {
            self.pending_receipts.push((document, receipt));
        }
        if effects.redraw {
            self.wake_focused_canvas();
        }
        if effects.capture == jellyflow::PointerCaptureEffect::Release
            || effects
                .events
                .iter()
                .any(|event| matches!(event, CanvasEvent::FocusRootChanged { .. }))
        {
            self.input.reset_after_gesture_cancel();
        }
        if let ViewportSettleAction::Settled(snapshot) = effects.viewport_settle {
            self.queued_settle = Some((self.engine.document_key(), snapshot));
        }
        self.queue_events(effects.events);
    }

    pub(super) fn sync_reduce_motion(&mut self) {
        if self.engine.system_reduce_motion() != self.reduce_motion {
            // Camera helpers may synchronize the preference between two show calls.
            let effects = self
                .engine
                .set_reduce_motion_with_effects(self.reduce_motion);
            self.queue_effects(effects);
        }
    }
}
