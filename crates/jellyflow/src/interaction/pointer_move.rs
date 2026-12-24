use std::collections::BTreeMap;

use rustc_hash::FxHashSet;

use crate::geometry::{CanvasPoint, ViewDelta, ViewPoint};
use crate::input::{CanvasEffects, PointerSample};
use crate::policy::{ConnectionValidator, GraphPolicy};
use crate::profile::CanvasProfile;
use crate::store::GraphSource;
use crate::view::{CanvasView, Selection};

use super::connect::resolve_connection_target;
use super::container_fit::{expanded_containers, translated_rects};
use super::drag::{assigned_containers, detached_containers, expand_drag_carry};
use super::drop_zone::evaluate_drop_with_container;
use super::resize_bend::compute_resized_sizing;
use super::selection::{apply_lasso_selection, apply_marquee_selection};
use super::snap::{
    AlignmentSnapLocks, clamp_drag_delta_to_extents, snap_drag_delta_with_config,
    snap_resize_bounds,
};
use super::{
    AlignmentAxis, AlignmentGuide, CanvasController, CanvasEvent, ChangeOrigin, ChildDropZoneMode,
    ConnectPhase, DragSubject, DropIntent, DropMergeMode, GestureHits, InteractionMode, NodeDrag,
    ResizeState, edge_effectively_visible,
};

pub(super) fn extend_cut_hits<S: GraphSource + ?Sized>(
    source: &S,
    view: &mut CanvasView,
    policy: &GraphPolicy,
    [prev, canvas_pos]: [CanvasPoint; 2],
    layout: Option<&crate::view::LiveGeometry>,
    hit_edges: &mut std::collections::BTreeSet<crate::EdgeId>,
    hit_branches: &mut std::collections::BTreeSet<crate::NodeId>,
) {
    hit_branches.extend(view.branches_crossing(
        prev,
        canvas_pos,
        layout.map(|geometry| &geometry.structural),
    ));
    hit_edges.extend(
        view.live_edges_crossing_segment(
            source,
            prev,
            canvas_pos,
            layout.map(|geometry| &geometry.edges),
        )
        .into_iter()
        .filter(|&id| {
            source.edge(id).is_some_and(|edge| {
                edge_effectively_visible(view, &edge) && policy.edge_deletable(&edge)
            })
        }),
    );
}

