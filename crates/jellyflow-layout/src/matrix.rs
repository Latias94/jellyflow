use std::collections::BTreeMap;

use jellyflow::{CanvasPoint, CanvasRect, CanvasSize, GraphSource, NodeId};
use serde::{Deserialize, Serialize};

use crate::projection::{
    Centers, CoordinateFrame, Placements, Point64, PreparedInput, PreparedRun, checked_f32,
    placements_from_centers,
};
use crate::work::WorkBudget;
use crate::{GroupPadding, LayoutError, LayoutRequest};

// Bound dense output even when the caller supplies an unlimited work budget.
const MAX_DENSE_MATRIX_CELLS: usize = 65_536;
// Keep card edges inside the padded content even when a card determines the track size.
const CARD_CLEARANCE: f64 = 1.0;

/// Cell assignment and packing order for one visible card.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub struct MatrixCellSpec {
    pub row: usize,
    pub col: usize,
    /// Lower values pack first. Node ID breaks ties.
    #[serde(default)]
    pub order: i64,
}

impl MatrixCellSpec {
    #[must_use]
    pub const fn new(row: usize, col: usize) -> Self {
        Self { row, col, order: 0 }
    }

    #[must_use]
    pub const fn with_order(mut self, order: i64) -> Self {
        self.order = order;
        self
    }
}

/// Packing direction within one cell.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum MatrixCellPacking {
    #[default]
    VerticalStack,
    HorizontalStack,
    /// Fill rows left to right. A column fits its widest card within the cell.
    WrapGrid {
        columns: usize,
    },
}

impl MatrixCellPacking {
    fn columns_for(self, cards: usize) -> usize {
        match self {
            Self::VerticalStack => 1,
            Self::HorizontalStack => cards,
            Self::WrapGrid { columns } => columns.min(cards),
        }
    }
}

/// Comparison matrix settings. All distances are in canvas units.
/// The dense matrix supports up to 65,536 cells and 65,536 tracks per axis.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct MatrixOptions {
    /// Minimum row count, including empty rows.
    pub rows: Option<usize>,
    /// Minimum column count, including empty columns.
    pub cols: Option<usize>,
    /// Omitted visible cards fall in cell (0, 0). Expanded containers require an assignment.
    pub items: BTreeMap<NodeId, MatrixCellSpec>,
    pub cell_packing: MatrixCellPacking,
    /// Minimum outer size of a cell, including its padding.
    pub min_cell_size: CanvasSize,
    pub cell_padding: GroupPadding,
    pub item_gap: f32,
    pub row_gap: f32,
    pub col_gap: f32,
    pub row_header_width: f32,
    pub col_header_height: f32,
    /// Gap between headers and cells on each axis with headers.
    pub header_gap: f32,
    /// Give every row the height of the tallest row, including empty rows.
    pub uniform_rows: bool,
    /// Give every column the width of the widest column, including empty columns.
    pub uniform_cols: bool,
}

impl Default for MatrixOptions {
    fn default() -> Self {
        Self {
            rows: None,
            cols: None,
            items: BTreeMap::new(),
            cell_packing: MatrixCellPacking::default(),
            min_cell_size: CanvasSize::new(240.0, 160.0),
            cell_padding: GroupPadding::all(20.0),
            item_gap: 16.0,
            row_gap: 16.0,
            col_gap: 16.0,
            row_header_width: 0.0,
            col_header_height: 0.0,
            header_gap: 12.0,
            uniform_rows: false,
            uniform_cols: false,
        }
    }
}

impl MatrixOptions {
    #[must_use]
    pub fn comparison(rows: usize, cols: usize) -> Self {
        Self {
            rows: Some(rows),
            cols: Some(cols),
            row_header_width: 160.0,
            col_header_height: 52.0,
            ..Self::default()
        }
    }

