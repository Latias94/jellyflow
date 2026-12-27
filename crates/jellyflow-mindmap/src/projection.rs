//! A read-only projection of visibility and candidate resting geometry.
use crate::queries::RestingLayouts;
use jellyflow::{
    CanvasEngine, CanvasRect, CanvasSize, CanvasView, CollapsedContainerSizing, GraphSource,
    NodeFacts, NodeId, RevealPlan, RevealRestore, RevealTarget, node_bounds_checked,
};
use rustc_hash::{FxHashMap, FxHashSet};
use std::collections::BTreeMap;

#[cfg(test)]
mod tests;

// Rect-only plans need the camera settings and occluders, but no graph, indexes,
// presentation or animation state. Keep this off the stack on small wasm hosts.
pub(crate) fn camera_at(
    engine: &CanvasEngine,
    viewport: jellyflow::ViewportTransform,
) -> Box<CanvasEngine> {
    let mut camera = Box::new(CanvasEngine::new(*engine.profile()));
    camera.set_viewport_size(engine.viewport_size());
    camera.set_viewport(viewport);
    camera.set_occluders(engine.occluders());
    camera.set_minimap_override(Some(engine.minimap_panel_rect()), None);
    camera
}

// Failed speculative solves must leave even an unsynchronized live view intact.
pub(crate) fn fresh_projection<S: GraphSource + ?Sized>(
    source: &S,
    engine: &CanvasEngine,
) -> Option<Box<CanvasEngine>> {
    (!engine.is_spatially_synced_with(source)).then(|| engine.spatial_projection(source))
}

#[derive(Default)]
pub(crate) struct Overrides {
    folds: FxHashMap<NodeId, bool>,
    containers: FxHashMap<NodeId, bool>,
    focus: Option<Option<NodeId>>,
}

impl Overrides {
    pub fn toggle(view: &CanvasView, id: NodeId) -> Self {
        let mut changes = Self::default();
        changes.folds.insert(id, !view.is_collapsed(id));
        changes
    }

    pub fn reveal(plan: &RevealPlan) -> Self {
        Self {
            folds: plan
                .unfolded_ancestors
                .iter()
                .map(|&id| (id, false))
                .collect(),
            containers: plan
                .unfolded_containers
                .iter()
                .map(|&id| (id, false))
                .collect(),
            focus: plan.exit_focus_root.then_some(None),
        }
    }

    pub fn restore<S: GraphSource + ?Sized>(
        source: &S,
        view: &CanvasView,
        restore: &RevealRestore,
    ) -> Self {
        // The earliest override wins. Missing overrides inherit the current document.
        let previous = |ids: &[NodeId],
                        values: &[(NodeId, Option<bool>)],
                        default: fn(&NodeFacts<'_>) -> bool| {
            let prior: FxHashMap<_, _> = values.iter().rev().copied().collect();
            ids.iter()
                .filter_map(|&id| {
                    let node = source.node(id)?;
                    Some((
                        id,
                        prior
                            .get(&id)
                            .copied()
                            .flatten()
                            .unwrap_or_else(|| default(&node)),
                    ))
                })
                .collect()
        };
        Self {
            folds: previous(
                &restore.unfolded_ancestors,
                &restore.previous_fold_overrides,
                |n| n.collapsed,
            ),
            containers: previous(
                &restore.unfolded_containers,
                &restore.previous_container_fold_overrides,
                |n| n.container_collapsed,
            ),
            focus: restore
                .previous_focus_root
                .flatten()
                .filter(|&id| view.focus_root().is_none() && source.node(id).is_some())
                .map(Some),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.folds.is_empty() && self.containers.is_empty() && self.focus.is_none()
    }
}

#[derive(Default, Clone, Copy)]
struct Visibility {
    eligible: bool,
    container: Option<NodeId>,
    // A hidden summary range can block descendants even without a visible proxy.
    branch: Option<Option<NodeId>>,
}

impl Visibility {
    fn visible(self) -> bool {
        self.eligible && self.container.is_none() && self.branch.is_none()
    }
}

pub(crate) struct SpeculativeView<'a> {
    pub base: &'a CanvasView,
    overrides: Overrides,
    visibility: FxHashMap<NodeId, Visibility>,
    collapsed_container_sizes: BTreeMap<NodeId, CanvasSize>,
    collapsed_container_sizing: Option<CollapsedContainerSizing>,
}

