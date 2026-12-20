// SPDX-License-Identifier: MIT
//! How the Overview's panels share the screen when the user arranges them.
//!
//! A border between two rows, two columns, or two stacked charts can be
//! dragged with the mouse (or nudged with Ctrl/Alt+arrows on the selected
//! chart). What is kept is each part's share, not its size in cells, so a
//! saved arrangement applies at any terminal size: the shares are turned
//! back into cells on every frame, each part kept at its minimum. Nothing
//! saved means the built-in shares, exactly as before.
use ratatui::layout::Rect;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The Overview rows a user can resize: the host row (memory, KV cache,
/// paging), requests, throughput (generation, prefill,
/// GPU), and the recent Journal.
pub(crate) const ROWS: usize = 4;
/// Fewest rows each of those keeps once the user has arranged them.
pub(crate) const ROW_MIN: [u16; ROWS] = [6, 5, 4, 3];
/// Fewest columns a grid column keeps.
pub(crate) const COLUMN_MIN: u16 = 20;
/// Fewest rows each of two stacked charts keeps.
pub(crate) const STACK_MIN: u16 = 4;
/// Keep a request ID and rate on the left and room for recent bars on the right.
pub(crate) const REQUEST_MINS: [u16; 2] = [28, 36];

/// The user's arrangement, as shares; `None` is the built-in default for
/// that part.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Arrangement {
    /// Shares of the four rows' height: host, requests, throughput, Journal.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) rows: Option<[f64; ROWS]>,
    /// Shares of the width for the grid's three columns, which every row's
    /// panels line up on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) columns: Option<[f64; 3]>,
    /// The GPU load chart's share of the GPU column, over GPU power.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) gpu_split: Option<f64>,
    /// The KV cache chart's share of its column, over runtime disk.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) cache_split: Option<f64>,
    /// Paging's share of its column, over compression.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) paging_split: Option<f64>,
    /// The live pane's share of the requests card, beside prompt history.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) requests_split: Option<f64>,
}

/// One border the user can move.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Split {
    /// Between row `i` and row `i + 1`.
    Row(usize),
    /// Between grid column `i` and column `i + 1`.
    Column(usize),
    /// Between GPU load and GPU power.
    Gpu,
    /// Between the KV cache and runtime disk charts.
    Cache,
    /// Between paging and compression.
    Paging,
    /// Between live requests and recent prompts.
    Requests,
}

impl Split {
    pub(crate) fn moves_horizontally(self) -> bool {
        matches!(self, Self::Column(_) | Self::Requests)
    }
}

fn shares<const N: usize>(values: Option<[f64; N]>) -> Option<[f64; N]> {
    values.filter(|values| values.iter().all(|v| v.is_finite() && *v > 0.0))
}

fn share(value: Option<f64>) -> Option<f64> {
    value.filter(|v| v.is_finite() && *v > 0.0 && *v < 1.0)
}

impl Arrangement {
    /// The `layout` object of the config file; anything malformed is the
    /// default for that part, never an error.
    pub(crate) fn from_value(value: Option<&Value>) -> Self {
        // Each part on its own: one malformed part keeps the others.
        fn part<T: serde::de::DeserializeOwned>(value: Option<&Value>, key: &str) -> Option<T> {
            serde_json::from_value(value?.get(key)?.clone()).ok()
        }
        Self {
            rows: shares(part(value, "rows")),
            columns: shares(part(value, "columns")),
            gpu_split: share(part(value, "gpu_split")),
            cache_split: share(part(value, "cache_split")),
            paging_split: share(part(value, "paging_split")),
            requests_split: share(part(value, "requests_split")),
        }
    }

    pub(crate) fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// As the config file keeps it; `None` once nothing is arranged.
    pub(crate) fn to_value(self) -> Option<Value> {
        (!self.is_default())
            .then(|| serde_json::to_value(self).ok())
            .flatten()
    }

    /// This arrangement with `split` back at its default.
    pub(crate) fn reset(mut self, split: Split) -> Self {
        match split {
            Split::Row(_) => self.rows = None,
            Split::Column(_) => self.columns = None,
            Split::Gpu => self.gpu_split = None,
            Split::Cache => self.cache_split = None,
            Split::Paging => self.paging_split = None,
            Split::Requests => self.requests_split = None,
        }
        self
    }

