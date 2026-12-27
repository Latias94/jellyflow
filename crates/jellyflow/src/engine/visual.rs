//! Paint-only transitions. Semantic state remains authoritative at both endpoints.
use super::CanvasEngine;
use crate::{
    CanvasView, ExitGhostPolicy, ExitGhostReason, ExitingEdgeItem, ExitingNodeItem, FramePlan,
    GraphSource, NodeEmphasis, NodeId, NodeLayoutItem, OpticalMotionPolicy, ViewEdgeId,
};
use rustc_hash::{FxHashMap, FxHashSet};
use std::collections::VecDeque;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Channel {
    Hover(NodeId),
    Handles(NodeId),
    Hot(NodeId, crate::HandlePosition),
    Resize(NodeId, crate::ResizeHandle),
    GroupResize(crate::ResizeHandle),
    Bend(crate::EdgeId),
    Reconnect(crate::EdgeId, crate::EdgeEndpoint),
    Lift(NodeId),
    Dim(NodeId),
    EdgeHover(ViewEdgeId),
    EdgeDim(ViewEdgeId),
    Drop,
}

impl Channel {
    fn handle(target: crate::HitTarget) -> Option<Self> {
        use crate::HitTarget as Hit;
        match target {
            Hit::Resize(id, h) => Some(Self::Resize(id, h)),
            Hit::GroupResize(h) => Some(Self::GroupResize(h)),
            Hit::Bend(id) => Some(Self::Bend(id)),
            Hit::Reconnect(id, end) => Some(Self::Reconnect(id, end)),
            _ => None,
        }
    }