impl<'a> SpeculativeView<'a> {
    pub fn live(base: &'a CanvasView) -> Self {
        Self {
            base,
            overrides: Overrides::default(),
            visibility: FxHashMap::default(),
            collapsed_container_sizes: BTreeMap::new(),
            collapsed_container_sizing: None,
        }
    }

    pub fn with_collapsed_container_sizing(mut self, sizing: CollapsedContainerSizing) -> Self {
        self.collapsed_container_sizing = Some(sizing);
        self
    }

    pub fn project<S: GraphSource + ?Sized>(
        source: &S,
        base: &'a CanvasView,
        overrides: Overrides,
    ) -> Self {
        let mut view = Self {
            overrides,
            ..Self::live(base)
        };
        if view.overrides.is_empty() {
            return view;
        }
        let focus = view.focus_root();
        let scope = focus.map(|root| {
            let mut ids = FxHashSet::from_iter(base.descendants(root));
            ids.insert(root);
            ids
        });
        let in_scope = |id| scope.as_ref().is_none_or(|ids| ids.contains(&id));
        let mut visibility = FxHashMap::default();
        // The outermost in-scope container fold propagates even through hidden
        // or out-of-scope members, independently of the branch walk.
        walk(
            source,
            |n| n.container,
            |node, inherited: Option<NodeId>| {
                if !in_scope(node.id) {
                    return inherited;
                }
                visibility.insert(
                    node.id,
                    Visibility {
                        eligible: !node.hidden && !base.is_view_hidden(node.id),
                        container: inherited,
                        branch: None,
                    },
                );
                inherited.or_else(|| view.is_container_collapsed(node.id).then_some(node.id))
            },
        );
        // Summary targets are siblings with the same inherited branch block.
        // Their container eligibility is known before this pass starts.
        walk(
            source,
            |n| n.hierarchy_parent().filter(|_| focus != Some(n.id)),
            |node, (mut block, nearest): (Option<Option<NodeId>>, Option<NodeId>)| {
                let id = node.id;
                if !in_scope(id) {
                    return (None, None);
                }
                if block.is_none()
                    && focus != Some(id)
                    && let Some(summary) = node.branch_summary
                    && !summary.targets.iter().any(|id| {
                        visibility
                            .get(id)
                            .is_some_and(|v| v.eligible && v.container.is_none())
                    })
                {
                    block = Some(nearest);
                }
                let state = visibility.get_mut(&id).expect("in-scope node");
                state.branch = block;
                let nearest = state.visible().then_some(id).or(nearest);
                let children =
                    block.or_else(|| (state.eligible && view.is_collapsed(id)).then_some(Some(id)));
                (children, nearest)
            },
        );
        view.visibility = visibility;
        if !view.preserves_container_rects() && !base.view_container_rect_overrides().is_empty() {
            view.collapsed_container_sizes = base.save_state().collapsed_container_sizes;
        }
        view
    }

    pub fn focus_root(&self) -> Option<NodeId> {
        self.overrides
            .focus
            .unwrap_or_else(|| self.base.focus_root())
    }

    pub fn is_collapsed(&self, id: NodeId) -> bool {
        self.overrides
            .folds
            .get(&id)
            .copied()
            .unwrap_or_else(|| self.base.is_collapsed(id))
    }

    pub fn is_container_collapsed(&self, id: NodeId) -> bool {
        self.overrides
            .containers
            .get(&id)
            .copied()
            .unwrap_or_else(|| self.base.is_container_collapsed(id))
    }

    pub fn is_node_effectively_visible(&self, id: NodeId) -> bool {
        if self.overrides.is_empty() {
            self.base.is_node_effectively_visible(id)
        } else {
            self.visibility.get(&id).is_some_and(|v| v.visible())
        }
    }

