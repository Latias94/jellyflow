use std::collections::{BTreeMap, BTreeSet};

use crate::geometry::CanvasRect;

const SPATIAL_BASE_CELL_SIZE: f32 = 256.0;
const MAX_SPATIAL_CELL_LEVEL: u8 = 32;
const MAX_INSERT_CELLS: i64 = 16;
const MAX_QUERY_CELLS_PER_LEVEL: i64 = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct SpatialCell {
    level: u8,
    x: i32,
    y: i32,
}

/// Multi-level hierarchical spatial hash grid for fast synchronous 2D bounding-box queries.
#[derive(Debug, Clone)]
pub struct HierarchicalSpatialIndex<K> {
    cells: BTreeMap<SpatialCell, BTreeSet<K>>,
    entries: BTreeMap<K, Vec<SpatialCell>>,
    levels: BTreeMap<u8, BTreeSet<K>>,
}

impl<K> Default for HierarchicalSpatialIndex<K> {
    fn default() -> Self {
        Self {
            cells: BTreeMap::new(),
            entries: BTreeMap::new(),
            levels: BTreeMap::new(),
        }
    }
}

impl<K: Copy + Ord> HierarchicalSpatialIndex<K> {
    /// Inserts or updates `key` covering `bounds`.
    pub fn upsert(&mut self, key: K, bounds: CanvasRect) {
        self.remove(key);
        let Some(cells) = bounded_cells_for_rect(bounds, MAX_INSERT_CELLS) else {
            return;
        };
        let level = cells.first().map_or(0, |cell| cell.level);
        self.levels.entry(level).or_default().insert(key);
        for &cell in &cells {
            self.cells.entry(cell).or_default().insert(key);
        }
        self.entries.insert(key, cells);
    }

    /// Removes `key` from the index.
    pub fn remove(&mut self, key: K) -> bool {
        let Some(cells) = self.entries.remove(&key) else {
            return false;
        };
        if let Some(level) = cells.first().map(|cell| cell.level) {
            let remove_level = self.levels.get_mut(&level).is_some_and(|set| {
                set.remove(&key);
                set.is_empty()
            });
            if remove_level {
                self.levels.remove(&level);
            }
        }
        for cell in cells {
            let remove_cell = self.cells.get_mut(&cell).is_some_and(|set| {
                set.remove(&key);
                set.is_empty()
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
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Synchronously returns all candidate keys whose indexed cells intersect `bounds`.
    #[must_use]
    pub fn query_rect(&self, bounds: CanvasRect) -> BTreeSet<K> {
        let mut out = BTreeSet::new();
        if !bounds.is_finite() {
            return out;
        }
        for (&level, level_keys) in &self.levels {
            match cell_bounds(bounds, level, MAX_QUERY_CELLS_PER_LEVEL) {
                Some((min_x, min_y, max_x, max_y)) => {
                    for y in min_y..=max_y {
                        for x in min_x..=max_x {
                            if let Some(bucket) = self.cells.get(&SpatialCell { level, x, y }) {
                                out.extend(bucket.iter().copied());
                            }
                        }
                    }
                }
                None => out.extend(level_keys.iter().copied()),
            }
        }
        out
    }
}

fn bounded_cells_for_rect(bounds: CanvasRect, max_cells: i64) -> Option<Vec<SpatialCell>> {
    if !bounds.is_finite() {
        return None;
    }
    for level in 0..=MAX_SPATIAL_CELL_LEVEL {
        if let Some((min_x, min_y, max_x, max_y)) = cell_bounds(bounds, level, max_cells) {
            let width = i64::from(max_x) - i64::from(min_x) + 1;
            let height = i64::from(max_y) - i64::from(min_y) + 1;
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

fn cell_bounds(bounds: CanvasRect, level: u8, limit: i64) -> Option<(i32, i32, i32, i32)> {
    if limit <= 0 || !bounds.is_finite() {
        return None;
    }
    let cell_size = f64::from(SPATIAL_BASE_CELL_SIZE) * 16.0_f64.powi(i32::from(level));
    let min_x = (f64::from(bounds.origin.x) / cell_size).floor() as i32;
    let min_y = (f64::from(bounds.origin.y) / cell_size).floor() as i32;
    let max_x = ((f64::from(bounds.origin.x) + f64::from(bounds.size.width.max(0.0))) / cell_size)
        .floor() as i32;
    let max_y = ((f64::from(bounds.origin.y) + f64::from(bounds.size.height.max(0.0))) / cell_size)
        .floor() as i32;
    let width = i64::from(max_x) - i64::from(min_x) + 1;
    let height = i64::from(max_y) - i64::from(min_y) + 1;
    (width > 0 && height > 0 && i128::from(width) * i128::from(height) <= i128::from(limit))
        .then_some((min_x, min_y, max_x, max_y))
}
