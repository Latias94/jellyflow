use rustc_hash::{FxHashMap, FxHashSet};
use std::collections::{BTreeMap, BTreeSet};

use jellyflow::{
    CanvasPoint, CanvasRect, CanvasSize, CanvasView, GraphChange, GraphSource, NodeExtent,
    NodeFacts, NodeId, NodeSizing, fit_container_rect, model::valid_origin,
};
use serde::{Deserialize, Serialize};

use crate::projection::{checked_f32, checked_point, rect_at, resolved_rect};
use crate::{GroupPadding, LayoutGeometry, LayoutResult};

/// Sizing policy governing how container frames are fitted around their members.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ContainerFitMode {
    /// Fit tightly around visible members and padding. Empty frames retain their existing size.
    #[default]
    Tight,
    /// Include the frame's authored bounds in the fit, preserving manually reserved room.
    ExpandOnly,
}

/// Controls frame fitting independently of placement.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct ContainerFitOptions {
    pub mode: ContainerFitMode,
    pub padding: GroupPadding,
    /// These frames retain their authored position and sizing, even with a proposed placement.
    pub pinned_containers: BTreeSet<NodeId>,
    /// Keep this frame's authored position and allow growth around its origin.
    pub anchor_node: Option<NodeId>,
}

impl ContainerFitOptions {
    #[must_use]
    pub fn new(mode: ContainerFitMode, padding: impl Into<GroupPadding>) -> Self {
        Self {
            mode,
            padding: padding.into(),
            ..Self::default()
        }
    }

    #[must_use]
    pub fn with_pinned_containers(mut self, frames: impl IntoIterator<Item = NodeId>) -> Self {
        self.pinned_containers = frames.into_iter().collect();
        self
    }

    #[must_use]
    pub const fn with_anchor_node(mut self, node: NodeId) -> Self {
        self.anchor_node = Some(node);
        self
    }
}

/// Current measurements, effective visibility, and optional proposed node geometry for fitting.
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct ContainerFitGeometry {
    base: LayoutGeometry,
    proposed: Option<ProposedNodes>,
    preapplied_moves: bool,
    restore_pinned_moves: bool,
    pinned_nodes: BTreeSet<NodeId>,
    anchor_node: Option<NodeId>,
}

impl ContainerFitGeometry {
    fn new(base: LayoutGeometry) -> Self {
        Self {
            base,
            ..Self::default()
        }
    }

    /// Uses a layout's measurements, effective visibility, and collapsed header sizes.
    #[must_use]
    pub fn from_geometry(geometry: &LayoutGeometry) -> Self {
        Self::new(geometry.nodes_only())
    }

    /// Fits against the canonical sizes and effective visibility of a synchronized view.
    #[must_use]
    pub fn from_view<S: GraphSource + ?Sized>(source: &S, view: &CanvasView) -> Self {
        Self::new(LayoutGeometry::from_view_nodes(source, view))
    }

    /// Fits against supplied measurements and document visibility.
    #[must_use]
    pub fn from_sizes<S: GraphSource + ?Sized>(
        source: &S,
        sizes: &BTreeMap<NodeId, CanvasSize>,
    ) -> Self {
        let sizes = sizes
            .iter()
            .filter(|&(id, _)| source.node(*id).is_some())
            .map(|(&id, &size)| (id, size))
            .collect();
        Self::new(LayoutGeometry::default().with_node_sizes(sizes))
    }

    /// Restricts fitting to these nodes and their containing frames at current positions.
    #[must_use]
    pub fn with_affected_nodes<S: GraphSource + ?Sized>(
        mut self,
        source: &S,
        nodes: impl IntoIterator<Item = NodeId>,
    ) -> Self {
        self.proposed = Some(
            nodes
                .into_iter()
                .filter_map(|id| {
                    let node = source.node(id)?;
                    Some((
                        id,
                        ProposedNode {
                            pos: self.base.position_of(&node),
                            size: None,
                            preserve_frame: false,
                        },
                    ))
                })
                .collect(),
        );
        self.preapplied_moves = false;
        self.restore_pinned_moves = false;
        self
    }