    #[must_use]
    pub fn quadrant() -> Self {
        Self {
            rows: Some(2),
            cols: Some(2),
            uniform_rows: true,
            uniform_cols: true,
            row_header_width: 44.0,
            col_header_height: 44.0,
            ..Self::default()
        }
    }

    #[must_use]
    pub const fn with_rows(mut self, rows: usize) -> Self {
        self.rows = Some(rows);
        self
    }

    #[must_use]
    pub const fn with_cols(mut self, cols: usize) -> Self {
        self.cols = Some(cols);
        self
    }

    #[must_use]
    pub fn with_items(mut self, items: impl IntoIterator<Item = (NodeId, MatrixCellSpec)>) -> Self {
        self.items = items.into_iter().collect();
        self
    }

    #[must_use]
    pub fn with_item(mut self, node: NodeId, row: usize, col: usize) -> Self {
        self.items.insert(node, MatrixCellSpec::new(row, col));
        self
    }

    #[must_use]
    pub const fn with_cell_packing(mut self, packing: MatrixCellPacking) -> Self {
        self.cell_packing = packing;
        self
    }

    #[must_use]
    pub const fn with_min_cell_size(mut self, size: CanvasSize) -> Self {
        self.min_cell_size = size;
        self
    }

    #[must_use]
    pub const fn with_cell_padding(mut self, padding: GroupPadding) -> Self {
        self.cell_padding = padding;
        self
    }

    #[must_use]
    pub const fn with_item_gap(mut self, gap: f32) -> Self {
        self.item_gap = gap;
        self
    }

    #[must_use]
    pub const fn with_row_gap(mut self, gap: f32) -> Self {
        self.row_gap = gap;
        self
    }

    #[must_use]
    pub const fn with_col_gap(mut self, gap: f32) -> Self {
        self.col_gap = gap;
        self
    }

    #[must_use]
    pub const fn with_row_header_width(mut self, width: f32) -> Self {
        self.row_header_width = width;
        self
    }

    #[must_use]
    pub const fn with_col_header_height(mut self, height: f32) -> Self {
        self.col_header_height = height;
        self
    }

    #[must_use]
    pub const fn with_header_gap(mut self, gap: f32) -> Self {
        self.header_gap = gap;
        self
    }

    #[must_use]
    pub const fn with_uniform_rows(mut self, uniform: bool) -> Self {
        self.uniform_rows = uniform;
        self
    }

    #[must_use]
    pub const fn with_uniform_cols(mut self, uniform: bool) -> Self {
        self.uniform_cols = uniform;
        self
    }

    fn validate(&self) -> Result<(), LayoutError> {
        if !self.min_cell_size.is_positive_finite() {
            return Err(LayoutError::InvalidOptions(
                "min_cell_size must be positive finite",
            ));
        }
        if !self.cell_padding.is_valid() {
            return Err(LayoutError::InvalidOptions(
                "cell_padding must be non-negative finite",
            ));
        }
        if [
            self.item_gap,
            self.row_gap,
            self.col_gap,
            self.row_header_width,
            self.col_header_height,
            self.header_gap,
        ]
        .into_iter()
        .any(|value| !value.is_finite() || value < 0.0)
        {
            return Err(LayoutError::InvalidOptions(
                "matrix gaps and header sizes must be non-negative finite",
            ));
        }
        if matches!(
            self.cell_packing,
            MatrixCellPacking::WrapGrid { columns: 0 }
        ) {
            return Err(LayoutError::InvalidOptions(
                "wrap grid requires at least one column",
            ));
        }
        Ok(())
    }
}

/// Backdrop and optional label area for one row or column.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct MatrixTrackBand {
    pub index: usize,
    /// Spans the opposite axis of the cell area, including its gaps.
    pub track_rect: CanvasRect,
    pub header_rect: Option<CanvasRect>,
}

