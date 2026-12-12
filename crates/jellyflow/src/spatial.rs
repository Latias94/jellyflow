use std::hash::Hash;
use std::ops::ControlFlow;

use rustc_hash::{FxHashMap, FxHashSet};

use crate::geometry::CanvasRect;

const SPATIAL_BASE_CELL_SIZE: f32 = 512.0;
const SPATIAL_LEVEL_FACTOR: f64 = 4.0;
// The coarsest cell is wider than f32::MAX, so any finite rectangle fits in at most four cells.
const MAX_SPATIAL_CELL_LEVEL: u8 = 64;
const MAX_INSERT_CELLS: i64 = 16;
const MAX_QUERY_CELLS_PER_LEVEL: i64 = 1024;
const MAX_SAFE_CELL_COORD: f64 = 4_503_599_627_370_496.0; // 2^52 (exact integer range in f64)

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct SpatialCell {
    level: u8,
    x: i64,
    y: i64,
}

/// Multi-level hierarchical spatial hash grid for fast synchronous 2D bounding-box queries.
///
/// Backed by fast non-cryptographic hashing (`FxHashMap`) and supports zero-allocation scratch
/// buffer queries via [`Self::query_rect_into`].
#[derive(Debug, Clone)]
pub struct HierarchicalSpatialIndex<K> {
    cells: FxHashMap<SpatialCell, Vec<K>>,
    entries: FxHashMap<K, Vec<SpatialCell>>,
    levels: FxHashMap<u8, Vec<K>>,
}

impl<K> Default for HierarchicalSpatialIndex<K> {
    fn default() -> Self {
        Self {
            cells: FxHashMap::default(),
            entries: FxHashMap::default(),
            levels: FxHashMap::default(),
        }
    }
}

impl<K: Copy + Eq + Hash> HierarchicalSpatialIndex<K> {
    /// Inserts or updates `key` covering `bounds`.
    pub fn upsert(&mut self, key: K, bounds: CanvasRect) {
        let Some(next_cells) = bounded_cells_for_rect(bounds, MAX_INSERT_CELLS) else {
            self.remove(key);
            return;
        };
        if let Some(existing) = self.entries.get(&key)
            && *existing == next_cells
        {
            return;
        }
        self.remove(key);
        let level = next_cells.first().map_or(0, |cell| cell.level);
        self.levels.entry(level).or_default().push(key);
        for &cell in &next_cells {
            self.cells.entry(cell).or_default().push(key);
        }
        self.entries.insert(key, next_cells);
    }

    /// Removes `key` from the index.
    pub fn remove(&mut self, key: K) -> bool {
        let Some(cells) = self.entries.remove(&key) else {
            return false;
        };
        if let Some(level) = cells.first().map(|cell| cell.level) {
            let remove_level = self.levels.get_mut(&level).is_some_and(|vec| {
                swap_remove_value(vec, key);
                vec.is_empty()
            });
            if remove_level {
                self.levels.remove(&level);
            }
        }
        for cell in cells {
            let remove_cell = self.cells.get_mut(&cell).is_some_and(|vec| {
                swap_remove_value(vec, key);
                vec.is_empty()
            });
            if remove_cell {
                self.cells.remove(&cell);
            }
        }
        true
    }

    pub fn clear(&mut self) {
        self.cells.clear();
        self.entries.clear();
        self.levels.clear();
    }