    /// This arrangement after the border `split` moved `delta` cells from
    /// where it was when the parts measured `sizes` (rows, columns, or the
    /// two stacked charts), each part kept at its minimum.
    pub(crate) fn moved(mut self, split: Split, sizes: &[u16], delta: i32) -> Self {
        let resized = |index: usize, mins: &[u16]| resize(sizes, index, delta, mins);
        let move_divider = |slot: &mut Option<f64>, mins: [u16; 2]| {
            if let Some(parts) = resized(0, &mins) {
                let total = f64::from(parts[0]) + f64::from(parts[1]);
                *slot = share((total > 0.0).then(|| f64::from(parts[0]) / total));
            }
        };
        match split {
            Split::Row(index) => {
                if let Some(rows) = resized(index, &ROW_MIN) {
                    self.rows = to_shares::<ROWS>(&rows);
                }
            }
            Split::Column(index) => {
                if let Some(columns) = resized(index, &[COLUMN_MIN; 3]) {
                    self.columns = to_shares::<3>(&columns);
                }
            }
            Split::Gpu => move_divider(&mut self.gpu_split, [STACK_MIN; 2]),
            Split::Cache => move_divider(&mut self.cache_split, [STACK_MIN; 2]),
            Split::Paging => move_divider(&mut self.paging_split, [STACK_MIN; 2]),
            Split::Requests => move_divider(&mut self.requests_split, REQUEST_MINS),
        }
        self
    }
}

/// `sizes` with the border after part `index` moved `delta` cells: part
/// `index` grows by what part `index + 1` gives, neither going below its
/// minimum (or below what it already has, where that is less). `None` when
/// there is no such border.
pub(crate) fn resize(sizes: &[u16], index: usize, delta: i32, mins: &[u16]) -> Option<Vec<u16>> {
    let (a, b) = (*sizes.get(index)?, *sizes.get(index + 1)?);
    let min = |part: usize, size: u16| mins.get(part).copied().unwrap_or(1).min(size);
    let lowest = -i32::from(a - min(index, a));
    let highest = i32::from(b - min(index + 1, b));
    let delta = delta.clamp(lowest, highest.max(lowest));
    let mut out = sizes.to_vec();
    out[index] = (i32::from(a) + delta) as u16;
    out[index + 1] = (i32::from(b) - delta) as u16;
    Some(out)
}

fn to_shares<const N: usize>(sizes: &[u16]) -> Option<[f64; N]> {
    let total: f64 = sizes.iter().map(|s| f64::from(*s)).sum();
    if sizes.len() != N || total <= 0.0 {
        return None;
    }
    let mut out = [0.0; N];
    for (slot, size) in out.iter_mut().zip(sizes) {
        // A part at zero keeps a sliver of share, so it can come back.
        *slot = (f64::from(*size) / total).max(0.001);
    }
    Some(out)
}

