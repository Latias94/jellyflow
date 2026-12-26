mod contour;
mod forest;
mod placement;
mod summary;

use crate::projection::{CoordinateFrame, Placements, Point64, PreparedInput, PreparedNode};
use crate::work::WorkBudget;
use crate::{LayoutError, TreeMode, TreeOptions};
use contour::LocalSolver;
pub(crate) use forest::{Branch, Forest};
use jellyflow::{BranchLayoutMode, BranchSide, GraphSource};
use placement::outline;
use std::collections::BTreeMap;

const NONE: u32 = u32::MAX;

pub(crate) fn dense_len(count: usize) -> Result<u32, LayoutError> {
    u32::try_from(count)
        .map_err(|_| LayoutError::AlgorithmFailed("layout index limit exceeded".into()))
}

/// Reusable storage for the ordered forest and non-layered contour passes.
#[derive(Default)]
pub(crate) struct FlexTreeScratch {
    pub(crate) forest: Forest,
    slots: Vec<Slot>,
    sections: Vec<Vec<u32>>,
    local: LocalSolver,
}

#[derive(Clone, Copy)]
struct Bounds {
    min: Point64,
    max: Point64,
}

impl Bounds {
    const EMPTY: Self = Self {
        min: Point64::new(f64::INFINITY, f64::INFINITY),
        max: Point64::new(f64::NEG_INFINITY, f64::NEG_INFINITY),
    };

    fn card(node: &PreparedNode) -> Self {
        let half = Point64::new(
            f64::from(node.size.width) * 0.5,
            f64::from(node.size.height) * 0.5,
        );
        Self {
            min: Point64::new(-half.x, -half.y),
            max: half,
        }
    }

    fn interval(self, pack_x: bool) -> (f64, f64) {
        if pack_x {
            (self.min.x, self.max.x)
        } else {
            (self.min.y, self.max.y)
        }
    }

    fn size(self) -> Point64 {
        self.max.difference(self.min)
    }

    fn center(self) -> Point64 {
        Point64::new(
            (self.min.x + self.max.x) * 0.5,
            (self.min.y + self.max.y) * 0.5,
        )
    }

    fn include(&mut self, other: Self, at: Point64) {
        self.min.x = self.min.x.min(at.x + other.min.x);
        self.min.y = self.min.y.min(at.y + other.min.y);
        self.max.x = self.max.x.max(at.x + other.max.x);
        self.max.y = self.max.y.max(at.y + other.max.y);
    }
}

#[derive(Clone, Copy)]
struct Slot {
    mode: TreeMode,
    section: usize,
    // Relative to the real card center, even for an asymmetric composite leaf.
    bounds: Bounds,
    position: Point64,
}

fn effective_mode(layout: Option<BranchLayoutMode>, inherited: TreeMode) -> TreeMode {
    explicit_mode(layout).unwrap_or(inherited)
}

/// Radial placement is a whole-map algorithm. A nested Radial node in a Tree
/// inherits the enclosing tree orientation and bilateral wing.
fn explicit_mode(layout: Option<BranchLayoutMode>) -> Option<TreeMode> {
    match layout {
        Some(BranchLayoutMode::Right) => Some(TreeMode::Right),
        Some(BranchLayoutMode::Left) => Some(TreeMode::Left),
        Some(BranchLayoutMode::Bilateral) => Some(TreeMode::Bilateral),
        Some(BranchLayoutMode::TopDown) => Some(TreeMode::TopDown),
        Some(BranchLayoutMode::BottomUp) => Some(TreeMode::BottomUp),
        Some(BranchLayoutMode::IndentOutline) => Some(TreeMode::IndentOutline),
        Some(BranchLayoutMode::Radial) | None => None,
        _ => None,
    }
}

