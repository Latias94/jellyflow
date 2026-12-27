use super::*;

impl StudyCanvasWorkspace {
    pub(super) fn animate_canvas_from_snapshot(
        &mut self,
        before: &FxHashMap<NodeId, CanvasPoint>,
        cx: &mut Context<Self>,
    ) {
        self.canvas.update(cx, |canvas, cx| {
            canvas.with_engine_mut(cx, |engine, store| {
                engine.animate_layout_from(before, store)
            });
        });
    }

    pub(super) fn toggle_fold(
        &mut self,
        node: NodeId,
        animate: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let mode = self.layout.borrow().mode;
        if mode == ActiveLayout::ShoalDag {
            let changed = self.canvas.update(cx, |canvas, cx| {
                canvas.sync_now(cx);
                let before = canvas.engine().view().is_collapsed(node);
                if !before && !canvas.engine().view().has_branch_children(node) {
                    return None;
                }
                canvas.toggle_view_collapsed(node, window, cx);
                let after = canvas.engine().view().is_collapsed(node);
                (after != before).then_some(after)
            });
            if let Some(collapsed) = changed {
                self.atomic_fold_events.push((node, collapsed));
                return true;
            }
            return false;
        }
        let policy = mode.policy();
        let result = self.canvas.update(cx, |canvas, cx| {
            canvas.with_engine_mut_and_tick(window, cx, |engine, store| {
                engine.sync(store);
                let options = CompactionOptions::new(animate && !engine.is_motion_disabled());
                let changed = toggle_fold_compacted(
                    store,
                    engine,
                    &policy,
                    &mut LayoutScratch::default(),
                    node,
                    options,
                )?;
                Ok::<_, jellyflow_mindmap::MindmapError>(
                    changed.then(|| engine.view().is_collapsed(node)),
                )
            })
        });
        match result {
            Ok(Some(collapsed)) => {
                self.atomic_fold_events.push((node, collapsed));
                true
            }
            Ok(None) => false,
            Err(error) => {
                self.status_banner = format!("Could not compact folded branch. {error}");
                false
            }
        }
    }

    pub(super) fn refresh_fold_layout(&self, cx: &mut Context<Self>) {
        self.canvas.update(cx, |canvas, cx| {
            canvas.sync_now(cx);
            canvas.with_engine_mut(cx, |engine, store| {
                let mode = self.layout.borrow().mode;
                if mode == ActiveLayout::ShoalDag {
                    engine.clear_view_layout_overrides(None, false);
                } else {
                    let _ = sync_fold_compaction(
                        store,
                        engine,
                        &mode.policy(),
                        &mut LayoutScratch::default(),
                        true,
                    );
                }
            });
        });
    }

    pub(super) fn apply_mindmap_layout(
        &mut self,
        mode: ActiveLayout,
        animate: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut candidate = self.layout.borrow().clone();
        candidate.mode = mode;
        self.commit_layout(candidate, animate, window, cx);
    }

    fn commit_layout(
        &mut self,
        candidate: StudyLayout,
        animate: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let store = self.store.read(cx);
        let changes = match candidate.layout_changes(store.graph(), None, None) {
            Ok(changes) => changes,
            Err(error) => {
                self.status_banner = format!("Could not lay out the branches. {error}");
                cx.notify();
                return;
            }
        };
        let before = animate.then(|| self.canvas.read(cx).capture_layout_rect_snapshot(cx));
        let result = self.store.update(cx, |store, cx| {
            let result = store.apply_presentation(&changes, Some(&candidate));
            if matches!(result, Ok(ApplyOutcome::Applied(_))) {
                cx.notify();
            }
            result
        });
        match result {
            Err(error) | Ok(ApplyOutcome::Rejected(error)) => {
                self.status_banner = format!("Could not lay out the branches. {error}");
                cx.notify();
                return;
            }
            Ok(ApplyOutcome::Applied(_)) => {}
            _ if animate => {
                self.status_banner = "Layout already up to date.".into();
                cx.notify();
                return;
            }
            _ => {} // A measurement-only startup still needs the normal LOD profile.
        }
        self.install_layout(candidate, window, cx);
        if let Some(before) = before {
            let mode = self.layout.borrow().mode;
            let animation = self.canvas.update(cx, |canvas, cx| {
                if mode == ActiveLayout::ShoalDag {
                    Ok(canvas.animate_layout_from_rect_snapshot(&before, window, cx))
                } else {
                    canvas.with_engine_mut_and_tick(window, cx, |engine, store| {
                        sync_and_animate_from_snapshot(
                            store,
                            engine,
                            &mode.policy(),
                            &mut LayoutScratch::default(),
                            &before,
                            false,
                        )
                    })
                }
            });
            self.fit_layout(34., Some(ViewportTransition::FAST), window, cx);
            self.status_banner = match animation {
                Ok(_) => "Layout updated · Ctrl/Cmd+Shift+P to wrap selected cards".into(),
                Err(error) => format!("Layout updated. Could not compact folded branches. {error}"),
            };
        } else {
            self.refresh_fold_layout(cx);
        }
        cx.notify();
    }