impl CanvasController {
    pub fn on_pointer_move<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &mut CanvasView,
        sample: PointerSample,
        policy: &GraphPolicy,
        validator: Option<ConnectionValidator<'_>>,
        hits: GestureHits<'_>,
    ) -> CanvasEffects {
        let mut events = Vec::new();
        let mut effects = self.advance_pointer(
            source,
            view,
            sample,
            policy,
            validator,
            hits,
            false,
            &mut events,
        );
        effects.events.extend(events);
        effects
    }

    /// Re-evaluates the active gesture in place when keyboard modifiers change while the pointer
    /// stays stationary (for example toggling `Alt` merge preview, `Shift` axis/aspect lock, or
    /// `Alt` snap bypass).
    pub fn on_modifiers_changed<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &CanvasView,
        sample: PointerSample,
        policy: &GraphPolicy,
        hits: GestureHits<'_>,
    ) -> CanvasEffects {
        let Some(canvas_pos) = sample.view_pos.to_canvas_point(view.viewport) else {
            return self.idle_output();
        };
        if policy.is_read_only() && self.mode.mutates_document() {
            return self.reject_read_only();
        }
        let settings = self.profile.gestures;
        let redraw = match &mut self.mode {
            InteractionMode::ExternalDragging { .. } => {
                return self.on_external_drag_move(source, view, sample, hits.layout);
            }
            InteractionMode::DraggingNodes(state) => {
                let before = (
                    state.delta,
                    state.guides.clone(),
                    state.spacing.clone(),
                    state.drop_preview,
                    state.container_overrides.clone(),
                    state.fitted_containers.clone(),
                );
                state.update(source, view, sample, canvas_pos, self.profile, hits);
                before
                    != (
                        state.delta,
                        state.guides.clone(),
                        state.spacing.clone(),
                        state.drop_preview,
                        state.container_overrides.clone(),
                        state.fitted_containers.clone(),
                    )
            }
            InteractionMode::ResizingNode(state) => {
                let before = (
                    state.current_rect,
                    state.current_pos,
                    state.current_sizing,
                    state.guides.clone(),
                    state.fitted_containers.clone(),
                );
                state.update(source, view, sample, canvas_pos, settings);
                before
                    != (
                        state.current_rect,
                        state.current_pos,
                        state.current_sizing,
                        state.guides.clone(),
                        state.fitted_containers.clone(),
                    )
            }
            InteractionMode::DraggingEdgeLabel(state) => {
                let before = state.preview;
                state.update(source, view, canvas_pos, sample.modifiers.alt, policy);
                before != state.preview
            }
            InteractionMode::ResizingGroup(state) => {
                state.update(source, view, sample, canvas_pos, settings);
                true
            }
            InteractionMode::BendingEdge(state) => {
                let before = (state.current_route, state.handle_pos);
                let snapped = match settings.grid_snap {
                    Some(g) if !sample.modifiers.alt && g.is_positive_finite() => CanvasPoint::new(
                        (canvas_pos.x / g.width).round() * g.width,
                        (canvas_pos.y / g.height).round() * g.height,
                    ),
                    _ => canvas_pos,
                };
                state.current_route = if canvas_pos == state.start_canvas {
                    state.initial_route
                } else {
                    state.initial_route.with_center(Some(snapped))
                };
                state.handle_pos = source
                    .edge(state.edge)
                    .and_then(|facts| {
                        view.resolve_bend_preview_into(
                            source,
                            &facts,
                            state.current_route,
                            &mut self.bend_route_scratch,
                        )
                    })
                    .unwrap_or(snapped);
                before != (state.current_route, state.handle_pos)
            }
            _ => false,
        };
        self.track_pointer(sample, view);
        CanvasEffects {
            redraw,
            cursor: Some(self.cursor_hint()),
            needs_tick: self.auto_pan_active(view, sample),
            ..CanvasEffects::default()
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn advance_pointer<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &mut CanvasView,
        sample: PointerSample,
        policy: &GraphPolicy,
        validator: Option<ConnectionValidator<'_>>,
        hits: GestureHits<'_>,
        releasing: bool,
        events: &mut Vec<CanvasEvent>,
    ) -> CanvasEffects {
        let pos = sample.view_pos;
        let Some(canvas_pos) = pos.to_canvas_point(view.viewport) else {
            return self.idle_output();
        };
        if policy.is_read_only() && self.mode.mutates_document() {
            return self.reject_read_only();
        }
        if let InteractionMode::BendingEdge(state) | InteractionMode::PendingBend { state, .. } =
            self.mode
            && !source.edge(state.edge).is_some_and(|facts| {
                policy.edge_bendable(&facts) && edge_effectively_visible(view, &facts)
            })
        {
            return self.cancel();
        }
        self.activate_pending(source, view, pos, policy);
        if let InteractionMode::DraggingNodes(state) = &self.mode
            && state.moving_nodes.iter().any(|&id| {
                !source.node(id).is_some_and(|node| {
                    state.carried_followers.contains(&id) || view.can_drag_node(policy, &node)
                })
            })
        {
            return self.cancel();
        }
        let settings = self.profile.gestures;
        let mut selection_modified = false;
        match &mut self.mode {
            InteractionMode::Idle
            | InteractionMode::PendingClick { .. }
            | InteractionMode::SuppressedClick
            | InteractionMode::PendingResize { .. }
            | InteractionMode::PendingGroupResize { .. }
            | InteractionMode::PendingLabelDrag { .. }
            | InteractionMode::PendingBend { .. }
            | InteractionMode::PendingMarquee { .. }
            | InteractionMode::PendingLasso { .. } => {
                self.track_pointer(sample, view);
                return self.idle_output();
            }
            InteractionMode::ExternalDragging { .. } => {
                return self.on_external_drag_move(source, view, sample, hits.layout);
            }
            InteractionMode::DraggingNodes(state) => {
                state.update(source, view, sample, canvas_pos, self.profile, hits);
            }
            InteractionMode::ResizingNode(state) => {
                state.update(source, view, sample, canvas_pos, settings);
            }
            InteractionMode::ResizingGroup(state) => {
                state.update(source, view, sample, canvas_pos, settings)
            }
            InteractionMode::DraggingEdgeLabel(state) => {
                state.update(source, view, canvas_pos, sample.modifiers.alt, policy);
            }
            InteractionMode::BendingEdge(state) => {
                let snapped = match settings.grid_snap {
                    Some(g) if !sample.modifiers.alt && g.is_positive_finite() => CanvasPoint::new(
                        (canvas_pos.x / g.width).round() * g.width,
                        (canvas_pos.y / g.height).round() * g.height,
                    ),
                    _ => canvas_pos,
                };
                state.current_route = if canvas_pos == state.start_canvas {
                    state.initial_route
                } else {
                    state.initial_route.with_center(Some(snapped))
                };
                state.handle_pos = source
                    .edge(state.edge)
                    .and_then(|facts| {
                        view.resolve_bend_preview_into(
                            source,
                            &facts,
                            state.current_route,
                            &mut self.bend_route_scratch,
                        )
                    })
                    .unwrap_or(snapped);
            }
            InteractionMode::Panning { last_view, samples } => {
                if !releasing {
                    samples.record(sample, pos != *last_view);
                }
                let delta = ViewDelta::between(*last_view, pos);
                *last_view = pos;
                let Some(next) = self.panned_viewport(view, delta, sample.viewport_size) else {
                    self.track_pointer(sample, view);
                    return self.idle_output();
                };
                view.viewport = next;
                events.push(CanvasEvent::ViewportChanged {
                    viewport: next,
                    origin: ChangeOrigin::User,
                });
            }
            InteractionMode::Marquee {
                start_canvas,
                current_canvas,
                selection_mode,
                baseline,
            } => {
                *current_canvas = canvas_pos;
                selection_modified = apply_marquee_selection(
                    source,
                    view,
                    policy,
                    *start_canvas,
                    canvas_pos,
                    *selection_mode,
                    baseline,
                    hits.layout,
                    &mut self.selection_scratch,
                );
            }
            InteractionMode::Lassoing {
                points,
                selection_mode,
                baseline,
            } => {
                let min_step = if releasing {
                    0.0
                } else {
                    4.0 / view.viewport.zoom.max(0.05)
                };
                if points.last().is_none_or(|last| {
                    *last != canvas_pos && last.distance_to(canvas_pos) >= min_step
                }) {
                    points.push(canvas_pos);
                }
                selection_modified = apply_lasso_selection(
                    source,
                    view,
                    policy,
                    points,
                    *selection_mode,
                    baseline,
                    hits.layout,
                    &mut self.selection_scratch,
                );
            }
            InteractionMode::CuttingEdges {
                polyline,
                hit_edges,
                hit_branches,
            } => {
                let prev = polyline.last().copied().unwrap_or(canvas_pos);
                let min_step = if releasing {
                    0.0
                } else {
                    2.0 / view.viewport.zoom.max(0.05)
                };
                if prev != canvas_pos && prev.distance_to(canvas_pos) >= min_step {
                    extend_cut_hits(
                        source,
                        view,
                        policy,
                        [prev, canvas_pos],
                        hits.layout,
                        hit_edges,
                        hit_branches,
                    );
                    polyline.push(canvas_pos);
                }
            }
            InteractionMode::Connecting {
                from,
                kind,
                phase,
                current_canvas,
                reconnecting,
                snapped_target,
                cycle_cache,
                ..
            } => {
                *current_canvas = canvas_pos;
                if let ConnectPhase::Pressed {
                    start_view,
                    dragged,
                    ..
                } = phase
                {
                    *dragged |= moved_past_threshold(
                        *start_view,
                        pos,
                        settings.connection_drag_threshold_px,
                    );
                    if !*dragged {
                        self.track_pointer(sample, view);
                        return self.idle_output();
                    }
                }
                let prev = snapped_target
                    .as_ref()
                    .and_then(|(ep, decision)| decision.is_allowed().then_some(*ep));
                *snapped_target = resolve_connection_target(
                    source,
                    view,
                    sample,
                    *from,
                    *kind,
                    prev,
                    *reconnecting,
                    cycle_cache.as_ref(),
                    policy,
                    validator,
                    self.profile,
                    hits.plan,
                    hits.pointer_occluded,
                    &mut self.connect_candidates,
                );
            }
        }
        if selection_modified {
            events.push(selection_changed(&view.selection));
        }
        self.track_pointer(sample, view);
        CanvasEffects {
            redraw: true,
            needs_tick: self.auto_pan_active(view, sample),
            ..self.idle_output()
        }
    }

    fn activate_pending<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &CanvasView,
        pos: ViewPoint,
        policy: &GraphPolicy,
    ) {
        let settings = self.profile.gestures;
        let threshold = match self.mode {
            InteractionMode::PendingClick { start_view, .. }
            | InteractionMode::PendingLabelDrag { start_view, .. }
            | InteractionMode::PendingGroupResize { start_view, .. }
            | InteractionMode::PendingResize { start_view, .. } => {
                (start_view, settings.node_drag_threshold_px)
            }
            InteractionMode::PendingBend { start_view, .. } => {
                (start_view, settings.connection_drag_threshold_px)
            }
            InteractionMode::PendingMarquee { start_view, .. }
            | InteractionMode::PendingLasso { start_view, .. } => {
                (start_view, settings.canvas_drag_threshold_px)
            }
            _ => return,
        };
        if !moved_past_threshold(threshold.0, pos, threshold.1) {
            return;
        }
        self.mode = match std::mem::replace(&mut self.mode, InteractionMode::SuppressedClick) {
            InteractionMode::PendingClick {
                node,
                start_canvas,
                draggable,
                carry_members,
                mut display_offsets,
                ..
            } => {
                if !draggable
                    || !source
                        .node(node)
                        .is_some_and(|n| view.can_drag_node(policy, &n))
                {
                    InteractionMode::SuppressedClick
                } else {
                    NodeDrag::new(
                        source,
                        view,
                        node,
                        start_canvas,
                        carry_members,
                        policy,
                        settings,
                    )
                    .map_or(InteractionMode::SuppressedClick, |mut drag| {
                        display_offsets.retain(|id, _| drag.moving_nodes.contains(id));
                        drag.display_offsets = display_offsets;
                        InteractionMode::DraggingNodes(Box::new(drag))
                    })
                }
            }
            InteractionMode::PendingResize { state, .. } => InteractionMode::ResizingNode(state),
            InteractionMode::PendingGroupResize { state, .. } => {
                InteractionMode::ResizingGroup(state)
            }
            InteractionMode::PendingLabelDrag { state, .. } => {
                InteractionMode::DraggingEdgeLabel(state)
            }
            InteractionMode::PendingBend { state, .. } => InteractionMode::BendingEdge(state),
            InteractionMode::PendingMarquee {
                start_canvas,
                selection_mode,
                baseline,
                ..
            } => InteractionMode::Marquee {
                start_canvas,
                current_canvas: start_canvas,
                selection_mode,
                baseline,
            },
            InteractionMode::PendingLasso {
                start_canvas,
                selection_mode,
                baseline,
                ..
            } => {
                let mut points = Vec::with_capacity(64);
                points.push(start_canvas);
                InteractionMode::Lassoing {
                    points,
                    selection_mode,
                    baseline,
                }
            }
            mode => mode,
        };
    }
}