impl FlexTreeScratch {
    pub(crate) fn solve<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        input: &PreparedInput,
        options: &TreeOptions,
        geometry: &crate::LayoutGeometry,
        work: &mut WorkBudget,
    ) -> Result<Placements, LayoutError> {
        self.forest.prepare(source, input, options.source, work)?;
        let mut sides = BTreeMap::new();
        self.partition(source, input, options, geometry, work)?;
        if !input.summaries.is_empty() {
            self.solve_summary_components(source, input, options, work, &mut sides)?;
        }
        self.local.reset(input.nodes.len());
        // Reverse section order is a postorder. Each real card occurs once, and each
        // mode boundary contributes one extra leaf, regardless of nesting depth.
        for order in self.sections.iter().rev() {
            let root = order[0] as usize;
            work.charge(order.len())?;
            if self.slots[root].mode == TreeMode::IndentOutline {
                outline(&self.forest, order, &mut self.slots, options);
            } else {
                self.local
                    .tidy(&self.forest, order, &mut self.slots, input, options, work)?;
                if self.slots[root].mode == TreeMode::Bilateral {
                    for child in self.forest.children(order[0]) {
                        let side = if self.local.left[child as usize] {
                            BranchSide::Left
                        } else {
                            BranchSide::Right
                        };
                        sides.insert(input.nodes[child as usize].id, side);
                    }
                }
            }
            // The solver places envelope centers. Recover card centers before exposing
            // this section as a single leaf to the next solver.
            let mut bounds = self.slots[root].bounds;
            // Descendants consume their parent's local center before it becomes a delta.
            for &index in order[1..].iter().rev() {
                let parent = self.forest.parent[index as usize] as usize;
                let parent_center = self.slots[parent].position;
                let slot = &mut self.slots[index as usize];
                let center = slot.position.difference(slot.bounds.center());
                bounds.include(slot.bounds, center);
                slot.position = center.difference(parent_center);
            }
            self.slots[root].bounds = bounds;
        }
        let centers = self.place(input, options, work)?;
        let mut placements = Placements::new(centers, CoordinateFrame::PreserveCanvasCoordinates);
        placements.resolved_sides = sides;
        Ok(placements)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LayoutRequest, projection::PreparedRun};
    use jellyflow::{CanvasPoint, Graph, Node, NodeId};

    #[test]
    fn sections_visit_each_card_once_and_only_duplicate_mode_boundaries_as_leaves() {
        use BranchLayoutMode::{Bilateral, BottomUp, Right, TopDown};
        let mut graph: Graph = Graph::new();
        let mut parent = None;
        for (i, mode) in [
            Some(Right),
            None,
            Some(TopDown),
            Some(TopDown),
            Some(BottomUp),
            Some(Bilateral),
            None,
        ]
        .into_iter()
        .enumerate()
        {
            let mut node = Node::new("node", CanvasPoint::default(), ())
                .with_id(NodeId::from_u64(i as u64 + 1))
                .with_branch_layout(mode);
            node.branch_parent = parent;
            parent = Some(graph.add_node(node));
        }
        let mut scratch = FlexTreeScratch::default();
        let mut work = WorkBudget::new(None);
        let run = PreparedRun::prepare(&graph, &LayoutRequest::default(), &mut work).unwrap();
        scratch
            .solve(
                &graph,
                &run.input,
                &TreeOptions::default(),
                &Default::default(),
                &mut work,
            )
            .unwrap();
        let mut real = [0; 7];
        let mut proxies = [0; 7];
        for (section, order) in scratch.sections.iter().enumerate() {
            for &index in order {
                let i = index as usize;
                let id = run.input.nodes[i].id.as_u128() as usize - 1;
                if section == scratch.slots[i].section {
                    real[id] += 1;
                } else {
                    proxies[id] += 1;
                    assert!(scratch.local.is_leaf(i));
                }
            }
        }
        assert_eq!(real, [1; 7]);
        assert_eq!(proxies, [0, 0, 1, 0, 1, 1, 0]);
    }
}