/// Backdrop and padded content area of one cell.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct MatrixCellBand {
    pub row: usize,
    pub col: usize,
    pub rect: CanvasRect,
    /// All packed cards fit inside this inset. Padding may consume an empty cell's content area.
    pub content_rect: CanvasRect,
}

/// Matrix bands in the same canvas coordinates as the solved cards.
///
/// ```
/// use jellyflow::{CanvasPoint, Graph, Node};
/// use jellyflow_layout::{LayoutRequest, MatrixCellSpec, layout};
///
/// let mut graph: Graph = Graph::new();
/// let card = graph.add_node(Node::new("card", CanvasPoint::default(), ()));
/// let request = LayoutRequest::quadrant([(card, MatrixCellSpec::new(0, 1))]);
/// let result = layout(&graph, &request)?;
/// let geometry = result.matrix.as_ref().unwrap();
/// assert_eq!(geometry.cell_at_point(result.nodes[0].center), Some((0, 1)));
/// # Ok::<(), jellyflow_layout::LayoutError>(())
/// ```
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct MatrixGeometry {
    /// Encloses the cells and headers. Pass this to
    /// [`jellyflow::CanvasEngine::set_extra_content_bounds`] for canvas fitting and scrolling.
    pub bounds: CanvasRect,
    /// Encloses the cells and their gaps.
    pub cells_bounds: CanvasRect,
    pub corner_header_rect: Option<CanvasRect>,
    pub rows: Vec<MatrixTrackBand>,
    pub cols: Vec<MatrixTrackBand>,
    /// Row-major cells, including empty cells.
    pub cells: Vec<MatrixCellBand>,
    /// Canvas Y coordinates halfway between successive rows.
    pub row_dividers: Vec<f32>,
    /// Canvas X coordinates halfway between successive columns.
    pub col_dividers: Vec<f32>,
}

impl MatrixGeometry {
    #[must_use]
    pub fn cell(&self, row: usize, col: usize) -> Option<&MatrixCellBand> {
        if row >= self.rows.len() || col >= self.cols.len() {
            return None;
        }
        self.cells
            .get(row.checked_mul(self.cols.len())?.checked_add(col)?)
    }

    /// Resolve points inside the cell area, splitting each gap at its divider.
    /// A point exactly on a divider belongs to the following row or column.
    #[must_use]
    pub fn cell_at_point(&self, point: CanvasPoint) -> Option<(usize, usize)> {
        if !self.cells_bounds.contains_point(point) {
            return None;
        }
        self.nearest_cell(point)
    }

    /// Project a finite point to the nearest cell, including points outside the matrix.
    #[must_use]
    pub fn nearest_cell(&self, point: CanvasPoint) -> Option<(usize, usize)> {
        if !point.is_finite() || self.cells.is_empty() {
            return None;
        }
        let row = self.row_dividers.partition_point(|&y| y <= point.y);
        let col = self.col_dividers.partition_point(|&x| x <= point.x);
        Some((row, col))
    }
}

/// Solve matrix geometry with the request's measurements, scope, constraints, and budget.
/// Use the same options in [`LayoutRequest::matrix`] to get matching placements. When a layout
/// result is already available, borrow [`crate::LayoutResult::matrix_geometry`] to reuse the geometry.
pub fn compute_matrix_geometry<S: GraphSource + ?Sized>(
    source: &S,
    request: &LayoutRequest,
    options: &MatrixOptions,
) -> Result<MatrixGeometry, LayoutError> {
    let mut work = WorkBudget::new(request.budget.max_work_steps);
    let prepared = PreparedRun::prepare_matrix(source, request, options, &mut work)?;
    let placements = run(&prepared.input, options, &mut work)?;
    prepared
        .finish(placements, &mut work)?
        .matrix
        .ok_or(LayoutError::InvalidBounds)
}

fn buffer<T>(capacity: usize) -> Result<Vec<T>, LayoutError> {
    let mut values = Vec::new();
    values
        .try_reserve_exact(capacity)
        .map_err(|_| LayoutError::InvalidOptions("matrix capacity exceeded"))?;
    Ok(values)
}