    /// Fits frames affected by the proposed moves. This includes outer frames when an empty
    /// inner frame moves. The input moves can be applied before the returned fitting edits.
    #[must_use]
    pub fn after_moves<S: GraphSource + ?Sized>(
        source: &S,
        view: &CanvasView,
        moves: &[(NodeId, CanvasPoint)],
    ) -> Self {
        let mut geometry = Self::from_view(source, view);
        geometry.proposed = Some(
            moves
                .iter()
                .map(|&(id, pos)| {
                    (
                        id,
                        ProposedNode {
                            pos,
                            size: None,
                            preserve_frame: false,
                        },
                    )
                })
                .collect(),
        );
        geometry.preapplied_moves = true;
        geometry.restore_pinned_moves = true;
        geometry
    }

    /// Fits frames affected by a layout result, including its pins and anchor. Use
    /// [`LayoutResult::into_changes`] to apply placement and fitting in a single deduplicated batch.
    #[must_use]
    pub fn from_layout<S: GraphSource + ?Sized>(
        source: &S,
        base_geometry: &LayoutGeometry,
        result: &LayoutResult,
    ) -> Self {
        let mut base = base_geometry.nodes_only();
        base.collapsed_containers.extend(
            result
                .collapsed_containers
                .iter()
                .map(|(&id, &size)| (id, size)),
        );
        Self {
            base,
            proposed: Some(result.proposed_nodes(source)),
            preapplied_moves: true,
            pinned_nodes: result.pinned_nodes.clone(),
            anchor_node: result.anchor_node,
            ..Self::default()
        }
    }

    /// Sets the fallback size of nodes without authored sizes or measurements.
    #[must_use]
    pub fn with_default_node_size(mut self, size: CanvasSize) -> Self {
        self.base.default_node_size = size;
        self
    }
}

/// Fits affected visible frames around their visible members, innermost first. Stationary members
/// contribute their current bounds. Pinned frames contribute their authored bounds. Visible
/// collapsed frames contribute their header, or their expanded bounds when constrained to their
/// parent. Hidden frames carry visible member bounds through to their visible ancestors.
/// Invalid member geometry skips fitting its frame and ancestors.
#[must_use]
pub fn fit_containers<S: GraphSource + ?Sized>(
    source: &S,
    geometry: &ContainerFitGeometry,
    options: &ContainerFitOptions,
) -> Vec<GraphChange> {
    try_fit_containers(source, geometry, options).changes
}

/// Frames with invalid member bounds are listed in deterministic ID order.
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct FitContainersReport {
    pub changes: Vec<GraphChange>,
    pub skipped_containers: Vec<NodeId>,
}