    pub fn visible_endpoint_or_proxy(&self, id: NodeId) -> Option<NodeId> {
        if self.overrides.is_empty() {
            return self.base.visible_endpoint_or_proxy(id);
        }
        let mut pending = vec![id];
        let mut seen = FxHashSet::default();
        while let Some(next) = pending.pop() {
            let Some(state) = self.visibility.get(&next) else {
                continue;
            };
            if state.visible() {
                return Some(next);
            }
            if state.eligible && seen.insert(next) {
                pending.extend(state.branch.flatten());
                pending.extend(state.container);
            }
        }
        None
    }

    pub(crate) fn preserves_container_rects(&self) -> bool {
        self.base.is_projected_view() || self.focus_root() == self.base.focus_root()
    }

    fn clears_container_rect_override(&self, id: NodeId) -> bool {
        !self.preserves_container_rects()
            && self.base.view_container_rect_overrides().contains_key(&id)
    }

    fn canonical_size(&self, node: &NodeFacts<'_>) -> CanvasSize {
        let (width, height) = self
            .base
            .canonical_axis_measured_size(node.id)
            .unwrap_or_default();
        node.sizing
            .resolve_axes([width, height], self.base.default_node_size())
    }

    pub fn header_size<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        id: NodeId,
    ) -> Option<CanvasSize> {
        if !self.is_container_collapsed(id) {
            return None;
        }
        if self.clears_container_rect_override(id) {
            if let Some(&size) = self.collapsed_container_sizes.get(&id) {
                return Some(size);
            }
            let node = source.node(id)?;
            let expanded = self.canonical_size(&node);
            let base_header = || {
                if self.base.is_container_collapsed(id) {
                    self.base.node_rect(source, id).map(|rect| rect.size)
                } else {
                    self.base.collapsed_container_rect(id).map(|rect| rect.size)
                }
            };
            let resolved = match self.collapsed_container_sizing {
                Some(CollapsedContainerSizing::HeaderHeight { height }) => {
                    CanvasSize::new(expanded.width, collapsed_dimension(height))
                }
                Some(CollapsedContainerSizing::Fixed { width, height }) => {
                    CanvasSize::new(collapsed_dimension(width), collapsed_dimension(height))
                }
                Some(_) => base_header()?,
                None => {
                    let header = base_header()?;
                    let overridden = self.base.view_container_rect_overrides().get(&id)?;
                    if header.width == overridden.size.width {
                        CanvasSize::new(expanded.width, header.height)
                    } else {
                        header
                    }
                }
            };
            return Some(if resolved.is_positive_finite() {
                resolved
            } else {
                expanded
            });
        }
        if self.base.is_container_collapsed(id) {
            return Some(self.base.node_rect(source, id)?.size);
        }
        self.base.collapsed_container_rect(id).map(|rect| rect.size)
    }

    pub fn resting_target<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        layouts: &RestingLayouts,
        target: RevealTarget,
    ) -> Option<CanvasRect> {
        let id = match target {
            RevealTarget::CanvasRect(rect) => return Some(rect),
            RevealTarget::Node(id) | RevealTarget::NodeSubRect { node: id, .. } => id,
            _ => return None,
        };
        if !self.is_node_effectively_visible(id) {
            return None;
        }
        let node = source.node(id)?;
        let expanded = if node.is_container
            && self.preserves_container_rects()
            && let Some(&rect) = self.base.view_container_rect_overrides().get(&id)
            && rect.is_positive_finite()
        {
            rect
        } else {
            // A scope root can lock coordinates while only positioning descendants.
            let pos = if self.base.projected_layout_owner(id).is_some() {
                self.base.view_resting_pos(id)?
            } else {
                layouts
                    .values()
                    .rev()
                    .find_map(|map| map.get(&id))
                    .copied()
                    .unwrap_or(node.pos)
            };
            let size = if node.is_container && self.clears_container_rect_override(id) {
                self.canonical_size(&node)
            } else {
                self.base.expanded_node_rect(id)?.size
            };
            node_bounds_checked(pos, size, node.origin)?
        };
        if let RevealTarget::NodeSubRect { local_rect, .. } = target {
            return local_rect.translated(expanded.origin);
        }
        let header = self
            .header_size(source, id)
            .filter(|&size| CanvasRect::new(expanded.origin, size).is_positive_finite());
        Some(CanvasRect::new(
            expanded.origin,
            header.unwrap_or(expanded.size),
        ))
    }
}