#[derive(Clone, Copy)]
struct Card {
    node: NodeId,
    input_index: usize,
    spec: MatrixCellSpec,
    size: CanvasSize,
    center: Point64,
}

impl Card {
    fn cell(self) -> (usize, usize) {
        (self.spec.row, self.spec.col)
    }
}

// Use the longest card in each grid column and each grid row. A stack is the
// same packing with one column (vertical) or one row (horizontal).
fn pack_cell(
    cards: &mut [Card],
    options: &MatrixOptions,
    column_offsets: &mut Vec<f64>,
) -> Result<(f64, f64), LayoutError> {
    let columns = options.cell_packing.columns_for(cards.len());
    let gap = f64::from(options.item_gap);
    column_offsets.clear();
    column_offsets
        .try_reserve_exact(columns)
        .map_err(|_| LayoutError::InvalidOptions("too many matrix packing columns"))?;
    column_offsets.resize(columns, 0.0);
    for row in cards.chunks(columns) {
        for (width, card) in column_offsets.iter_mut().zip(row) {
            *width = width.max(f64::from(card.size.width));
        }
    }
    let mut x = CARD_CLEARANCE;
    for (index, width) in column_offsets.iter_mut().enumerate() {
        if index != 0 {
            x += gap;
        }
        let end = x + *width;
        *width = x;
        x = end;
    }
    let mut y = CARD_CLEARANCE;
    for (index, row) in cards.chunks_mut(columns).enumerate() {
        if index != 0 {
            y += gap;
        }
        let mut height: f64 = 0.0;
        for (card, &left) in row.iter_mut().zip(&*column_offsets) {
            let width = f64::from(card.size.width);
            let card_height = f64::from(card.size.height);
            card.center = Point64::new(left + width * 0.5, y + card_height * 0.5);
            height = height.max(card_height);
        }
        y += height;
    }
    Ok((x + CARD_CLEARANCE, y + CARD_CLEARANCE))
}

#[derive(Clone, Copy)]
struct Track {
    start: f64,
    size: f64,
}

fn tracks(count: usize, minimum: f32) -> Result<Vec<Track>, LayoutError> {
    let mut tracks = buffer(count)?;
    tracks.resize(
        count,
        Track {
            start: 0.0,
            size: f64::from(minimum),
        },
    );
    Ok(tracks)
}

struct AxisPlan {
    tracks: Vec<Track>,
    gap: f32,
    header: f32,
    header_gap: f32,
    padding: (f32, f32),
}

impl AxisPlan {
    fn body_start(&self) -> f64 {
        if self.header > 0.0 {
            f64::from(self.header) + f64::from(self.header_gap)
        } else {
            0.0
        }
    }

    fn fit_track(&mut self, index: usize, content_size: f64) {
        let padded = f64::from(self.padding.0) + content_size + f64::from(self.padding.1);
        self.tracks[index].size = self.tracks[index].size.max(padded);
    }

    fn assign_offsets(&mut self, uniform: bool) {
        let mut start = self.body_start();
        let maximum = uniform.then(|| {
            self.tracks
                .iter()
                .map(|track| track.size)
                .fold(0.0, f64::max)
        });
        for track in &mut self.tracks {
            track.start = start;
            track.size = maximum.unwrap_or(track.size);
            start += track.size + f64::from(self.gap);
        }
    }