    #[must_use]
    pub fn contains(&self, key: K) -> bool {
        self.entries.contains_key(&key)
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Populates `out` with deduplicated candidate keys whose indexed cells intersect `bounds`,
    /// reusing caller-owned `out` and `seen` buffers to avoid steady-state heap allocations.
    pub fn query_rect_into(&self, bounds: CanvasRect, out: &mut Vec<K>, seen: &mut FxHashSet<K>) {
        out.clear();
        seen.clear();
        let _ = self.visit_rect(bounds, |key| {
            if seen.insert(key) {
                out.push(key);
            }
            ControlFlow::Continue(())
        });
    }

    /// Returns whether a candidate in the queried cells passes `predicate`, without allocating.
    /// The predicate can see the same key in several cells and should test exact geometry.
    #[must_use]
    pub fn any_in_rect(&self, bounds: CanvasRect, mut predicate: impl FnMut(K) -> bool) -> bool {
        self.visit_rect(bounds, |key| {
            if predicate(key) {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        })
        .is_break()
    }

    fn visit_rect(
        &self,
        bounds: CanvasRect,
        mut visit: impl FnMut(K) -> ControlFlow<()>,
    ) -> ControlFlow<()> {
        if !bounds.is_finite() || self.entries.is_empty() {
            return ControlFlow::Continue(());
        }
        for (&level, level_keys) in &self.levels {
            match cell_bounds(bounds, level, MAX_QUERY_CELLS_PER_LEVEL) {
                Some((min_x, min_y, max_x, max_y)) => {
                    for y in min_y..=max_y {
                        for x in min_x..=max_x {
                            if let Some(bucket) = self.cells.get(&SpatialCell { level, x, y }) {
                                for &key in bucket {
                                    visit(key)?;
                                }
                            }
                        }
                    }
                }
                None => {
                    for &key in level_keys {
                        visit(key)?;
                    }
                }
            }
        }
        ControlFlow::Continue(())
    }

    /// Synchronously returns deduplicated candidate keys whose indexed cells intersect `bounds`.
    #[must_use]
    pub fn query_rect(&self, bounds: CanvasRect) -> Vec<K> {
        let mut out = Vec::new();
        let mut seen = FxHashSet::default();
        self.query_rect_into(bounds, &mut out, &mut seen);
        out
    }
}

fn swap_remove_value<K: Copy + Eq>(vec: &mut Vec<K>, value: K) {
    if let Some(pos) = vec.iter().position(|&item| item == value) {
        vec.swap_remove(pos);
    }
}

fn bounded_cells_for_rect(bounds: CanvasRect, max_cells: i64) -> Option<Vec<SpatialCell>> {
    if !bounds.is_finite() {
        return None;
    }
    for level in 0..=MAX_SPATIAL_CELL_LEVEL {
        if let Some((min_x, min_y, max_x, max_y)) = cell_bounds(bounds, level, max_cells) {
            let width = i128::from(max_x) - i128::from(min_x) + 1;
            let height = i128::from(max_y) - i128::from(min_y) + 1;
            let mut cells = Vec::with_capacity((width * height) as usize);
            for y in min_y..=max_y {
                for x in min_x..=max_x {
                    cells.push(SpatialCell { level, x, y });
                }
            }
            return Some(cells);
        }
    }
    None
}

fn checked_cell_index(value: f64, cell_size: f64) -> Option<i64> {
    let q = (value / cell_size).floor();
    (q.is_finite() && q.abs() <= MAX_SAFE_CELL_COORD).then_some(q as i64)
}

fn cell_bounds(bounds: CanvasRect, level: u8, limit: i64) -> Option<(i64, i64, i64, i64)> {
    if limit <= 0 || !bounds.is_finite() {
        return None;
    }
    let max = bounds.checked_max()?;
    let cell_size = f64::from(SPATIAL_BASE_CELL_SIZE) * SPATIAL_LEVEL_FACTOR.powi(i32::from(level));
    let min_x = checked_cell_index(f64::from(bounds.origin.x), cell_size)?;
    let min_y = checked_cell_index(f64::from(bounds.origin.y), cell_size)?;
    let max_x = checked_cell_index(f64::from(max.x), cell_size)?;
    let max_y = checked_cell_index(f64::from(max.y), cell_size)?;
    let width = i128::from(max_x) - i128::from(min_x) + 1;
    let height = i128::from(max_y) - i128::from(min_y) + 1;
    (width > 0 && height > 0 && width * height <= i128::from(limit))
        .then_some((min_x, min_y, max_x, max_y))
}