fn moved_past_threshold(start: ViewPoint, current: ViewPoint, threshold_px: f32) -> bool {
    start != current && start.distance_to(current) >= threshold_px.max(0.0)
}

pub(super) fn selection_changed(selection: &Selection) -> CanvasEvent {
    CanvasEvent::SelectionChanged {
        selection: selection.clone(),
        origin: ChangeOrigin::User,
    }
}

impl NodeDrag {
    pub(super) fn display_delta(&self, id: crate::NodeId) -> CanvasPoint {
        self.delta + self.display_offsets.get(&id).copied().unwrap_or_default()
    }

    pub(super) fn clear_drop(&mut self) {
        self.drop_preview = None;
        self.container_overrides.clear();
        self.fitted_containers.clear();
    }

    fn new<S: GraphSource + ?Sized>(
        source: &S,
        view: &CanvasView,
        node: crate::NodeId,
        start_canvas: CanvasPoint,
        carry_members: bool,
        policy: &GraphPolicy,
        settings: crate::profile::GestureSettings,
    ) -> Option<Self> {
        let mut candidates = vec![node];
        if view.selection.nodes.contains(&node) {
            candidates.extend(
                view.selection
                    .nodes
                    .iter()
                    .copied()
                    .filter(|&id| id != node),
            );
        }
        let mut primary_nodes = Vec::new();
        let mut has_locked_selection = false;
        let mut moving = Vec::new();
        for id in candidates {
            if !view.is_node_effectively_visible(id) {
                continue;
            }
            if source
                .node(id)
                .is_some_and(|n| view.can_drag_node(policy, &n))
            {
                primary_nodes.push(id);
                moving.push(id);
            } else {
                has_locked_selection = true;
            }
        }
        if carry_members && settings.carry_branch_subtree && primary_nodes.len() > 1 {
            // Collapse selected branch descendants whose ancestor is already being carried so
            // `drag_roots` and single-root reparent/merge guards reflect subtree roots cleanly.
            let selected_roots: FxHashSet<_> = primary_nodes.iter().copied().collect();
            let mut has_selected_ancestor = view.selected_ancestor(&selected_roots);
            primary_nodes.retain(|&id| !has_selected_ancestor(id));
        }
        let mut drag = Self {
            snap_scratch: Default::default(),
            display_offsets: Default::default(),
            primary_nodes,
            has_locked_selection,
            carry_members,
            origins: Vec::new(),
            branch_excluded: FxHashSet::default(),
            moving_nodes: FxHashSet::default(),
            carried_followers: FxHashSet::default(),
            start_canvas,
            delta: CanvasPoint::default(),
            raw_delta: CanvasPoint::default(),
            guides: Vec::new(),
            spacing: Vec::new(),
            locks: AlignmentSnapLocks::default(),
            drop_preview: None,
            container_overrides: Default::default(),
            fitted_containers: BTreeMap::new(),
        };
        drag.rebuild_carry(source, view, policy, settings, moving)
            .then_some(drag)
    }