/// `total` cells shared out by `shares`, every part at least its minimum
/// where the total has room for all the minimums (otherwise plainly by
/// share), the parts summing to `total` exactly.
pub(crate) fn apportion<const N: usize>(total: u16, shares: [f64; N], mins: [u16; N]) -> [u16; N] {
    let sum: f64 = shares.iter().sum();
    if N == 0 || sum <= 0.0 {
        return [0; N];
    }
    let total_f = f64::from(total);
    let floors_fit = mins.iter().map(|m| u32::from(*m)).sum::<u32>() <= u32::from(total);
    let mut sizes = [0.0f64; N];
    let mut fixed = [false; N];
    // Parts that fall below their minimum take it; the rest share what is
    // left by their shares, until no part is below its minimum.
    loop {
        let free_share: f64 = (0..N).filter(|i| !fixed[*i]).map(|i| shares[i]).sum();
        let taken: f64 = (0..N)
            .filter(|i| fixed[*i])
            .map(|i| f64::from(mins[i]))
            .sum();
        let left = (total_f - taken).max(0.0);
        for i in 0..N {
            sizes[i] = if fixed[i] {
                f64::from(mins[i])
            } else if free_share > 0.0 {
                left * shares[i] / free_share
            } else {
                0.0
            };
        }
        if !floors_fit {
            break;
        }
        let below: Vec<usize> = (0..N)
            .filter(|i| !fixed[*i] && sizes[*i] < f64::from(mins[*i]))
            .collect();
        if below.is_empty() {
            break;
        }
        for i in below {
            fixed[i] = true;
        }
    }
    // Whole cells: floor each, then hand the remainder to the largest
    // fractions, never taking a part below its minimum.
    let mut cells = [0u16; N];
    for i in 0..N {
        cells[i] = sizes[i].floor() as u16;
    }
    let mut left = total.saturating_sub(cells.iter().sum());
    let mut order: Vec<usize> = (0..N).collect();
    order.sort_by(|a, b| {
        (sizes[*b] - sizes[*b].floor())
            .partial_cmp(&(sizes[*a] - sizes[*a].floor()))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    for i in order.iter().cycle() {
        if left == 0 {
            break;
        }
        cells[*i] += 1;
        left -= 1;
    }
    cells
}

/// Default three-column grid shares on wide terminals (`width >= 96`):
/// wider col 0 (`memory` / `generation`), leaner col 1 (`KV cache` / `prefill`),
/// and generous col 2 (`GPU` / `paging`).
pub(crate) const DEFAULT_WIDE_COLUMNS: [f64; 3] = [0.37, 0.27, 0.36];

/// The grid's three columns across `area`: weighted default on wide terminals
/// (`>= 96` cols), equal thirds on compact ones, or the user's arranged shares.
pub(crate) fn columns(area: Rect, arranged: Option<[f64; 3]>) -> [Rect; 3] {
    let widths = match arranged {
        Some(shares) => apportion(area.width, shares, [COLUMN_MIN; 3]),
        None if area.width >= 96 => apportion(area.width, DEFAULT_WIDE_COLUMNS, [COLUMN_MIN; 3]),
        None => {
            return ratatui::layout::Layout::horizontal(
                [ratatui::layout::Constraint::Ratio(1, 3); 3],
            )
            .areas(area)
        }
    };
    let mut x = area.x;
    widths.map(|width| {
        let column = Rect::new(x, area.y, width, area.height);
        x += width;
        column
    })
}

/// The four rows with the hidden ones' height handed to the rows that have
/// a dashboard left in them, by their shares. A row with none left takes no
/// rows at all; with every row hidden there is nothing to draw.
pub(crate) fn drop_hidden(rows: [u16; ROWS], shown: [bool; ROWS]) -> [u16; ROWS] {
    if shown.iter().all(|shown| *shown) {
        return rows;
    }
    let total: u16 = rows.iter().sum();
    if total == 0 {
        return rows;
    }
    let shares: [f64; ROWS] = std::array::from_fn(|index| {
        if shown[index] {
            f64::from(rows[index])
        } else {
            0.0
        }
    });
    apportion(total, shares, [0; ROWS])
}

/// `area` split into two stacked charts: halves by default, else the top
/// chart's arranged share, each at least `STACK_MIN` rows.
pub(crate) fn stacked(area: Rect, top_share: Option<f64>) -> [Rect; 2] {
    let share = top_share.unwrap_or(0.5);
    let [top, bottom] = match top_share {
        Some(_) => apportion(area.height, [share, 1.0 - share], [STACK_MIN; 2]),
        None => {
            return ratatui::layout::Layout::vertical([
                ratatui::layout::Constraint::Fill(1),
                ratatui::layout::Constraint::Fill(1),
            ])
            .areas(area)
        }
    };
    [
        Rect::new(area.x, area.y, area.width, top),
        Rect::new(area.x, area.y + top, area.width, bottom),
    ]
}

/// Where the Overview's movable borders were on the last frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Geometry {
    /// The four rows (host, requests, throughput, Journal), when the full
    /// layout was drawn; compact terminals keep their own rows.
    pub(crate) rows: Option<[Rect; ROWS]>,
    /// Space temporarily lent to throughput while Requests is folded.
    /// A drag on another border must preserve the full layout.
    pub(crate) folded_rows: u16,
    /// The grid's columns, spanning the rows that line up on them.
    pub(crate) columns: Option<[Rect; 3]>,
    /// Each grid border's two-cell-wide strip in each chart row. Merged
    /// panels leave an empty strip. Compact rows still have column borders.
    pub(crate) grid_borders: [[Rect; 3]; 2],
    /// Inner panes on the two sides of the requests divider.
    pub(crate) requests: Option<[Rect; 2]>,
    /// Paging over compression, while both are drawn.
    pub(crate) paging: Option<[Rect; 2]>,
    /// GPU load over GPU power, while both are drawn.
    pub(crate) gpu: Option<[Rect; 2]>,
    /// KV cache over runtime disk, while both are drawn.
    pub(crate) cache: Option<[Rect; 2]>,
}

impl Geometry {
    fn stacks(&self) -> [(Split, Option<[Rect; 2]>); 3] {
        [
            (Split::Gpu, self.gpu),
            (Split::Cache, self.cache),
            (Split::Paging, self.paging),
        ]
    }

    /// The border a press at (`x`, `y`) grabs: the lower edge of the part
    /// above a horizontal border (a panel's title row stays a click), or
    /// either edge of a vertical one.
    pub(crate) fn border_at(&self, x: u16, y: u16) -> Option<Split> {
        let on_bottom = |rect: Rect| {
            rect.height > 0 && y == rect.bottom() - 1 && x >= rect.x && x < rect.right()
        };
        for (split, stack) in self.stacks() {
            if let Some([top, bottom]) = stack {
                if bottom.height > 0 && on_bottom(top) {
                    return Some(split);
                }
            }
        }
        if let Some(rows) = self.rows {
            for index in 0..ROWS - 1 {
                if index == 1 && self.folded_rows > 0 {
                    continue;
                }
                if rows[index + 1].height > 0 && on_bottom(rows[index]) {
                    return Some(Split::Row(index));
                }
            }
        }
        if let Some([live, history]) = self.requests {
            if (live.right()..history.x).contains(&x) && (live.y..live.bottom()).contains(&y) {
                return Some(Split::Requests);
            }
        }
        self.column_at(x, y)
    }

    fn column_at(&self, x: u16, y: u16) -> Option<Split> {
        self.grid_borders
            .iter()
            .position(|strips| strips.iter().any(|rect| rect.contains((x, y).into())))
            .map(Split::Column)
    }

    /// The sizes the parts on either side of `split` share, in the order
    /// `Arrangement::moved` takes them.
    pub(crate) fn sizes(&self, split: Split) -> Option<Vec<u16>> {
        match split {
            Split::Row(_) => {
                let mut heights = self.rows?.map(|r| r.height);
                heights[1] += self.folded_rows;
                heights[2] = heights[2].saturating_sub(self.folded_rows);
                Some(heights.to_vec())
            }
            Split::Column(_) => Some(self.columns?.iter().map(|r| r.width).collect()),
            Split::Gpu => self.gpu.map(|[a, b]| vec![a.height, b.height]),
            Split::Cache => self.cache.map(|[a, b]| vec![a.height, b.height]),
            Split::Paging => self.paging.map(|[a, b]| vec![a.height, b.height]),
            Split::Requests => self.requests.map(|[a, b]| vec![a.width, b.width]),
        }
    }

    /// The cells of `split`'s border where a press grabs it, to highlight
    /// while the pointer is on it or it is dragged: the lower edge of the
    /// part above a horizontal border (the title row under it stays a
    /// click), both edge columns of a vertical one.
    pub(crate) fn border_cells(&self, split: Split) -> Vec<(u16, u16)> {
        let horizontal = |a: Rect, b: Rect| -> Vec<(u16, u16)> {
            (a.x..a.right())
                .filter(|_| a.height > 0 && b.height > 0)
                .map(|x| (x, a.bottom() - 1))
                .collect()
        };
        match split {
            Split::Row(index) => self
                .rows
                .map(|rows| horizontal(rows[index], rows[index + 1]))
                .unwrap_or_default(),
            Split::Gpu => self.gpu.map(|[a, b]| horizontal(a, b)).unwrap_or_default(),
            Split::Cache => self
                .cache
                .map(|[a, b]| horizontal(a, b))
                .unwrap_or_default(),
            Split::Paging => self
                .paging
                .map(|[a, b]| horizontal(a, b))
                .unwrap_or_default(),
            Split::Requests => {
                let Some([live, history]) = self.requests else {
                    return Vec::new();
                };
                (live.y..live.bottom())
                    .flat_map(|y| (live.right()..history.x).map(move |x| (x, y)))
                    .collect()
            }
            Split::Column(index) => self.grid_borders[index]
                .iter()
                .flat_map(|rect| {
                    (rect.y..rect.bottom()).flat_map(move |y| [(rect.x, y), (rect.x + 1, y)])
                })
                .collect(),
        }
    }

    /// The border a chart filling `region` moves to grow (`grow`) or shrink
    /// along one axis (`horizontal`): its right or lower edge where it has a
    /// neighbour there, else its left or upper edge; and which way that
    /// border moves, in cells.
    pub(crate) fn nudge(&self, region: Rect, horizontal: bool, grow: bool) -> Option<(Split, i32)> {
        let step = if grow { 1 } else { -1 };
        if self.folded_rows > 0 && self.rows.is_some_and(|rows| region == rows[1]) {
            return None;
        }
        if horizontal {
            if self
                .requests
                .is_some_and(|[live, _]| region.contains((live.x, live.y).into()))
            {
                return Some((Split::Requests, step));
            }
            let columns = self.columns?;
            // Its right edge where a column follows; else its left edge.
            let right = columns[..2]
                .iter()
                .position(|column| region.right() == column.right())
                .map(|index| (Split::Column(index), step));
            let left = columns[1..]
                .iter()
                .position(|column| region.x == column.x)
                .map(|index| (Split::Column(index), -step));
            return right.or(left);
        }
        for (split, stack) in self.stacks() {
            if let Some([top, bottom]) = stack {
                if region == top {
                    return Some((split, step));
                }
                if region == bottom {
                    return Some((split, -step));
                }
            }
        }
        let rows = self.rows?;
        let row = rows
            .iter()
            .position(|row| row.height > 0 && region.y >= row.y && region.y < row.bottom())?;
        if row + 1 < ROWS && rows[row + 1].height > 0 {
            Some((Split::Row(row), step))
        } else if row > 0 {
            Some((Split::Row(row - 1), -step))
        } else {
            None
        }
    }
}

/// What the pointer is over on the Overview, and so what a press there
/// does and which pointer shape says so.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    /// A border that moves on its own.
    Border(Split),
    /// Where a row border meets a column border: both move together.
    Corner(Split, Split),
    /// A chart a click selects.
    Chart,
    Elsewhere,
}