fn collapsed_dimension(value: f32) -> f32 {
    const FALLBACK: f32 = 44.0;
    if value.is_finite() && value > 0.0 {
        value
    } else {
        FALLBACK
    }
}

// Iterative parent-first evaluation shares ancestor suffixes on deep trees. As in
// CanvasView, the lowest ID in a rootless cycle serves as a synthetic root.
fn walk<S: GraphSource + ?Sized, T: Copy + Default>(
    source: &S,
    parent: impl Fn(&NodeFacts<'_>) -> Option<NodeId>,
    mut visit: impl FnMut(&NodeFacts<'_>, T) -> T,
) {
    enum Mark<T> {
        Visiting(usize),
        Done(T),
    }
    let mut marks = FxHashMap::default();
    let mut path = Vec::new();
    source.for_each_node(&mut |node| {
        if marks.contains_key(&node.id) {
            return;
        }
        let mut cursor = parent(&node);
        marks.insert(node.id, Mark::Visiting(0));
        path.push(node.id);
        let mut inherited = T::default();
        while let Some(id) = cursor {
            if let Some(mark) = marks.get(&id) {
                let start = match *mark {
                    Mark::Done(cached) => {
                        inherited = cached;
                        break;
                    }
                    Mark::Visiting(start) => start,
                };
                let cycle = &path[start..];
                let last = cycle
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, id)| *id)
                    .unwrap()
                    .0;
                // Walk from the synthetic root toward its children, then
                // inherit from the actual cycle entry, not the final visit.
                for &id in cycle[..=last]
                    .iter()
                    .rev()
                    .chain(cycle[last + 1..].iter().rev())
                {
                    inherited = visit(&source.node(id).expect("visited cycle node"), inherited);
                    marks.insert(id, Mark::Done(inherited));
                }
                let Mark::Done(entry) = marks[&path[start]] else {
                    unreachable!()
                };
                inherited = entry;
                path.truncate(start);
                break;
            }
            let Some(facts) = source.node(id) else { break };
            marks.insert(id, Mark::Visiting(path.len()));
            path.push(id);
            cursor = parent(&facts);
        }
        for id in path.drain(..).rev() {
            inherited = if id == node.id {
                visit(&node, inherited)
            } else {
                visit(&source.node(id).expect("visited node"), inherited)
            };
            marks.insert(id, Mark::Done(inherited));
        }
    });
}

#[cfg(test)]
mod compact_reveal_tests {
    use super::*;
    use jellyflow::{CanvasPoint, Graph, LayoutCoordinatePolicy, Node};

    #[test]
    fn compact_reveal_uses_new_layout_for_a_scope_root_that_only_projects_its_child() {
        let mut graph: Graph = Graph::new();
        let card = || Node::new("card", CanvasPoint::default(), ());
        let root = graph.add_node(card());
        let child = graph.add_node(card().with_branch_parent(root, 0));
        let mut engine = CanvasEngine::default();
        engine.set_layout_coordinate_policy(LayoutCoordinatePolicy::ProjectedNodesOnly);
        let projected = CanvasPoint::new(700., 10.);
        engine.apply_projected_scope_patch(&graph, root, [(child, projected)], [], [], true, false);
        let stale = CanvasPoint::new(9000., 0.);
        let mut layouts = RestingLayouts::new();
        layouts.entry(root).or_default().insert(root, stale);
        engine.replace_fold_compaction_overrides(layouts.clone(), false);
        assert!(engine.view().is_node_projected(root));
        assert_eq!(engine.view().view_resting_pos(root), Some(stale));

        let view = SpeculativeView::live(engine.view());
        let target = |id, layouts: &RestingLayouts| {
            view.resting_target(&graph, layouts, RevealTarget::Node(id))
                .unwrap()
                .origin
        };
        let next = CanvasPoint::new(80., 40.);
        layouts
            .entry(root)
            .or_default()
            .extend([(root, next), (child, next)]);
        assert_eq!(target(root, &layouts), next);
        assert_eq!(target(child, &layouts), projected);
        assert_eq!(target(root, &RestingLayouts::new()), CanvasPoint::default());
    }
}