    pub(super) fn rebuild_carry<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &CanvasView,
        policy: &GraphPolicy,
        settings: crate::GestureSettings,
        mut moving: Vec<crate::NodeId>,
    ) -> bool {
        let carry_settings = if self.carry_members {
            settings
        } else {
            crate::profile::GestureSettings {
                carry_container_members: false,
                carry_branch_subtree: false,
                ..settings
            }
        };
        expand_drag_carry(source, view, policy, carry_settings, &mut moving);
        let origins: Vec<_> = moving
            .iter()
            .filter_map(|&id| view.view_resting_pos(id).map(|pos| (id, pos)))
            .collect();
        if origins.is_empty() || origins.len() != moving.len() {
            return false;
        }
        let moving_nodes: FxHashSet<_> = origins.iter().map(|&(id, _)| id).collect();
        let carried_followers = moving_nodes
            .iter()
            .copied()
            .filter(|&id| !view.is_node_effectively_visible(id))
            .collect();
        let mut branch_excluded = FxHashSet::default();
        let mut stack = moving;
        while let Some(id) = stack.pop() {
            if branch_excluded.insert(id) {
                stack.extend(view.hierarchy_children(id).copied());
            }
        }
        self.display_offsets
            .retain(|id, _| moving_nodes.contains(id));
        self.origins = origins;
        self.moving_nodes = moving_nodes;
        self.carried_followers = carried_followers;
        self.branch_excluded = branch_excluded;
        self.clear_drop();
        self.locks = AlignmentSnapLocks::default();
        true
    }

    fn update<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &CanvasView,
        sample: PointerSample,
        canvas_pos: CanvasPoint,
        profile: CanvasProfile,
        hits: GestureHits<'_>,
    ) {
        let mut raw = canvas_pos - self.start_canvas;
        self.raw_delta = raw;
        // Recover the press slop continuously over the next threshold of travel.
        let distance = raw.x.hypot(raw.y) * view.viewport.zoom;
        let threshold = profile.gestures.node_drag_threshold_px;
        if threshold > 0. && distance > 0. && distance < 2. * threshold {
            let remaining = (2. - distance / threshold).min(1.);
            raw = raw.scale((1. - threshold * remaining * remaining / distance).max(0.));
        }
        let locked_axis = sample.modifiers.shift.then(|| {
            if raw.x.abs() >= raw.y.abs() {
                raw.y = 0.0;
                AlignmentAxis::Horizontal
            } else {
                raw.x = 0.0;
                AlignmentAxis::Vertical
            }
        });
        let mut settings = profile.gestures;
        if sample.modifiers.alt {
            settings.grid_snap = None;
            settings.alignment_snap_px = None;
        }
        let scratch = &mut self.snap_scratch;
        scratch.origins.clear();
        scratch.origins.extend(
            self.origins
                .iter()
                .copied()
                .filter(|(id, _)| !self.carried_followers.contains(id)),
        );
        scratch.guides = std::mem::take(&mut self.guides);
        scratch.spacing = std::mem::take(&mut self.spacing);
        let (mut snapped, mut guides, mut spacing, mut locks) = snap_drag_delta_with_config(
            settings,
            source,
            view,
            sample.viewport_size,
            scratch,
            raw,
            self.locks,
        );
        if let Some(axis) = locked_axis
            && let Some(&(id, origin)) = self.origins.first()
        {
            let center = view
                .node_rect(source, id)
                .and_then(crate::CanvasRect::center)
                .unwrap_or(origin);
            let coordinate = match axis {
                AlignmentAxis::Horizontal => {
                    snapped.y = 0.0;
                    locks.y = None;
                    center.y
                }
                AlignmentAxis::Vertical => {
                    snapped.x = 0.0;
                    locks.x = None;
                    center.x
                }
            };
            guides.retain(|guide| guide.axis != axis);
            spacing.retain(|guide| guide.axis == axis);
            guides.push(AlignmentGuide { axis, coordinate });
        }
        if hits.pointer_occluded {
            self.clear_drop();
            self.delta = clamp_drag_delta_to_extents(
                source,
                view,
                &self.origins,
                &self.moving_nodes,
                &self.container_overrides,
                snapped,
            )
            .unwrap_or_default();
            self.guides = guides;
            self.guides.clear();
            self.spacing = spacing;
            self.spacing.clear();
            self.locks = AlignmentSnapLocks::default();
            return;
        }
        let mut rules = profile.drop;
        if self.has_locked_selection {
            // Locked selections count for the multi-node rules but cannot enter a semantic batch.
            rules.merge_mode = DropMergeMode::Disabled;
            rules.child_zone = ChildDropZoneMode::Disabled;
            rules.enable_sibling_reorder = false;
            rules.set_edge_drop_mode(super::EdgeDropMode::Disabled);
        }
        let subject = DragSubject::Nodes(&self.primary_nodes);
        let (mut preview, container) = evaluate_drop_with_container(
            source,
            view,
            canvas_pos,
            subject,
            &self.branch_excluded,
            &self.moving_nodes,
            rules,
            sample.modifiers,
            view.viewport.zoom,
            super::safe_drop_rect(view, sample.viewport_size, profile.camera.safe_insets),
            hits.layout,
            self.drop_preview,
        );
        let host_only = preview.intent.is_host_only();
        let container = if host_only { None } else { container };
        assigned_containers(
            source,
            &self.primary_nodes,
            &self.moving_nodes,
            container,
            &mut self.container_overrides,
        );
        let origins = &self.origins;
        let moving_nodes = &self.moving_nodes;
        let clamp = |containers: &crate::FxHashMap<_, _>| {
            clamp_drag_delta_to_extents(source, view, origins, moving_nodes, containers, snapped)
        };
        let delta = if let Some(delta) = clamp(&self.container_overrides) {
            delta
        } else {
            self.container_overrides.clear();
            if matches!(preview.intent, DropIntent::InsideContainer { .. }) {
                preview = super::DropPreview::canvas(canvas_pos);
            }
            clamp(&self.container_overrides).unwrap_or_default()
        };
        if delta.x != snapped.x {
            locks.x = None;
            guides.retain(|guide| guide.axis != AlignmentAxis::Vertical);
            spacing.retain(|guide| guide.axis != AlignmentAxis::Horizontal);
        }
        if delta.y != snapped.y {
            locks.y = None;
            guides.retain(|guide| guide.axis != AlignmentAxis::Horizontal);
            spacing.retain(|guide| guide.axis != AlignmentAxis::Vertical);
        }
        if rules.enable_container_drop && matches!(preview.intent, DropIntent::Canvas { .. }) {
            detached_containers(
                source,
                view,
                &self.primary_nodes,
                &self.moving_nodes,
                delta,
                &mut self.container_overrides,
            );
        }
        self.delta = delta;
        self.guides = guides;
        self.spacing = spacing;
        self.locks = locks;
        if rules.enable_detach_zone
            && !self.has_locked_selection
            && (self.primary_nodes.len() == 1 || !rules.single_node_reparent_only)
            && matches!(preview.intent, DropIntent::Canvas { .. })
            && self.raw_delta.distance_to(CanvasPoint::default()) * view.viewport.zoom
                >= rules.detach_distance_px.max(0.0)
            && self
                .primary_nodes
                .iter()
                .any(|&id| source.node(id).is_some_and(|n| n.branch_parent.is_some()))
        {
            preview.intent = DropIntent::DetachBranch { pos: canvas_pos };
        }
        self.drop_preview = Some(preview);
        if host_only
            || !self.origins.iter().any(|(id, _)| {
                source.node(*id).is_some_and(|n| {
                    n.expand_container
                        && self
                            .container_overrides
                            .get(id)
                            .copied()
                            .unwrap_or(n.container)
                            .is_some_and(|owner| !view.locks_node_coordinates(owner))
                })
            })
        {
            self.fitted_containers.clear();
            return;
        }
        let mut proposed = translated_rects(source, view, &self.origins, delta);
        // Arrivals also affect fitting when their coordinates stay at rest.
        for (&node, target) in &self.container_overrides {
            if target.is_some()
                && let Some(rect) = view.node_rect(source, node)
            {
                proposed.entry(node).or_insert(rect);
            }
        }
        self.fitted_containers = expanded_containers(
            source,
            view,
            proposed,
            &self.container_overrides,
            settings.container_drag_header_height,
        );
    }
}