    fn tau(self, policy: OpticalMotionPolicy) -> f32 {
        match self {
            Self::Resize(..)
            | Self::GroupResize(_)
            | Self::Bend(_)
            | Self::Reconnect(..)
            | Self::Hot(..)
            | Self::Hover(_)
            | Self::Handles(_)
            | Self::EdgeHover(_) => policy.hover_tau_secs,
            Self::Dim(_) | Self::EdgeDim(_) => policy.emphasis_tau_secs,
            Self::Lift(_) => policy.drag_lift_tau_secs,
            Self::Drop => policy.drop_preview_tau_secs,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Fade {
    value: f32,
    target: bool,
}

#[derive(Clone, Debug, Default)]
pub(super) struct OpticalTracker {
    policy: OpticalMotionPolicy,
    channels: FxHashMap<Channel, Fade>,
    hover: Option<NodeId>,
    edge: Option<ViewEdgeId>,
    handles: Option<NodeId>,
    handle: Option<Channel>,
    hot: Option<(NodeId, crate::HandlePosition)>,
    // The handle owner is resolved only once the next frame has been laid out.
    settle_handles: bool,
    settle_emphasis: bool,
    dragged: FxHashSet<NodeId>,
    dropping: bool,
    emphasis_active: bool,
    // set_emphasis_mode has no GraphSource. Resolve the graph-dependent reach
    // at the next sync, including when a tick arrives before the next mount.
    pub(super) emphasis_pending: bool,
}

impl OpticalTracker {
    pub(super) fn active(&self) -> bool {
        self.emphasis_pending || !self.channels.is_empty()
    }

    pub(super) fn configure(&mut self, policy: OpticalMotionPolicy) {
        self.policy = policy;
        if !self.can_dim() {
            self.emphasis_pending = false;
        }
        let mut budget = policy.max_active_channels;
        self.channels.retain(|key, _| {
            let tau = key.tau(policy);
            if budget == 0 || !tau.is_finite() || tau <= 0.0 {
                return false;
            }
            budget -= 1;
            true
        });
    }

    fn can_dim(&self) -> bool {
        self.policy.max_active_channels > 0
            && self.policy.emphasis_tau_secs.is_finite()
            && self.policy.emphasis_tau_secs > 0.0
    }

    fn change(&mut self, key: Channel, target: bool) {
        if !target && matches!(key, Channel::Handles(_) | Channel::Drop) {
            self.channels.remove(&key);
            return;
        }
        let tau = key.tau(self.policy);
        let value = self
            .channels
            .remove(&key)
            .map_or(f32::from(!target), |f| f.value);
        if tau.is_finite()
            && tau > 0.0
            && self.channels.len() < self.policy.max_active_channels
            && value != f32::from(target)
        {
            self.channels.insert(key, Fade { value, target });
        }
    }

    fn switch<T: Copy + Eq>(&mut self, old: Option<T>, new: Option<T>, key: fn(T) -> Channel) {
        if old != new {
            if let Some(id) = old {
                self.change(key(id), false);
            }
            if let Some(id) = new {
                self.change(key(id), true);
            }
        }
    }

    fn value(&self, key: Channel, target: bool) -> f32 {
        self.channels
            .get(&key)
            .map_or(f32::from(target), |fade| fade.value)
    }

    pub(super) fn advance(&mut self, dt: f32) -> bool {
        if !self.active() {
            return false;
        }
        self.channels.retain(|key, fade| {
            let target = f32::from(fade.target);
            fade.value += (target - fade.value)
                * OpticalMotionPolicy::transition_factor(dt, key.tau(self.policy), fade.target);
            (target - fade.value).abs() > 0.004
        });
        true
    }

    pub(super) fn prune<S: GraphSource + ?Sized>(&mut self, view: &CanvasView, source: &S) {
        self.channels.retain(|key, _| match *key {
            Channel::GroupResize(_) => true,
            Channel::Bend(id) | Channel::Reconnect(id, _) => {
                edge_visible(view, source, ViewEdgeId::Authored(id))
            }
            Channel::Resize(id, _)
            | Channel::Hot(id, _)
            | Channel::Hover(id)
            | Channel::Handles(id)
            | Channel::Lift(id)
            | Channel::Dim(id) => view.is_node_effectively_visible(id),
            Channel::EdgeHover(id) | Channel::EdgeDim(id) => edge_visible(view, source, id),
            Channel::Drop => true,
        });
        self.handles = self
            .handles
            .filter(|&id| view.is_node_effectively_visible(id));
    }

    fn set_hot(&mut self, hot: Option<(NodeId, crate::HandlePosition)>) {
        if !self.settle_handles {
            self.switch(self.hot, hot, |(n, s)| Channel::Hot(n, s));
        }
        self.hot = hot;
    }
    pub(super) fn set_handles(&mut self, handles: Option<NodeId>) {
        if !self.settle_handles {
            self.switch(self.handles, handles, Channel::Handles);
        }
        self.handles = handles;
    }

    pub(super) fn paint_node(&self, node: &mut NodeLayoutItem) {
        let id = node.id;
        node.hover_progress = self.value(Channel::Hover(id), node.hovered);
        node.emphasis_dim = self.value(Channel::Dim(id), node.emphasis == NodeEmphasis::Dimmed);
        node.drag_elevation = self.value(Channel::Lift(id), self.dragged.contains(&id));
        node.hover_handle_progress = self.value(Channel::Handles(id), self.handles == Some(id));
    }
}

fn edge_visible<S: GraphSource + ?Sized>(view: &CanvasView, source: &S, edge: ViewEdgeId) -> bool {
    match edge {
        ViewEdgeId::Authored(id) => source
            .edge(id)
            .is_some_and(|e| !e.hidden && view.resolve_effective_edge_endpoints(&e).is_some()),
        ViewEdgeId::Structural(child) => view.structural_route(child).is_some(),
    }
}

#[derive(Clone, Debug)]
// Inline geometry avoids a heap allocation for each disappearing group.
#[allow(clippy::large_enum_variant)]
enum Ghost {
    Node(ExitingNodeItem),
    Edge(ExitingEdgeItem),
    Trunk(crate::ExitingTrunkItem),
}

#[derive(Clone, Copy, Debug)]
struct PaintedNode {
    id: NodeId,
    is_container: bool,
    dimmed: bool,
}

#[derive(Clone, Copy, Debug)]
struct PaintedEdge {
    id: ViewEdgeId,
    source: NodeId,
    target: NodeId,
    dimmed: bool,
}

#[derive(Debug, Clone, Copy)]
struct PaintedEdgeDescriptor {
    lod_opacity: f32,
    proxied: bool,
    hide_markers: bool,
    simplified_lod: bool,
    source_marker: crate::EdgeMarkerKind,
    target_marker: crate::EdgeMarkerKind,
    source_marker_backoff_px: f32,
    target_marker_backoff_px: f32,

    group: Option<crate::TrunkGroupKey>,
    view_edge: ViewEdgeId,
    kind: crate::EdgeKind,
    branch_depth: u16,
    root_branch: Option<NodeId>,
    path: crate::EdgePathRef,
    route: Option<usize>,
}
/// Keep only the identities of mounted cards and route references from the last paint.
/// Each retained Arc pins the exact version painted before any cache pruning.
#[derive(Clone, Debug, Default)]
pub(super) struct ExitingScene {
    policy: ExitGhostPolicy,
    nodes: Vec<PaintedNode>,
    edges: Vec<PaintedEdgeDescriptor>,
    trunks: Vec<crate::ExitingTrunkItem>,
    pending_trunks: Vec<crate::ExitingTrunkItem>,
    survivors: FxHashSet<crate::TrunkGroupKey>,
    routes: Vec<crate::view::RetainedRoute>,
    generation: u64,
    commands: Option<std::sync::Arc<Vec<crate::PathCommand>>>,
    spare: Option<std::sync::Arc<Vec<crate::PathCommand>>>,
    emphasis_edges: Vec<PaintedEdge>,
    ghosts: VecDeque<Ghost>,
    // Keep allocations after a fade. Frames held by the renderer pin their own paths.
    ghost_commands: Vec<std::sync::Arc<crate::EdgePath>>,
}

impl ExitingScene {
    pub(super) fn rotate(&mut self, plan: &mut crate::EdgePaintPlan) {
        if self
            .commands
            .as_ref()
            .is_some_and(|c| std::sync::Arc::ptr_eq(c, &plan.dynamic_commands))
        {
            let mut spare = self.spare.take().unwrap_or_default();
            std::mem::swap(&mut spare, &mut plan.dynamic_commands);
            self.spare = Some(spare);
        }
    }

    pub(super) fn clear_ghosts(&mut self) {
        self.ghosts.clear();
        self.pending_trunks.clear();
    }

    pub(super) fn active(&self) -> bool {
        !self.ghosts.is_empty() || !self.pending_trunks.is_empty()
    }

    pub(super) fn configure(&mut self, policy: ExitGhostPolicy) {
        self.policy = policy;
        self.ghost_commands.truncate(policy.max_ghosts);
        if !self.enabled() {
            self.clear_ghosts();
            self.edges.clear();
            self.trunks.clear();
            self.survivors.clear();
            self.routes.clear();
            self.commands = None;
            self.spare = None;
        }
        while self.ghosts.len() > policy.max_ghosts {
            self.ghosts.pop_front();
        }
    }

    fn enabled(&self) -> bool {
        self.policy.enabled
            && self.policy.duration_secs.is_finite()
            && self.policy.duration_secs > 0.0
            && self.policy.max_ghosts > 0
    }

    pub(super) fn advance(&mut self, dt: f32) -> bool {
        if !self.active() {
            return false;
        }
        let step = dt / self.policy.duration_secs;
        let scale = self.policy.scale_target;
        self.pending_trunks.retain_mut(|t| {
            t.opacity = (t.opacity - step).max(0.);
            t.opacity > 0.
        });
        self.ghosts.retain_mut(|ghost| match ghost {
            Ghost::Node(node) => {
                node.opacity = (node.opacity - step).max(0.0);
                if scale.is_finite() {
                    node.scale =
                        1.0 - (1.0 - scale.clamp(0.0, 1.0)) * (1.0 - node.opacity * node.opacity);
                }
                node.opacity > 0.0
            }
            Ghost::Trunk(t) => {
                t.opacity = (t.opacity - step).max(0.);
                t.opacity > 0.
            }
            Ghost::Edge(edge) => {
                edge.opacity = (edge.opacity - step).max(0.0);
                edge.opacity > 0.0
            }
        });
        true
    }

    fn project(&self, frame: &mut FramePlan) {
        for ghost in &self.ghosts {
            match ghost {
                Ghost::Node(node) => {
                    if let Some(rect) = crate::scene::project_rect(frame.viewport, node.canvas_rect)
                    {
                        frame.exiting_nodes.push(ExitingNodeItem {
                            opacity: node.opacity * node.opacity,
                            screen_top_left: rect.origin,
                            screen_size: rect.size,
                            ..*node
                        });
                    }
                }
                Ghost::Trunk(t) => frame.exiting_trunks.push(crate::ExitingTrunkItem {
                    opacity: t.opacity * t.opacity,
                    ..*t
                }),
                Ghost::Edge(edge) => frame.exiting_edges.push(ExitingEdgeItem {
                    opacity: edge.opacity * edge.opacity,
                    path: edge.path.clone(),
                    ..*edge
                }),
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Snapshot(Vec<Ghost>, Option<ExitGhostReason>);

impl CanvasEngine {
    /// Finish camera, layout and paint motion without changing motion preferences.
    /// A coast stops at its current position. Held gestures remain under host control.
    pub fn settle_animations(&mut self) -> crate::CanvasEffects {
        self.resume_camera_hover();
        self.overscroll_return = false;
        let moving = self.animator.is_active()
            || self
                .camera_settings(self.viewport_size)
                .constrain(self.viewport())
                .is_some_and(|v| v != self.viewport());
        let mut effects = crate::CanvasEffects::default();
        if moving {
            let target = self.viewport_destination();
            self.animator.cancel();
            self.keyboard_reveal = None;
            effects = self.update_viewport(target, self.motion_origin);
        }
        // Reconcile held gestures on release. A previously queued setter event or
        // debounce can be delivered immediately through the normal timer path.
        if self.pending_viewport_settle_wake().is_some() {
            self.flush_settle(&mut effects);
        }

        let layout = self.is_layout_animating();
        let preview = !self.view.drag_preview_overrides.is_empty();
        if layout || preview {
            self.layout_animator.clear();
            self.preview_animator.clear();
            self.view.set_drag_preview_overrides([]);
            self.layout_generation = self.layout_generation.wrapping_add(1);
            self.invalidate_native_hits();
            self.text_surface = None;
            self.drop_probe_dirty = true;
            effects.redraw = true;
            if layout {
                effects
                    .events
                    .push(crate::CanvasEvent::LayoutAnimationSettled);
            }
        }

        self.refresh_optical();
        effects.redraw |= self.optical.active() || self.exiting.active();
        self.optical.channels.clear();
        self.optical.settle_emphasis |= self.optical.emphasis_pending;
        self.optical.emphasis_pending = false;
        self.optical.settle_handles |= effects.redraw;
        self.exiting.clear_ghosts();
        self.finish_effects(effects)
    }

    // A stationary pointer resumes at rest, without scheduling a second animation
    // after the camera has finished or the host explicitly settled motion.
    pub(super) fn restore_optical_hover(&mut self) {
        let (node, edge) = self.controller.optical_hover();
        self.optical.hover = node;
        self.optical.edge = edge;
        if let Some(node) = node {
            self.optical.channels.remove(&Channel::Hover(node));
        }
        if let Some(edge) = edge {
            self.optical.channels.remove(&Channel::EdgeHover(edge));
        }
    }

    pub(super) fn clear_group_handle(&mut self) {
        // Group handles belong to a specific set of selected nodes.
        self.optical
            .channels
            .retain(|key, _| !matches!(key, Channel::GroupResize(_)));
        if matches!(self.optical.handle, Some(Channel::GroupResize(_))) {
            self.optical.handle = None;
        }
        if matches!(
            self.hovered_part().map(|part| part.target()),
            Some(crate::HitTarget::GroupResize(_))
        ) {
            self.controller.clear_hover();
        }
    }

    pub(super) fn refresh_optical(&mut self) {
        let tracker = &mut self.optical;
        let (node, edge) = self.controller.optical_hover();
        if tracker.hover != node {
            tracker.settle_handles = false;
        }
        tracker.switch(tracker.hover, node, Channel::Hover);
        tracker.switch(tracker.edge, edge, Channel::EdgeHover);
        if tracker.hover != node
            && tracker.handles == tracker.hover
            && node.is_none()
            && self.view.selection.nodes.len() != 1
        {
            tracker.set_handles(None);
        }
        tracker.set_hot(match self.controller.hovered_part() {
            Some(crate::CanvasPart::NodeConnectHandle { node, side }) => Some((node, side)),
            _ => None,
        });
        let active = self.controller.active_handle().and_then(Channel::handle);
        let handle = active.or_else(|| {
            self.controller
                .hovered_part()
                .and_then(|part| Channel::handle(part.target()))
        });
        tracker.switch(tracker.handle, handle, std::convert::identity);
        if let Some(active) = active {
            tracker.channels.remove(&active);
        }
        tracker.handle = handle;
        tracker.hover = node;
        tracker.edge = edge;
        let dropping = self.controller.active_drop().is_some();
        if dropping != tracker.dropping {
            tracker.change(Channel::Drop, dropping);
            tracker.dropping = dropping;
        }
        let mut released = Vec::new();
        tracker.dragged.retain(|&id| {
            if self.controller.drag_delta_for(id).is_some()
                && self.view.is_node_effectively_visible(id)
            {
                return true;
            }
            released.push(id);
            false
        });
        for id in released {
            tracker.change(Channel::Lift(id), false);
        }
        for id in self.controller.visual_node_ids() {
            if self.controller.drag_delta_for(id).is_some()
                && self.view.is_node_effectively_visible(id)
                && tracker.dragged.insert(id)
            {
                tracker.change(Channel::Lift(id), true);
            }
        }
    }

    pub(super) fn paint_visuals(&mut self, frame: &mut FramePlan) {
        let tracker = &mut self.optical;
        let handles = frame
            .connect_handles()
            .first()
            .or(frame.active_connect_handle.as_ref())
            .map(|h| h.node);
        tracker.set_handles(handles);
        let hot = match frame.presentation.hovered_target {
            crate::HitTarget::Connect(node, side) => Some((node, side)),
            _ => None,
        }
        .filter(|&(node, side)| {
            frame
                .connect_handles()
                .iter()
                .any(|h| (h.node, h.side) == (node, side))
        });
        tracker.set_hot(hot);
        let visible = |channel: Channel| match channel {
            Channel::Resize(id, h) => frame
                .resize_handles()
                .iter()
                .any(|i| i.node == id && i.handle == h),
            Channel::GroupResize(h) => frame.group_resize_handles().iter().any(|i| i.handle == h),
            Channel::Bend(id) => frame.bend_handles().iter().any(|i| i.edge == id),
            Channel::Reconnect(id, end) => frame
                .reconnect_knobs()
                .iter()
                .any(|i| i.edge == id && i.endpoint == end),
            Channel::Hot(n, s) => frame
                .connect_handles()
                .iter()
                .any(|h| (h.node, h.side) == (n, s)),
            _ => true,
        };
        tracker.channels.retain(|channel, _| visible(*channel));
        tracker.handle = tracker.handle.filter(|&h| visible(h));
        let chrome = frame.hit_plan.chrome_mut();
        let progress = |channel| tracker.value(channel, tracker.handle == Some(channel));
        for h in &mut chrome.resize {
            h.hover_progress = progress(Channel::Resize(h.node, h.handle));
        }
        for h in &mut chrome.group_resize {
            h.hover_progress = progress(Channel::GroupResize(h.handle));
        }
        for h in &mut chrome.bends {
            h.hover_progress = progress(Channel::Bend(h.edge));
        }
        for h in &mut chrome.reconnect {
            h.hover_progress = progress(Channel::Reconnect(h.edge, h.endpoint));
        }
        for h in &mut chrome.connects {
            h.hover_progress =
                tracker.value(Channel::Hot(h.node, h.side), hot == Some((h.node, h.side)));
        }
        tracker.settle_handles = false;
        frame.drop_preview_opacity =
            tracker.value(Channel::Drop, frame.presentation.drop_preview.is_some());
        let keep_paths = self.exiting.enabled();
        let track_emphasis = tracker.can_dim();
        self.exiting.nodes.clear();
        for node in frame
            .foreground_nodes
            .iter_mut()
            .chain(&mut frame.backdrop_nodes)
        {
            tracker.paint_node(node);
            if keep_paths || track_emphasis {
                self.exiting.nodes.push(PaintedNode {
                    id: node.id,
                    is_container: node.is_container,
                    dimmed: node.emphasis == NodeEmphasis::Dimmed,
                });
            }
        }
        self.exiting.trunks.clear();
        if keep_paths {
            self.exiting.trunks.extend(
                frame
                    .edge_plan
                    .shared_trunks
                    .iter()
                    .map(|&t| crate::ExitingTrunkItem::capture(&frame.edge_plan, t)),
            );
            let groups = &frame.edge_plan;
            let exits = &mut self.exiting;
            exits.ghosts.retain(
                |g| !matches!(g, Ghost::Trunk(t) if groups.trunk_index(t.trunk.group).is_some()),
            );
            // Replacement edges get their group identity only after routing the new
            // frame. A canceled fade must never evict another ghost from the FIFO.
            for t in exits.pending_trunks.drain(..) {
                if groups.trunk_index(t.trunk.group).is_none() {
                    if exits.ghosts.len() == exits.policy.max_ghosts {
                        exits.ghosts.pop_front();
                    }
                    exits.ghosts.push_back(Ghost::Trunk(t));
                }
            }
        }
        self.exiting.edges.clear();
        self.exiting.routes.clear();
        self.exiting.commands = None;
        self.exiting.generation = frame.edge_plan.generation;
        for b in &mut frame.edge_plan.summary_brackets {
            b.hover_progress = tracker.value(Channel::Hover(b.summary_node), b.hovered);
            b.emphasis_dim = tracker.value(
                Channel::Dim(b.summary_node),
                b.emphasis == NodeEmphasis::Dimmed,
            );
        }
        self.exiting.emphasis_edges.clear();
        for edge in frame
            .edge_plan
            .resting_edges
            .iter_mut()
            .chain(&mut frame.edge_plan.elevated_edges)
        {
            edge.hover_progress = tracker.value(Channel::EdgeHover(edge.view_edge), edge.hovered);
            edge.emphasis_dim = tracker.value(
                Channel::EdgeDim(edge.view_edge),
                edge.emphasis == NodeEmphasis::Dimmed,
            );
            edge.protect_interaction(&frame.presentation);
            if track_emphasis {
                self.exiting.emphasis_edges.push(PaintedEdge {
                    id: edge.view_edge,
                    source: edge.source,
                    target: edge.target,
                    dimmed: edge.emphasis == NodeEmphasis::Dimmed,
                });
            }
            if keep_paths {
                let route = match edge.path {
                    crate::EdgePathRef::Dynamic(_) => {
                        self.exiting
                            .commands
                            .get_or_insert_with(|| frame.edge_plan.dynamic_commands.clone());
                        None
                    }
                    _ => self.view.retained_route(edge.view_edge).map(|r| {
                        let i = self.exiting.routes.len();
                        self.exiting.routes.push(r);
                        i
                    }),
                };
                self.exiting.edges.push(PaintedEdgeDescriptor {
                    lod_opacity: edge.lod_opacity,
                    proxied: edge.proxied,
                    hide_markers: edge.hide_markers,
                    simplified_lod: edge.simplified_lod,
                    source_marker: edge.source_marker,
                    target_marker: edge.target_marker,
                    source_marker_backoff_px: edge.source_marker_backoff_px,
                    target_marker_backoff_px: edge.target_marker_backoff_px,
                    group: edge.trunk_group,
                    view_edge: edge.view_edge,
                    kind: edge.kind,
                    branch_depth: edge.branch_depth,
                    root_branch: edge.root_branch,
                    path: edge.path,
                    route,
                });
            }
        }
        self.exiting.project(frame);
    }

    pub(super) fn request_emphasis(&mut self) {
        self.optical.settle_emphasis = false;
        self.optical.emphasis_pending = self.optical.can_dim()
            && (!self.exiting.nodes.is_empty() || !self.exiting.emphasis_edges.is_empty());
    }

    pub(super) fn refresh_emphasis<S: GraphSource + ?Sized>(&mut self, source: &S) {
        self.optical.emphasis_pending = false;
        let settle = std::mem::take(&mut self.optical.settle_emphasis);
        let reach = self.view.cached_emphasis(source);
        if reach.is_none() && !self.optical.emphasis_active {
            return;
        }
        self.optical.emphasis_active = reach.is_some();
        for PaintedNode {
            id, dimmed: old, ..
        } in &mut self.exiting.nodes
        {
            let dim = reach
                .as_ref()
                .is_some_and(|r| r.node_emphasis(*id) == NodeEmphasis::Dimmed);
            if dim != *old {
                if !settle {
                    self.optical.change(Channel::Dim(*id), dim);
                }
                *old = dim;
            }
        }
        for edge in &mut self.exiting.emphasis_edges {
            let dim = reach.as_ref().is_some_and(|r| match edge.id {
                ViewEdgeId::Authored(id) => r.edge_emphasis(id) == NodeEmphasis::Dimmed,
                ViewEdgeId::Structural(_) => {
                    r.structural_emphasis(self.view.emphasis_mode(), edge.source, edge.target)
                        == NodeEmphasis::Dimmed
                }
            });
            if dim != edge.dimmed {
                if !settle {
                    self.optical.change(Channel::EdgeDim(edge.id), dim);
                }
                edge.dimmed = dim;
            }
        }
    }

    pub(super) fn snapshot_if_topology_changed(
        &self,
        stamp: crate::DocumentStamp,
    ) -> Option<Snapshot> {
        if let (Some(previous), Some(next)) = (self.synced_revisions, stamp.known_revisions())
            && previous.topology == next.topology
        {
            return None;
        }
        Some(self.snapshot_visible(ExitGhostReason::Deleted))
    }

    pub(super) fn snapshot_visible(&self, reason: ExitGhostReason) -> Snapshot {
        if !self.exiting.enabled() {
            return Snapshot::default();
        }
        let mut out = Vec::new();
        for &PaintedNode {
            id, is_container, ..
        } in &self.exiting.nodes
        {
            if let Some(canvas_rect) = self.live_node_rect(id) {
                let (branch_depth, root_branch) = self.view.branch_metadata(id).unwrap_or_default();
                out.push(Ghost::Node(ExitingNodeItem {
                    id,
                    reason,
                    is_container,
                    canvas_rect,
                    screen_top_left: Default::default(),
                    screen_size: Default::default(),
                    opacity: 1.0,
                    scale: 1.0,
                    branch_depth,
                    root_branch,
                }));
            }
        }
        Snapshot(out, Some(reason))
    }

    pub(super) fn finish_projection<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        before: Snapshot,
    ) {
        self.finish_projection_with_animation(source, before, true);
    }

    pub(super) fn finish_projection_with_animation<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        mut before: Snapshot,
        animate: bool,
    ) {
        let view = &self.view;
        let visible = |id| view.is_node_effectively_visible(id);
        let live_edge = |id| edge_visible(view, source, id);
        self.exiting.nodes.retain(|item| visible(item.id));
        self.exiting
            .emphasis_edges
            .retain(|edge| live_edge(edge.id));
        if let Some(reason) = before.1
            && self.exiting.enabled()
        {
            // Only the newest ghosts can survive the FIFO budget. Walk backwards
            // once, then restore painter order before publishing the survivors.
            let first_edge = before.0.len();
            let mut cursor = 0;
            for edge in self
                .exiting
                .edges
                .iter()
                .rev()
                .filter(|e| !live_edge(e.view_edge))
                .take(self.exiting.policy.max_ghosts)
            {
                let path = match edge.path {
                    crate::EdgePathRef::Dynamic(p) => self
                        .exiting
                        .commands
                        .as_ref()
                        .and_then(|c| p.resolve(self.exiting.generation, c)),
                    _ => edge
                        .route
                        .and_then(|i| self.exiting.routes.get(i))
                        .map(|r| r.path().into()),
                };
                if let Some(path) = path {
                    let pool = &mut self.exiting.ghost_commands;
                    let path = if let Some((i, slot)) = pool[cursor..]
                        .iter_mut()
                        .enumerate()
                        .find_map(|(i, p)| std::sync::Arc::get_mut(p).map(|slot| (i, slot)))
                    {
                        let i = cursor + i;
                        cursor = i + 1;
                        slot.commands.clear();
                        slot.commands.extend_from_slice(path.commands);
                        slot.label = path.label;
                        pool[i].clone()
                    } else {
                        let owned = std::sync::Arc::new(path.to_owned());
                        if pool.len() < self.exiting.policy.max_ghosts {
                            pool.push(owned.clone());
                        }
                        cursor = pool.len();
                        owned
                    };
                    before.0.push(Ghost::Edge(ExitingEdgeItem {
                        trunk_group: edge.group,
                        lod_opacity: edge.lod_opacity,
                        proxied: edge.proxied,
                        hide_markers: edge.hide_markers,
                        simplified_lod: edge.simplified_lod,
                        source_marker: edge.source_marker,
                        target_marker: edge.target_marker,
                        source_marker_backoff_px: edge.source_marker_backoff_px,
                        target_marker_backoff_px: edge.target_marker_backoff_px,

                        view_edge: edge.view_edge,
                        reason,
                        kind: edge.kind,
                        path,
                        opacity: 1.,
                        branch_depth: edge.branch_depth,
                        root_branch: edge.root_branch,
                    }));
                }
            }
            before.0[first_edge..].reverse();
            let survivors = &mut self.exiting.survivors;
            survivors.clear();
            survivors.extend(
                self.exiting
                    .edges
                    .iter()
                    .filter(|e| live_edge(e.view_edge))
                    .filter_map(|e| e.group),
            );
            self.exiting.trunks.retain(|t| {
                if survivors.contains(&t.trunk.group) {
                    return true;
                }
                self.exiting
                    .pending_trunks
                    .push(crate::ExitingTrunkItem { reason, ..*t });
                false
            });
        }
        self.exiting.edges.retain(|edge| live_edge(edge.view_edge));
        self.exiting.ghosts.retain(|ghost| match ghost {
            Ghost::Trunk(_) => true,
            Ghost::Edge(edge) => !live_edge(edge.view_edge),
            Ghost::Node(node) => {
                if !visible(node.id) {
                    return true;
                }
                if animate
                    && let Some(to) = view.view_resting_pos(node.id)
                    && let Some((_, origin, rect)) = view.visible_node_geometry(node.id)
                {
                    let mut from = to + (node.canvas_rect.origin - rect.origin);
                    if !view.is_container_collapsed(node.id) {
                        from.x += (node.canvas_rect.size.width - rect.size.width) * origin.0;
                        from.y += (node.canvas_rect.size.height - rect.size.height) * origin.1;
                    }
                    self.layout_animator.cancel_node(node.id);
                    self.layout_animator.animate_node(node.id, from, to);
                    self.layout_animator
                        .animate_size(node.id, node.canvas_rect.size, rect.size);
                    self.layout_generation = self.layout_generation.wrapping_add(1);
                }
                false
            }
        });
        for ghost in before.0 {
            let lost = match &ghost {
                Ghost::Node(n) => !visible(n.id),
                Ghost::Trunk(_) => true,
                Ghost::Edge(e) => !live_edge(e.view_edge),
            };
            if lost {
                if self.exiting.ghosts.len() == self.exiting.policy.max_ghosts {
                    self.exiting.ghosts.pop_front();
                }
                self.exiting.ghosts.push_back(ghost);
            }
        }
    }
}

#[test]
fn optical_enter_is_faster_and_absent_chrome_does_not_fade() {
    let mut tracker = OpticalTracker::default();
    tracker.configure(OpticalMotionPolicy::default());
    let id = NodeId::from_u64(1);
    for key in [Channel::Handles(id), Channel::Drop] {
        tracker.change(key, true);
        tracker.advance(0.01);
        tracker.change(key, false);
        assert!(!tracker.active());
    }
    let key = Channel::Hot(id, crate::HandlePosition::Right);
    tracker.change(key, true);
    tracker.advance(0.02);
    let enter = tracker.value(key, true);
    tracker.advance(1.);
    tracker.change(key, false);
    tracker.advance(0.02);
    assert!(enter > 1. - tracker.value(key, false));
    tracker.advance(1.);
    assert!(!tracker.active());
}

#[test]
fn optical_only_paint_retains_no_wire_paths() {
    use crate::{CanvasPoint, Edge, Graph, Node, ViewSize};
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(Node::new("card", CanvasPoint::new(10., 10.), ()));
    let b = graph.add_node(Node::new("card", CanvasPoint::new(400., 150.), ()));
    graph.add_edge(Edge::between_nodes(a, b));
    let mut e = CanvasEngine::default();
    for enabled in [true, false] {
        let mut motion = e.effective_motion();
        motion.exit_ghost.enabled = enabled;
        e.set_motion_profile(motion);
        let mount = e.begin_frame(&graph, ViewSize::new(800., 600.));
        e.finish_frame(&graph, mount, []);
        assert_eq!(e.exiting.edges.len(), usize::from(enabled));
        assert_eq!(e.exiting.emphasis_edges.len(), 1);
    }
}