    // All undo/redo entry points notify the same document observer.
    pub(super) fn sync_presentation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = self.store.read(cx).presentation() else {
            return;
        };
        let Some(preset) = StudyPreset::all().iter().find(|p| p.slug == state.preset) else {
            return;
        };
        let different = self.layout.borrow().preset.theme.skeleton != preset.theme.skeleton;
        if !different && self.layout.borrow().mode == state.mode {
            return;
        }
        let mut candidate = if different {
            self.measured_layout(preset, cx)
        } else {
            self.layout.borrow().clone()
        };
        candidate.mode = state.mode;
        self.install_layout(candidate, window, cx);
    }

    fn install_layout(&mut self, layout: StudyLayout, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_peek(cx);
        self.clear_reveals();
        let preset = &layout.preset;
        if self.layout.borrow().preset.theme.skeleton != preset.theme.skeleton {
            self.layout_measurements_scratch.clear();
            self.layout_measurements_scratch
                .extend(layout.sizes.iter().map(|(&id, &size)| {
                    jellyflow::NodeMeasurement::new(
                        id,
                        size,
                        jellyflow::PortMeasurement::Unreported,
                    )
                }));
            let mount = &mut self.layout_mount_scratch;
            let frame = &mut self.layout_frame_scratch;
            let measurements = &self.layout_measurements_scratch;
            self.canvas.update(cx, |canvas, cx| {
                canvas.set_appearance(preset.appearance(), cx);
                let profile = self.canvas_mode.measurement_profile(&preset.theme);
                canvas.reset_profile_preserving_view(profile, cx);
                let store = self.store.read(cx);
                let size = canvas.viewport_size();
                let mut engine = canvas.engine_mut();
                engine.begin_frame_into(store, size, mount);
                let status =
                    engine.finish_frame_measurements_into(store, mount, measurements, frame);
                if status != jellyflow::FinishFrameStatus::Accepted {
                    // Let the next native frame remeasure against the current document.
                    window.refresh();
                }
            });
        }
        let mut profile = self.canvas_mode.profile(&preset.theme);
        profile.drop.orientation = layout.mode.orientation();
        *self.layout.borrow_mut() = layout;
        self.canvas.update(cx, |canvas, cx| {
            canvas.clear_view_layout_overrides(None, false, window, cx);
            canvas.set_profile(profile, cx);
            canvas.sync_now(cx);
        });
    }

    pub(super) fn focus_branch(
        &self,
        root: Option<NodeId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let padding = self.canvas.update(cx, |canvas, cx| {
            canvas.set_focus_root(root, window, cx);
            canvas.profile().camera.fit_view_padding_px
        });
        self.refresh_fold_layout(cx);
        self.fit_layout(padding, Some(ViewportTransition::FAST), window, cx);
    }

    pub(super) fn fit_layout(
        &self,
        padding: f32,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.canvas.update(cx, |canvas, cx| {
            canvas.fit_content_avoiding_minimap(padding, transition, window, cx);
        });
    }

    pub(super) fn toggle_obstacle_routing(&mut self, cx: &mut Context<Self>) {
        let next_state = !self.store.read(cx).routing_enabled();
        let live_ref_edges: Vec<EdgeId> = self
            .store
            .read(cx)
            .graph()
            .edges
            .iter()
            // Restore any routes saved before a preset hid the chapter links.
            .filter(|(_, e)| e.kind == EdgeKind::Reference && (!next_state || !e.hidden))
            .map(|(&id, _)| id)
            .collect();

        if live_ref_edges.is_empty() {
            self.status_banner = "No active Reference cross-links to reroute.".into();
            cx.notify();
            return;
        }

        let changes = if next_state {
            let c = self.canvas.read(cx);
            let store = self.store.read(cx);
            let geometry = LayoutGeometry::from_view(store.graph(), c.engine().view());
            let request = EdgeRouteRequest::new(live_ref_edges)
                .with_geometry(geometry)
                .with_separation(18.0);
            match route_edges(store, &request) {
                Ok(result) => result.into_changes(),
                Err(error) => {
                    self.status_banner = format!("Could not route Reference links. {error}");
                    cx.notify();
                    return;
                }
            }
        } else {
            let Some(state) = self.store.read(cx).presentation() else {
                return;
            };
            let originals = &state.routes;
            live_ref_edges
                .into_iter()
                .map(|edge| {
                    let (route, waypoints) = originals
                        .get(&edge)
                        .cloned()
                        .unwrap_or_else(|| (EdgeRoute::reference_link(), Vec::new()));
                    GraphChange::SetEdgeRoute {
                        edge,
                        route,
                        waypoints: Some(waypoints),
                    }
                })
                .collect()
        };

        if changes.is_empty() {
            self.status_banner = "No route changes produced for Reference cross-links.".into();
            cx.notify();
            return;
        }

        let result = self.store.update(cx, |store, cx| {
            let result = store.apply_presentation(&changes, None);
            if matches!(result, Ok(ApplyOutcome::Applied(_))) {
                cx.notify();
            }
            result
        });
        self.status_banner = match result {
            Ok(ApplyOutcome::Applied(_)) => {
                self.canvas.update(cx, |c, cx| c.sync_now(cx));
                if next_state {
                    "Obstacle routing enabled for reference links."
                } else {
                    "Restored reference paths."
                }
                .into()
            }
            Err(error) | Ok(ApplyOutcome::Rejected(error)) => {
                format!("Could not route reference links. {error}")
            }
            _ => "Reference routes unchanged.".into(),
        };
        cx.notify();
    }

    pub(super) fn set_canvas_mode(&mut self, mode: CanvasMode, cx: &mut Context<Self>) {
        if self.canvas_mode == mode {
            return;
        }
        self.canvas_mode = mode;
        self.canvas.update(cx, |canvas, cx| {
            let mut profile = mode.profile(&self.layout.borrow().preset.theme);
            profile.drop.orientation = self.layout.borrow().mode.orientation();
            canvas.set_profile(profile, cx);
        });
        self.status_banner = match mode {
            CanvasMode::SpatialHypertext => {
                "Place cards freely or use a side badge to attach a branch."
            }
            CanvasMode::Mindmap => {
                "Drop on an edge to attach or reorder. Alt-drop on a center to merge."
            }
        }
        .into();
        cx.notify();
    }

    pub(super) fn dark(&self) -> bool {
        self.layout.borrow().preset.theme.palette.surface.dark
    }

    pub(super) fn switch_preset(
        &mut self,
        preset: &'static StudyPreset,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.layout.borrow().preset.theme.skeleton == preset.theme.skeleton {
            {
                let mut layout = self.layout.borrow_mut();
                layout.preset.slug = preset.slug;
                layout.preset.label = preset.label;
            }
            self.swap_palette(preset, window, cx);
            return;
        }
        self.finish_title_edit(EditExitMode::Suspend, window, cx);
        let candidate = self.measured_layout(preset, cx);
        self.commit_layout(candidate, true, window, cx);
    }

    fn measured_layout(&self, preset: &StudyPreset, cx: &App) -> StudyLayout {
        let store = self.store.read(cx);
        let mut layout = StudyLayout::new(self.root_id);
        layout.set_preset(preset);
        for node in store
            .graph()
            .nodes
            .values()
            .filter(|node| !node.is_container)
        {
            let style = node_style(
                store,
                &preset.theme,
                node.id,
                Some(layout.mode.orientation()),
            );
            layout
                .sizes
                .insert(node.id, self.card_measurer.measure(node, style));
        }
        layout
    }

    pub(super) fn swap_palette(
        &mut self,
        preset: &StudyPreset,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.finish_title_edit(EditExitMode::Suspend, window, cx);
        self.layout.borrow_mut().swap_palette(preset);
        self.canvas.update(cx, |canvas, cx| {
            canvas.update_appearance(
                |appearance| appearance.theme = preset.appearance().theme,
                cx,
            )
        });
        cx.notify();
    }

    pub(super) fn cycle_grid(&mut self, cx: &mut Context<Self>) {
        self.canvas.update(cx, |c, cx| {
            let next = match c.appearance().background.pattern {
                BackgroundPattern::Dots { .. } => CanvasBackground::lines(28., 1.),
                BackgroundPattern::Lines { .. } => CanvasBackground::cross(28., 3., 1.),
                BackgroundPattern::Cross { .. } => CanvasBackground::none(),
                _ => CanvasBackground::dots(28., 1.),
            };
            c.set_background(next, cx);
        });
        cx.notify();
    }
}
