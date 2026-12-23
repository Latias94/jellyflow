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

#[derive(Debug, Clone)]
struct Entry {
    level_slot: usize,
    origin: SpatialCell,
    width: u8,
    len: u8,
    cells: [u64; 16],
}

impl Entry {
    fn cell(&self, i: u8) -> SpatialCell {
        SpatialCell {
            level: self.origin.level,
            x: self.origin.x + i64::from(i % self.width),
            y: self.origin.y + i64::from(i / self.width),
        }
    }
}
/// Reusable query output and duplicate filter. Results are valid until the next query.
#[derive(Debug, Clone)]
pub struct SpatialQueryScratch<K> {
    pub(crate) keys: Vec<K>,
    seen: FxHashSet<K>,
}
impl<K: Copy + Eq + Hash> SpatialQueryScratch<K> {
    pub(crate) fn reset(&mut self) {
        self.keys.clear();
        self.seen.clear()
    }
    pub(crate) fn push_unique(&mut self, key: K) {
        if self.seen.insert(key) {
            self.keys.push(key);
        }
    }
}
impl<K> Default for SpatialQueryScratch<K> {
    fn default() -> Self {
        Self {
            keys: Vec::new(),
            seen: FxHashSet::default(),
        }
    }
}

/// Reuse shared query storage without holding a lock across reentrant host calls.
pub(crate) type SharedQuery<K> = SharedScratch<SpatialQueryScratch<K>>;
#[derive(Debug)]
pub(crate) struct SharedScratch<K>(std::sync::Mutex<K>);
impl<K: Default> Default for SharedScratch<K> {
    fn default() -> Self {
        Self(Default::default())
    }
}
impl<K: Default> Clone for SharedScratch<K> {
    fn clone(&self) -> Self {
        Self::default()
    }
}
impl<K: Default> SharedScratch<K> {
    pub(crate) fn with<R>(&self, query: impl FnOnce(&mut K) -> R) -> R {
        let mut scratch = self
            .0
            .lock()
            .map(|mut slot| std::mem::take(&mut *slot))
            .unwrap_or_default();
        let result = query(&mut scratch);
        if let Ok(mut slot) = self.0.lock() {
            *slot = scratch;
        }
        result
    }
}

/// Obstacle storage for repeated edge label layouts.
#[derive(Debug, Default)]
pub struct LabelLayoutScratch {
    pub(crate) index: HierarchicalSpatialIndex<usize>,
    pub(crate) occupied: Vec<crate::ViewRect>,
    pub(crate) query: SpatialQueryScratch<usize>,
}

/// Multi-level hierarchical spatial hash grid for fast synchronous 2D bounding-box queries.
///
/// Backed by fast non-cryptographic hashing (`FxHashMap`) and supports zero-allocation scratch
/// buffer queries via [`Self::query_rect_into`].
#[derive(Debug, Clone)]
pub struct HierarchicalSpatialIndex<K> {
    free: Vec<Vec<(K, usize)>>,
    cells: FxHashMap<SpatialCell, Vec<(K, usize)>>,
    entries: FxHashMap<K, Entry>,
    levels: FxHashMap<u8, Vec<K>>,
}

impl<K> Default for HierarchicalSpatialIndex<K> {
    fn default() -> Self {
        Self {
            cells: FxHashMap::default(),
            free: Vec::new(),
            entries: FxHashMap::default(),
            levels: FxHashMap::default(),
        }
    }
}

impl<K: Copy + Eq + Hash> HierarchicalSpatialIndex<K> {
    /// Inserts or updates `key` covering `bounds`.
    pub fn upsert(&mut self, key: K, bounds: CanvasRect) {
        let Some((level, x0, y0, x1, y1)) = covered_cells(bounds) else {
            self.remove(key);
            return;
        };
        let origin = SpatialCell {
            level,
            x: x0,
            y: y0,
        };
        let width = (x1 - x0 + 1) as u8;
        let len = width * (y1 - y0 + 1) as u8;
        if self
            .entries
            .get(&key)
            .is_some_and(|old| old.origin == origin && old.width == width && old.len == len)
        {
            return;
        }
        self.remove(key);
        let keys = self.levels.entry(level).or_default();
        let mut entry = Entry {
            level_slot: keys.len(),
            origin,
            width,
            len,
            cells: [0; 16],
        };
        keys.push(key);
        for i in 0..len {
            let cell = entry.cell(i);
            let bucket = self
                .cells
                .entry(cell)
                .or_insert_with(|| self.free.pop().unwrap_or_default());
            entry.cells[i as usize] = bucket.len() as u64;
            bucket.push((key, i as usize));
        }
        self.entries.insert(key, entry);
    }
    /// Removes the key and repairs the back pointers of any swapped entries.
    pub fn remove(&mut self, key: K) -> bool {
        let Some(entry) = self.entries.remove(&key) else {
            return false;
        };
        let level = entry.origin.level;
        let keys = self.levels.get_mut(&level).unwrap();
        keys.swap_remove(entry.level_slot);
        if let Some(other) = keys.get(entry.level_slot) {
            self.entries.get_mut(other).unwrap().level_slot = entry.level_slot;
        }
        for i in 0..entry.len {
            let cell = entry.cell(i);
            let slot = entry.cells[i as usize] as usize;
            let bucket = self.cells.get_mut(&cell).unwrap();
            bucket.swap_remove(slot);
            if let Some(&(other, index)) = bucket.get(slot) {
                self.entries.get_mut(&other).unwrap().cells[index] = slot as u64;
            }
            if bucket.is_empty() {
                self.free.push(self.cells.remove(&cell).unwrap());
            }
        }
        true
    }