/// Report invalid occupied frames and their affected ancestors.
#[must_use]
pub fn try_fit_containers<S: GraphSource + ?Sized>(
    source: &S,
    geometry: &ContainerFitGeometry,
    options: &ContainerFitOptions,
) -> FitContainersReport {
    let fitted = fit_frames(
        source,
        &geometry.base,
        geometry.proposed.as_ref(),
        options,
        &geometry.pinned_nodes,
        geometry.anchor_node,
        true,
    );
    let mut moves = Vec::new();
    if geometry.restore_pinned_moves
        && let Some(proposed) = &geometry.proposed
    {
        moves.extend(options.pinned_containers.iter().filter_map(|&id| {
            let placed = proposed.get(&id)?;
            let node = source.node(id)?;
            let pos = geometry.base.position_of(&node);
            (node.is_container && pos.is_finite() && placed.pos != pos).then_some((id, pos))
        }));
    }
    let mut sizes = Vec::new();
    let mut skipped_containers = Vec::new();
    for (id, fit) in fitted {
        let (Some(fit), Some(node)) = (fit, source.node(id)) else {
            skipped_containers.push(id);
            continue;
        };
        let before = geometry
            .preapplied_moves
            .then_some(geometry.proposed.as_ref())
            .flatten()
            .and_then(|proposed| proposed.get(&id))
            .map_or(node.pos, |proposed| proposed.pos);
        if fit.pos != before {
            moves.push((id, fit.pos));
        }
        if fit.sizing != node.sizing {
            sizes.push(GraphChange::ResizeNode {
                node: id,
                sizing: fit.sizing,
            });
        }
    }
    if !moves.is_empty() {
        sizes.insert(0, GraphChange::MoveNodes(moves));
    }
    FitContainersReport {
        changes: sizes,
        skipped_containers,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ProposedNode {
    pub pos: CanvasPoint,
    pub size: Option<CanvasSize>,
    pub preserve_frame: bool,
}

pub(crate) type ProposedNodes = BTreeMap<NodeId, ProposedNode>;

pub(crate) struct FittedFrame {
    pub rect: CanvasRect,
    pub pos: CanvasPoint,
    pub sizing: NodeSizing,
}

// An occupied frame with no valid fit suppresses its proposed layout geometry during application.
pub(crate) fn fit_frames<S: GraphSource + ?Sized>(
    source: &S,
    base: &LayoutGeometry,
    proposed: Option<&ProposedNodes>,
    options: &ContainerFitOptions,
    layout_pins: &BTreeSet<NodeId>,
    layout_anchor: Option<NodeId>,
    include_moves: bool,
) -> BTreeMap<NodeId, Option<FittedFrame>> {
    if proposed.is_some_and(BTreeMap::is_empty)
        || !options.padding.is_valid()
        || !base.default_node_size.is_positive_finite()
    {
        return BTreeMap::new();
    }
    let mut frames = Vec::new();
    let mut frame_indices = FxHashMap::default();
    let mut cards = Vec::new();
    source.for_each_node(&mut |mut node| {
        node.pos = base.position_of(&node);
        let visible = base.is_visible(&node);
        let collapsed = base.is_container_collapsed(&node);
        if !node.is_container && (!visible || node.container.is_none()) {
            return;
        }
        let placed = proposed.and_then(|nodes| nodes.get(&node.id));
        let dirty = visible && (proposed.is_none() || placed.is_some());
        let pinned = layout_pins.contains(&node.id)
            || (node.is_container && options.pinned_containers.contains(&node.id));
        let anchored = !include_moves
            || layout_anchor == Some(node.id)
            || (node.is_container && options.anchor_node == Some(node.id));
        let mut from_view_rect = false;
        let current = if visible && node.sizing.is_valid() && valid_origin(node.origin) {
            if node.is_container
                && let Some(&rect) = base.view_container_rects.get(&node.id)
            {
                from_view_rect = true;
                rect.is_positive_finite().then_some(rect)
            } else {
                resolved_rect(&node, &base.node_sizes, base.default_node_size)
                    .ok()
                    .map(|(rect, _)| rect)
            }
        } else {
            None
        };
        let rect = match placed {
            Some(placed) if !pinned => current.and_then(|rect| {
                let pos = if anchored { node.pos } else { placed.pos };
                let size = placed
                    .size
                    .filter(|_| {
                        !collapsed
                            && (node.is_container
                                || base
                                    .node_sizes
                                    .get(&node.id)
                                    .is_none_or(|size| !size.is_positive_finite()))
                    })
                    .unwrap_or(rect.size);
                rect_at(pos, size, node.origin)
            }),
            _ => current,
        };
        if node.is_container {
            let contribution = |expanded: CanvasRect| {
                let size = if node.extent == NodeExtent::Container {
                    expanded.size
                } else {
                    base.collapsed_container_size(&node, expanded.size)
                        .unwrap_or(expanded.size)
                };
                let rect = CanvasRect::new(expanded.origin, size);
                rect.is_positive_finite().then_some(rect)
            };
            frame_indices.insert(node.id, frames.len());
            frames.push(Frame {
                id: node.id,
                parent: node.container,
                current: current.and_then(contribution),
                proposed: rect.and_then(contribution),
                pos: node.pos,
                sizing: node.sizing,
                from_view_rect,
                origin: node.origin,
                visible,
                collapsed,
                pinned,
                anchored,
                dirty,
                preserve_frame: placed.is_some_and(|placed| placed.preserve_frame),
                members: MemberBounds::default(),
            });
        } else if let Some(parent) = node.container {
            cards.push((parent, rect, dirty));
        }
    });

    let parents: Vec<_> = frames
        .iter()
        .map(|frame| frame.parent.and_then(|id| frame_indices.get(&id).copied()))
        .collect();
    let order = children_first(&parents);
    let mut blocked = vec![false; frames.len()];
    if base.visible_nodes.is_none() {
        for &index in order.iter().rev() {
            blocked[index] = parents[index].is_some_and(|p| blocked[p] || frames[p].collapsed);
        }
    }
    for (parent, rect, dirty) in cards {
        if let Some(&index) = frame_indices.get(&parent)
            && !blocked[index]
            && (!frames[index].collapsed
                || (base.visible_nodes.is_some() && !frames[index].visible))
        {
            frames[index].members.add(rect, dirty);
        }
    }
    let mut fitted = BTreeMap::new();
    for index in order {
        if blocked[index] {
            continue;
        }
        let frame = &frames[index];
        let occupied = frame.members.invalid || frame.members.rect.is_some();
        let dirty = frame.dirty || frame.members.dirty;
        let rect = if !frame.visible {
            frame.members.rect
        } else if frame.pinned {
            frame.current
        } else if frame.collapsed || frame.preserve_frame {
            frame.proposed
        } else if dirty && occupied {
            let fit = frame.fit(options);
            let rect = fit.as_ref().map(|(_, rect)| *rect);
            fitted.insert(frame.id, fit.map(|(fit, _)| fit));
            rect
        } else if frame.members.invalid {
            None
        } else {
            frame.proposed
        };
        if (frame.visible || occupied)
            && let Some(parent) = parents[index]
            && (!frames[parent].collapsed || !frames[parent].visible)
        {
            frames[parent].members.add(rect, dirty);
        }
    }
    fitted
}

struct Frame {
    id: NodeId,
    parent: Option<NodeId>,
    current: Option<CanvasRect>,
    proposed: Option<CanvasRect>,
    pos: CanvasPoint,
    sizing: NodeSizing,
    from_view_rect: bool,
    origin: (f32, f32),
    visible: bool,
    collapsed: bool,
    pinned: bool,
    anchored: bool,
    dirty: bool,
    preserve_frame: bool,
    members: MemberBounds,
}

impl Frame {
    fn fit(&self, options: &ContainerFitOptions) -> Option<(FittedFrame, CanvasRect)> {
        let current = self.current?;
        let members = self.members.rect?;
        let padded = padded_bounds(members, options.padding)?;
        let fit = if options.mode == ContainerFitMode::ExpandOnly {
            if current.contains_rect(padded) {
                return Some((
                    FittedFrame {
                        rect: current,
                        pos: self.pos,
                        sizing: if self.from_view_rect {
                            NodeSizing::fixed_size(current.size)
                        } else {
                            self.sizing
                        },
                    },
                    current,
                ));
            }
            let mut expanded = current.union(padded)?;
            // Keep the authored minimum even if reconstructing an extent from its endpoints
            // rounds down.
            expanded.size.width = expanded.size.width.max(current.size.width);
            expanded.size.height = expanded.size.height.max(current.size.height);
            expanded
        } else {
            padded
        };
        let (rect, pos) = if self.anchored {
            (
                anchored_bounds(self.pos, self.origin, current.size, fit)?,
                self.pos,
            )
        } else {
            let pos = checked_point(
                f64::from(fit.left()) + f64::from(fit.size.width) * f64::from(self.origin.0),
                f64::from(fit.top()) + f64::from(fit.size.height) * f64::from(self.origin.1),
            )?;
            (fit, pos)
        };
        Some((
            FittedFrame {
                rect,
                pos,
                sizing: NodeSizing::fixed_size(rect.size),
            },
            rect,
        ))
    }
}

#[derive(Default)]
struct MemberBounds {
    rect: Option<CanvasRect>,
    dirty: bool,
    invalid: bool,
}

impl MemberBounds {
    fn add(&mut self, rect: Option<CanvasRect>, dirty: bool) {
        self.dirty |= dirty;
        if !self.invalid {
            self.rect = rect.and_then(|rect| match self.rect {
                None => Some(rect),
                Some(bounds) => bounds.union(rect),
            });
            self.invalid = self.rect.is_none();
        }
    }
}

/// Extend document moves with the descendants carried by each collapsed frame. An outer frame
/// owns a nested translation, so a hidden descendant receives the shift only once.
pub(crate) fn carry_collapsed_members<S: GraphSource + ?Sized>(
    source: &S,
    moves: &mut Vec<(NodeId, CanvasPoint)>,
    collapsed: impl Fn(NodeId) -> bool,
    position: impl Fn(&NodeFacts<'_>) -> CanvasPoint,
    hidden: impl Fn(&NodeFacts<'_>) -> bool,
    retain: impl Fn(&NodeFacts<'_>, CanvasPoint, CanvasPoint) -> bool,
) -> Option<()> {
    let owners: BTreeMap<_, _> = moves
        .iter()
        .copied()
        .filter(|&(id, _)| collapsed(id))
        .collect();
    if owners.is_empty() {
        return Some(());
    }
    let indexed = source.index_capabilities().container_children;
    let mut children = FxHashMap::<_, Vec<_>>::default();
    if !indexed {
        source.for_each_node(&mut |node| {
            if let Some(parent) = node.container {
                children.entry(parent).or_default().push(node.id);
            }
        });
    }
    let mut carried = BTreeMap::new();
    let mut pending = Vec::new();
    let mut visited = FxHashSet::default();
    for (&id, &pos) in &owners {
        let owner = source.node(id)?;
        let mut ancestor = owner.container;
        let mut seen = FxHashSet::from_iter([id]);
        while let Some(parent) =
            ancestor.filter(|parent| seen.insert(*parent) && !owners.contains_key(parent))
        {
            ancestor = source.node(parent).and_then(|node| node.container);
        }
        if ancestor.is_some() {
            continue;
        }

        let old = position(&owner);
        let delta_x = f64::from(pos.x) - f64::from(old.x);
        let delta_y = f64::from(pos.y) - f64::from(old.y);
        pending.push(id);
        while let Some(child) = pending.pop() {
            if !visited.insert(child) {
                continue;
            }
            if indexed {
                source.for_each_container_child(child, &mut |id| pending.push(id));
            } else if let Some(children) = children.get(&child) {
                pending.extend(children);
            }
            if child != id
                && let Some(node) = source.node(child)
                && hidden(&node)
            {
                let old = position(&node);
                let pos = checked_point(f64::from(old.x) + delta_x, f64::from(old.y) + delta_y)?;
                carried.insert(child, (pos, retain(&node, pos, old)));
            }
        }
    }
    moves.retain(|(id, _)| !carried.contains_key(id));
    moves.extend(
        carried
            .into_iter()
            .filter_map(|(id, (pos, keep))| keep.then_some((id, pos))),
    );
    Some(())
}

pub(crate) fn children_first(parents: &[Option<usize>]) -> Vec<usize> {
    let mut pending = vec![0; parents.len()];
    for &parent in parents.iter().flatten() {
        pending[parent] += 1;
    }
    let mut order: Vec<_> = (0..parents.len())
        .filter(|&index| pending[index] == 0)
        .collect();
    let mut cursor = 0;
    while let Some(&index) = order.get(cursor) {
        cursor += 1;
        if let Some(parent) = parents[index] {
            pending[parent] -= 1;
            if pending[parent] == 0 {
                order.push(parent);
            }
        }
    }
    order
}

pub(crate) fn padded_bounds(inner: CanvasRect, padding: GroupPadding) -> Option<CanvasRect> {
    fit_container_rect(None, inner, padding.into())
}

pub(crate) fn anchored_bounds(
    pos: CanvasPoint,
    origin: (f32, f32),
    minimum: CanvasSize,
    inner: CanvasRect,
) -> Option<CanvasRect> {
    fn extent(pos: f32, origin: f32, min: f32, max: f32, size: f32) -> Option<f32> {
        let before = f64::from(pos) - f64::from(min);
        let after = f64::from(max) - f64::from(pos);
        let origin = f64::from(origin);
        let mut extent = f64::from(size);
        if before > 0.0 {
            extent = extent.max(before / origin);
        }
        if after > 0.0 {
            extent = extent.max(after / (1.0 - origin));
        }
        let rounded = checked_f32(extent)?;
        Some(if f64::from(rounded) < extent {
            rounded.next_up()
        } else {
            rounded
        })
    }
    let width = extent(pos.x, origin.0, inner.left(), inner.right(), minimum.width)?;
    let height = extent(pos.y, origin.1, inner.top(), inner.bottom(), minimum.height)?;
    rect_at(pos, CanvasSize::new(width, height), origin)
}