impl Target {
    /// The borders a press here grabs.
    pub(crate) fn splits(self) -> Vec<Split> {
        match self {
            Self::Border(split) => vec![split],
            Self::Corner(row, column) => vec![row, column],
            Self::Chart | Self::Elsewhere => Vec::new(),
        }
    }

    /// The pointer shape for it, as OSC 22 names them (CSS cursor names).
    pub(crate) fn shape(self) -> &'static str {
        match self {
            Self::Border(split) if split.moves_horizontally() => "ew-resize",
            Self::Border(_) => "ns-resize",
            Self::Corner(..) => "move",
            Self::Chart => "pointer",
            Self::Elsewhere => "default",
        }
    }
}

impl Geometry {
    /// The border or corner under (`x`, `y`), if any: a corner where a row
    /// border's line crosses a column border's edge.
    pub(crate) fn grab_at(&self, x: u16, y: u16) -> Option<Target> {
        let split = self.border_at(x, y)?;
        if matches!(split, Split::Row(_)) {
            if let Some(column) = self.column_at(x, y).or_else(|| self.column_at(x, y + 1)) {
                return Some(Target::Corner(split, column));
            }
        }
        Some(Target::Border(split))
    }
}

/// Whether mlxtop has asked the terminal for a pointer shape this run, so a
/// run that ends abruptly still puts the default back.
pub(crate) static POINTER_CHANGED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// The OSC 22 request for the pointer shape `name` (a CSS cursor name).
/// Terminals without OSC 22 ignore it.
pub(crate) fn pointer_shape_request(name: &str) -> String {
    if name != "default" {
        POINTER_CHANGED.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    format!("\x1b]22;{name}\x1b\\")
}

/// One border of a drag: which, where the press was along its axis, and
/// the sizes its parts had then.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DragPart {
    pub(crate) split: Split,
    pub(crate) from: u16,
    pub(crate) sizes: Vec<u16>,
}