    fn project(&self, shift: f64) -> Result<AxisBands, LayoutError> {
        let header = (self.header > 0.0)
            .then(|| Interval::new(shift, f64::from(self.header)))
            .transpose()?;
        let mut tracks: Vec<AxisTrack> = buffer(self.tracks.len())?;
        let mut dividers = buffer(self.tracks.len().saturating_sub(1))?;
        for track in &self.tracks {
            let start = shift + track.start;
            let seam = match tracks.last() {
                Some(previous) if self.gap == 0.0 => Some(previous.band.end()),
                None if self.header_gap == 0.0 => header.map(Interval::end),
                _ => None,
            };
            let band = if let Some(seam) = seam {
                let end = checked_f32(start + track.size).ok_or(LayoutError::InvalidBounds)?;
                if end <= seam {
                    return Err(LayoutError::InvalidBounds);
                }
                Interval::new(f64::from(seam), f64::from(end) - f64::from(seam))?
            } else {
                Interval::new(start, track.size)?
            };
            let leading = f64::from(self.padding.0).min(track.size);
            let trailing = f64::from(self.padding.1);
            let content = band.inset(start, leading, trailing, track.size)?;
            if let Some(previous) = tracks.last() {
                let end = previous.band.end();
                let divider = end.midpoint(band.start);
                if end > band.start || (self.gap > 0.0 && (divider <= end || divider >= band.start))
                {
                    return Err(LayoutError::InvalidBounds);
                }
                dividers.push(divider);
            } else if let Some(header) = header
                && !separated(header.end(), band.start, self.header_gap)
            {
                return Err(LayoutError::InvalidBounds);
            }
            tracks.push(AxisTrack { band, content });
        }
        let body = match (tracks.first(), tracks.last()) {
            (Some(first), Some(last)) => Interval::enclosing(first.band.start, last.band.end())?,
            _ => Interval::new(shift + self.body_start(), 0.0)?,
        };
        Ok(AxisBands {
            tracks,
            body,
            header,
            dividers,
        })
    }
}

#[derive(Clone, Copy)]
struct Interval {
    start: f32,
    size: f32,
}

impl Interval {
    fn new(start: f64, size: f64) -> Result<Self, LayoutError> {
        let interval = Self {
            start: checked_f32(start).ok_or(LayoutError::InvalidBounds)?,
            size: checked_f32(size).ok_or(LayoutError::InvalidBounds)?,
        };
        if checked_f32(f64::from(interval.start) + f64::from(interval.size)).is_none()
            || (size > 0.0 && interval.end() <= interval.start)
        {
            return Err(LayoutError::InvalidBounds);
        }
        Ok(interval)
    }

    fn end(self) -> f32 {
        self.start + self.size
    }

    fn enclosing(start: f32, end: f32) -> Result<Self, LayoutError> {
        let exact = f64::from(end) - f64::from(start);
        let size = checked_f32(exact).ok_or(LayoutError::InvalidBounds)?;
        let size = if f64::from(size) < exact {
            size.next_up()
        } else {
            size
        };
        Self::new(f64::from(start), f64::from(size))
    }

    fn inset(
        self,
        start: f64,
        leading: f64,
        trailing: f64,
        size: f64,
    ) -> Result<Self, LayoutError> {
        // Derive the inset from the precise track, then keep it inside the rounded band.
        let first = checked_f32(start + leading)
            .ok_or(LayoutError::InvalidBounds)?
            .clamp(self.start, self.end());
        let last = checked_f32(start + (size - trailing).max(leading))
            .ok_or(LayoutError::InvalidBounds)?
            .clamp(first, self.end());
        let width =
            checked_f32(f64::from(last) - f64::from(first)).ok_or(LayoutError::InvalidBounds)?;
        let width = if first + width > last {
            width.next_down()
        } else {
            width
        };
        Self::new(f64::from(first), f64::from(width))
    }

    fn rect(self, y: Self) -> CanvasRect {
        CanvasRect::new(
            CanvasPoint::new(self.start, y.start),
            CanvasSize::new(self.size, y.size),
        )
    }
}

struct AxisTrack {
    band: Interval,
    content: Interval,
}

struct AxisBands {
    tracks: Vec<AxisTrack>,
    body: Interval,
    header: Option<Interval>,
    dividers: Vec<f32>,
}