impl ResizeState {
    pub(super) fn update<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &CanvasView,
        sample: PointerSample,
        canvas_pos: CanvasPoint,
        mut settings: crate::profile::GestureSettings,
    ) {
        let CanvasPoint { x, y } = canvas_pos - self.start_canvas;
        if (!self.handle.moves_horizontal() || x == 0.0)
            && (!self.handle.moves_vertical() || y == 0.0)
        {
            self.current_rect = self.initial_rect;
            self.current_pos = self.initial_view_anchor;
            self.current_sizing = self.initial_sizing;
            self.guides.clear();
            self.fitted_containers.clear();
            return;
        }
        if sample.modifiers.alt {
            settings.alignment_snap_px = None;
            settings.grid_snap = None;
        }
        let delta = CanvasPoint::new(x, y);
        let mut resize = super::snap::UniformResize::new(
            self.initial_rect,
            self.handle,
            delta,
            settings,
            sample.modifiers.alt,
        );
        // A locked card can change size but cannot persist a handle-induced translation.
        // Constrain both independent and proportional resizing about its actual anchor.
        let locked = view.locks_node_coordinates(self.node);
        if locked {
            resize.anchor = self.initial_view_anchor;
        }
        let extent = source
            .node(self.node)
            .and_then(|node| super::snap::resize_extent(source, view, &node, None));
        resize.constrain(self.initial_rect, self.initial_sizing, extent);
        let (mut rect, mut guides) = if sample.modifiers.shift {
            let (anchor, scale) = resize.scale();
            (
                super::snap::scaled_rect(self.initial_rect, anchor, scale),
                [None, None],
            )
        } else {
            snap_resize_bounds(
                settings,
                source,
                view,
                sample.viewport_size,
                |id| id == self.node,
                self.initial_rect,
                self.handle,
                delta,
                resize,
                &self.guides,
                &mut self.snap_candidates,
            )
        };
        let pos = if locked {
            let Some(anchored) = crate::node_bounds_checked(
                self.initial_view_anchor,
                rect.size,
                self.initial_origin,
            ) else {
                return;
            };
            if anchored.origin.x != rect.origin.x {
                guides[0] = None;
            }
            if anchored.origin.y != rect.origin.y {
                guides[1] = None;
            }
            rect = anchored;
            self.initial_view_anchor
        } else {
            super::container_fit::position_in_rect(rect, self.initial_origin)
        };
        if !rect.is_positive_finite() || !pos.is_finite() {
            return;
        }
        self.current_rect = rect;
        self.current_pos = if rect == self.initial_rect {
            self.initial_view_anchor
        } else {
            pos
        };
        self.current_sizing = compute_resized_sizing(self.initial_sizing, self.initial_rect, rect);
        self.guides.clear();
        self.guides.extend(guides.into_iter().flatten());
        if rect == self.initial_rect
            || !source.node(self.node).is_some_and(|n| {
                n.expand_container
                    && n.container
                        .is_some_and(|owner| !view.locks_node_coordinates(owner))
            })
        {
            self.fitted_containers.clear();
        } else {
            self.fitted_containers = expanded_containers(
                source,
                view,
                BTreeMap::from([(self.node, rect)]),
                &crate::FxHashMap::default(),
                settings.container_drag_header_height,
            );
        }
    }
}