    pub fn clear(&mut self) {
        self.free.extend(self.cells.drain().map(|(_, mut b)| {
            b.clear();
            b
        }));
        self.entries.clear();
        self.levels.values_mut().for_each(Vec::clear);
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

    #[must_use]
    pub fn entry_count(&self) -> usize {
        self.entries.len()
    }
    #[must_use]
    pub fn cell_count(&self) -> usize {
        self.cells.len()
    }
    #[must_use]
    pub fn level_count(&self) -> usize {
        self.levels.values().filter(|v| !v.is_empty()).count()
    }

    /// Visit nonempty cells as (level, canvas bounds, occupancy). Skip cells
    /// whose full extent cannot be represented in finite canvas coordinates.
    pub fn visit_active_cells(&self, mut visit: impl FnMut(u8, CanvasRect, usize)) {
        for (cell, entries) in &self.cells {
            let width = f64::from(SPATIAL_BASE_CELL_SIZE)
                * SPATIAL_LEVEL_FACTOR.powi(i32::from(cell.level));
            let bounds = CanvasRect::new(
                crate::CanvasPoint::new(
                    (cell.x as f64 * width) as f32,
                    (cell.y as f64 * width) as f32,
                ),
                crate::CanvasSize::new(width as f32, width as f32),
            );
            if bounds.is_positive_finite() {
                visit(cell.level, bounds, entries.len());
            }
        }
    }

    pub fn query_rect_into_with_scratch<'a>(
        &self,
        bounds: CanvasRect,
        scratch: &'a mut SpatialQueryScratch<K>,
    ) -> &'a [K] {
        self.query_rect_into(bounds, &mut scratch.keys, &mut scratch.seen);
        &scratch.keys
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
            if level_keys.is_empty() {
                continue;
            }
            match cell_bounds(bounds, level, MAX_QUERY_CELLS_PER_LEVEL) {
                Some((min_x, min_y, max_x, max_y)) => {
                    for y in min_y..=max_y {
                        for x in min_x..=max_x {
                            if let Some(bucket) = self.cells.get(&SpatialCell { level, x, y }) {
                                for &(key, _) in bucket {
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

fn covered_cells(bounds: CanvasRect) -> Option<(u8, i64, i64, i64, i64)> {
    if !bounds.is_finite() {
        return None;
    }
    (0..=MAX_SPATIAL_CELL_LEVEL).find_map(|level| {
        let (x0, y0, x1, y1) = cell_bounds(bounds, level, MAX_INSERT_CELLS)?;
        Some((level, x0, y0, x1, y1))
    })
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CanvasPoint, CanvasSize};

    #[test]
    fn dense_cross_cell_swaps_repair_all_slots() {
        let mut grid = HierarchicalSpatialIndex::default();
        let rect = |i| {
            CanvasRect::new(
                CanvasPoint::new(i as f32 * 2048. + 500., 500.),
                CanvasSize::new(40., 40.),
            )
        };
        for id in 0..2500 {
            grid.upsert(id, rect(0));
        }
        for id in (0..2500).step_by(2) {
            grid.upsert(id, rect(1));
            grid.upsert(id, rect(1));
        }
        for id in (0..2500).step_by(3) {
            assert!(grid.remove(id));
        }
        for i in 0..2 {
            let mut ids = grid.query_rect(rect(i));
            ids.sort_unstable();
            assert_eq!(
                ids,
                (0..2500)
                    .filter(|id| id % 3 != 0 && id % 2 != i)
                    .collect::<Vec<_>>()
            );
        }
        for id in (0..2500).rev() {
            grid.remove(id);
        }
        assert!(grid.cells.is_empty() && grid.level_count() == 0 && grid.is_empty());
    }
}