fn separated(end: f32, start: f32, gap: f32) -> bool {
    end < start || (end == start && gap == 0.0)
}

/// Retains the solved tracks until projection translates the entire matrix.
pub(crate) struct MatrixPlan {
    rows: AxisPlan,
    cols: AxisPlan,
    cell_count: usize,
    cards: Vec<Card>,
    rects: Vec<CanvasRect>,
    packing: MatrixCellPacking,
    item_gap: f32,
}

impl MatrixPlan {
    // Projection records actual rectangles from the rounded document anchors in input order.
    pub(crate) fn record_rect(&mut self, rect: CanvasRect) {
        self.rects.push(rect);
    }

    pub(crate) fn finish(
        self,
        shift: Point64,
        work: &mut WorkBudget,
    ) -> Result<MatrixGeometry, LayoutError> {
        work.charge(self.rows.tracks.len().saturating_mul(3))?;
        work.charge(self.cols.tracks.len().saturating_mul(3))?;
        work.charge(self.cell_count)?;
        work.charge(self.cards.len().saturating_mul(2))?;
        let y = self.rows.project(shift.y)?;
        let x = self.cols.project(shift.x)?;
        let cells_bounds = x.body.rect(y.body);
        let corner_header_rect = x.header.zip(y.header).map(|(x, y)| x.rect(y));
        let mut rows = buffer(y.tracks.len())?;
        let mut cells = buffer(self.cell_count)?;
        for (row, v) in y.tracks.iter().enumerate() {
            rows.push(MatrixTrackBand {
                index: row,
                track_rect: x.body.rect(v.band),
                header_rect: x.header.map(|header| header.rect(v.band)),
            });
            for (col, h) in x.tracks.iter().enumerate() {
                cells.push(MatrixCellBand {
                    row,
                    col,
                    rect: h.band.rect(v.band),
                    content_rect: h.content.rect(v.content),
                });
            }
        }
        let mut cols = buffer(x.tracks.len())?;
        cols.extend(x.tracks.iter().enumerate().map(|(col, h)| MatrixTrackBand {
            index: col,
            track_rect: h.band.rect(y.body),
            header_rect: y.header.map(|header| h.band.rect(header)),
        }));

        let headers = rows
            .iter()
            .chain(&cols)
            .filter_map(|track| track.header_rect)
            .chain(corner_header_rect);
        let mut bounds = (!cells.is_empty()).then_some(cells_bounds);
        for header in headers {
            bounds = Some(match bounds {
                Some(bounds) => bounds.union(header).ok_or(LayoutError::InvalidBounds)?,
                None => header,
            });
        }
        let geometry = MatrixGeometry {
            bounds: bounds
                .unwrap_or_else(|| CanvasRect::new(cells_bounds.origin, CanvasSize::default())),
            cells_bounds,
            corner_header_rect,
            rows,
            cols,
            cells,
            row_dividers: y.dividers,
            col_dividers: x.dividers,
        };
        self.validate_cards(&geometry)?;
        Ok(geometry)
    }

    fn validate_cards(&self, geometry: &MatrixGeometry) -> Result<(), LayoutError> {
        for cards in self.cards.chunk_by(|a, b| a.cell() == b.cell()) {
            let (row, col) = cards[0].cell();
            let content = geometry
                .cell(row, col)
                .ok_or(LayoutError::InvalidBounds)?
                .content_rect;
            let columns = self.packing.columns_for(cards.len());
            let mut previous_bottom = f32::NEG_INFINITY;
            for row in cards.chunks(columns) {
                let mut previous_right = f32::NEG_INFINITY;
                let mut bottom = f32::NEG_INFINITY;
                for card in row {
                    let rect = self.rects[card.input_index];
                    if rect.left() >= rect.right()
                        || rect.top() >= rect.bottom()
                        || rect.left() <= content.left()
                        || rect.top() <= content.top()
                        || rect.right() >= content.right()
                        || rect.bottom() >= content.bottom()
                        || !separated(previous_right, rect.left(), self.item_gap)
                        || !separated(previous_bottom, rect.top(), self.item_gap)
                    {
                        return Err(LayoutError::InvalidBounds);
                    }
                    previous_right = rect.right();
                    bottom = bottom.max(rect.bottom());
                }
                previous_bottom = bottom;
            }
        }
        Ok(())
    }
}