/// The border, or the two borders of a corner, being dragged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Drag {
    pub(crate) parts: Vec<DragPart>,
    pub(crate) moved: bool,
}

impl Drag {
    /// A drag of `target`'s borders, pressed at (`x`, `y`).
    pub(crate) fn start(geometry: &Geometry, target: Target, x: u16, y: u16) -> Option<Self> {
        let parts: Vec<DragPart> = target
            .splits()
            .into_iter()
            .filter_map(|split| {
                Some(DragPart {
                    split,
                    from: Self::axis(split, x, y),
                    sizes: geometry.sizes(split)?,
                })
            })
            .collect();
        (!parts.is_empty()).then_some(Self {
            parts,
            moved: false,
        })
    }

    /// The pointer's position along the axis `split` moves on.
    pub(crate) fn axis(split: Split, x: u16, y: u16) -> u16 {
        if split.moves_horizontally() {
            x
        } else {
            y
        }
    }

    /// `arranged` with every border of this drag where the pointer at
    /// (`x`, `y`) puts it, measured from the press; and whether the pointer
    /// is away from the press.
    pub(crate) fn apply(&self, arranged: Arrangement, x: u16, y: u16) -> (Arrangement, bool) {
        self.parts
            .iter()
            .fold((arranged, false), |(arranged, moved), part| {
                let delta = i32::from(Self::axis(part.split, x, y)) - i32::from(part.from);
                (
                    arranged.moved(part.split, &part.sizes, delta),
                    moved || delta != 0,
                )
            })
    }

    pub(crate) fn splits(&self) -> Vec<Split> {
        self.parts.iter().map(|part| part.split).collect()
    }
}

#[cfg(test)]
#[path = "tests/overview_layout.rs"]
mod tests;