pub(crate) fn run(
    input: &PreparedInput,
    options: &MatrixOptions,
    work: &mut WorkBudget,
) -> Result<Placements, LayoutError> {
    options.validate()?;
    work.charge(options.items.len())?;
    let count = input.nodes.len();
    // Charge collection, sorting, and packing before allocating per-card buffers.
    work.charge_sort(count)?;
    let mut row_count = options.rows.unwrap_or(0);
    let mut col_count = options.cols.unwrap_or(0);
    let mut cards = buffer(count)?;
    let count_error = || LayoutError::InvalidOptions("matrix dimensions exceed capacity");
    for (input_index, node) in input.nodes.iter().enumerate() {
        let spec = options.items.get(&node.id).copied().unwrap_or_default();
        row_count = row_count.max(spec.row.checked_add(1).ok_or_else(count_error)?);
        col_count = col_count.max(spec.col.checked_add(1).ok_or_else(count_error)?);
        cards.push(Card {
            node: node.id,
            input_index,
            spec,
            size: node.size,
            center: Point64::default(),
        });
    }
    work.charge(row_count)?;
    work.charge(col_count)?;
    let cell_count = row_count.checked_mul(col_count).ok_or_else(count_error)?;
    work.charge(cell_count)?;
    if row_count.max(col_count).max(cell_count) > MAX_DENSE_MATRIX_CELLS {
        return Err(LayoutError::InvalidOptions(
            "matrix exceeds 65,536 cells or tracks per axis",
        ));
    }

    let padding = options.cell_padding;
    let mut rows = AxisPlan {
        tracks: tracks(row_count, options.min_cell_size.height)?,
        gap: options.row_gap,
        header: options.col_header_height,
        header_gap: options.header_gap,
        padding: (padding.top, padding.bottom),
    };
    let mut cols = AxisPlan {
        tracks: tracks(col_count, options.min_cell_size.width)?,
        gap: options.col_gap,
        header: options.row_header_width,
        header_gap: options.header_gap,
        padding: (padding.left, padding.right),
    };
    cards.sort_unstable_by_key(|card| (card.spec.row, card.spec.col, card.spec.order, card.node));
    let mut column_offsets = Vec::new();
    for group in cards.chunk_by_mut(|a, b| a.cell() == b.cell()) {
        let (row, col) = group[0].cell();
        let (width, height) = pack_cell(group, options, &mut column_offsets)?;
        rows.fit_track(row, height);
        cols.fit_track(col, width);
    }
    rows.assign_offsets(options.uniform_rows);
    cols.assign_offsets(options.uniform_cols);

    let mut centers = Centers::default();
    centers
        .try_reserve(cards.len())
        .map_err(|_| LayoutError::InvalidOptions("too many matrix cards"))?;
    for card in &cards {
        let (row, col) = card.cell();
        let origin = Point64::new(
            cols.tracks[col].start + f64::from(padding.left),
            rows.tracks[row].start + f64::from(padding.top),
        );
        centers.insert(card.node, origin.offset(card.center));
    }
    let mut placements = placements_from_centers(
        centers,
        input.route_edges(),
        CoordinateFrame::NormalizeToMargin,
    )?;
    placements.matrix = Some(MatrixPlan {
        rows,
        cols,
        cell_count,
        rects: buffer(cards.len())?,
        cards,
        packing: options.cell_packing,
        item_gap: options.item_gap,
    });
    Ok(placements)
}
