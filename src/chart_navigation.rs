// SPDX-License-Identifier: MIT
use crate::domain::ChartMetric;
use crate::theme::CYAN;
use crossterm::event::KeyCode;
use ratatui::layout::Rect;
use ratatui::Frame;

use std::cell::{Cell, RefCell};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Chart {
    #[default]
    Prompt,
    Generation,
    Prefill,
    Cache,
    Gpu,
    Memory,
    Paging,
    FileIo,
    Queue,
    Latency,
    Compression,
    /// What the GPU draws, under its load chart.
    GpuPower,
    /// The runtime's own disk traffic, under the KV cache chart.
    RuntimeDisk,
    GpuMemory,
    Service,
}

impl From<ChartMetric> for Chart {
    fn from(metric: ChartMetric) -> Self {
        match metric {
            ChartMetric::Generation => Self::Generation,
            ChartMetric::Prefill => Self::Prefill,
            ChartMetric::Cache => Self::Cache,
            ChartMetric::Disk => Self::RuntimeDisk,
            ChartMetric::GpuPower => Self::GpuPower,
            ChartMetric::Gpu => Self::Gpu,
            ChartMetric::Memory => Self::Memory,
            ChartMetric::Swap => Self::Paging,
            ChartMetric::FileIo => Self::FileIo,
            ChartMetric::Compression => Self::Compression,
        }
    }
}

impl Chart {
    pub fn has_border(self, area: Rect) -> bool {
        crate::theme::has_panel_border(area)
            || (self == Chart::Prompt
                && area.height == 3
                && area.width >= crate::request_dashboard::UNIFIED_MIN_WIDTH)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Prompt => "prompt load",
            Self::Generation => "generation",
            Self::Prefill => "prefill",
            Self::Cache => "cache",
            Self::Gpu => "GPU",
            Self::Memory => "memory",
            Self::Paging => "paging",
            Self::FileIo => "file I/O",
            Self::Queue => "queue",
            Self::Latency => "first token",
            Self::Compression => "compression",
            Self::GpuPower => "GPU power",
            Self::RuntimeDisk => "runtime disk",
            Self::GpuMemory => "VRAM",
            Self::Service => "latency",
        }
    }
}

pub(super) struct Navigation {
    pub focused: Chart,
    pub expanded: bool,
    /// Explicitly open server metrics even when request history is present.
    pub serving: bool,
    zoom: [u16; 15],
    /// Polls back from the latest point on the paused inference charts.
    pub cursor: Cell<usize>,
    pub overview_samples: Cell<Option<usize>>,
    pub regions: RefCell<Vec<(Chart, Rect)>>,
    /// Whether the runtime disk panel is drawn under the KV cache chart, so
    /// the cache chart leaves the weights row and disk lanes to it.
    pub disk_split: Cell<bool>,
    /// Whether the GPU power chart is drawn under the GPU load chart, so
    /// the load chart's edge leaves the cards' power to it.
    pub gpu_power_split: Cell<bool>,
    /// Whether the compression chart is drawn as its own panel under paging,
    /// so a compression-attributed slowdown tags it instead of paging.
    pub compression_split: Cell<bool>,
    /// How the user arranged the Overview, as shares (`layout` in the config).
    pub arrangement: Cell<crate::overview_layout::Arrangement>,
    /// Where the Overview's movable borders were on the last frame.
    pub geometry: Cell<crate::overview_layout::Geometry>,
    /// Each shown dashboard's panel on the last frame, for the close mark
    /// in its top-right corner and the press that hides it.
    pub close: RefCell<Vec<(crate::panels::Dashboard, Rect)>>,
    /// The border being dragged, if any.
    pub drag: RefCell<Option<crate::overview_layout::Drag>>,
    /// The last press on a border, to recognise a double click there.
    pub border_click: Cell<Option<(std::time::Instant, crate::overview_layout::Target)>>,
    /// What the pointer is over, from the last mouse event.
    pub hover: Cell<crate::overview_layout::Target>,
    /// Where the pointer is, while it is over the Overview: the resize
    /// arrows are drawn on the border there.
    pub pointer: Cell<Option<(u16, u16)>>,
    /// Whether the terminal is asked to change the pointer's shape
    /// (`pointer_shapes` in the config).
    pub pointer_shapes: Cell<bool>,
    /// The pointer shape last asked of the terminal.
    pub pointer_shown: Cell<&'static str>,
}

impl Default for Navigation {
    fn default() -> Self {
        Self {
            focused: Chart::Prompt,
            expanded: false,
            serving: false,
            zoom: [1; 15],
            cursor: Cell::new(0),
            overview_samples: Cell::new(None),
            regions: RefCell::new(Vec::new()),
            disk_split: Cell::new(false),
            gpu_power_split: Cell::new(false),
            compression_split: Cell::new(false),
            arrangement: Cell::new(Default::default()),
            geometry: Cell::new(Default::default()),
            close: RefCell::new(Vec::new()),
            drag: RefCell::new(None),
            border_click: Cell::new(None),
            hover: Cell::new(crate::overview_layout::Target::Elsewhere),
            pointer: Cell::new(None),
            pointer_shapes: Cell::new(true),
            pointer_shown: Cell::new("default"),
        }
    }
}

impl Navigation {
    pub fn register(&self, chart: Chart, area: Rect) {
        if area.width >= 4 && area.height >= 1 {
            let mut regions = self.regions.borrow_mut();
            if let Some(region) = regions.iter_mut().find(|region| region.0 == chart) {
                region.1 = area;
            } else {
                regions.push((chart, area));
                // Keep keyboard order stable when responsive layouts move charts.
                regions.sort_by_key(|(chart, _)| *chart as usize);
            }
        }
    }

    pub fn at(&self, x: u16, y: u16) -> Option<Chart> {
        self.regions.borrow().iter().find_map(|(chart, area)| {
            (area.contains((x, y).into()) && (!self.expanded || *chart == self.focused))
                .then_some(*chart)
        })
    }

    // Time-series panels share zoom so their horizontal positions stay comparable.
    // Request-sized bars keep independent ordinal zoom.
    fn zoom_index(chart: Chart) -> usize {
        match chart {
            Chart::Prompt | Chart::Latency => chart as usize,
            _ => Chart::Generation as usize,
        }
    }

    pub fn zoom(&self, chart: Chart) -> u16 {
        self.zoom[Self::zoom_index(chart)]
    }

    pub fn visible_samples(&self, chart: Chart, width: usize) -> usize {
        self.overview_samples
            .get()
            .unwrap_or(width)
            .min(width)
            .div_ceil(usize::from(self.zoom(chart)))
            .max(1)
    }

    pub fn change_zoom(&mut self, inward: bool) {
        let zoom = &mut self.zoom[Self::zoom_index(self.focused)];
        *zoom = if inward {
            (*zoom * 2).min(8)
        } else {
            (*zoom / 2).max(1)
        };
    }

    pub fn reset_zoom(&mut self) {
        self.zoom[Self::zoom_index(self.focused)] = 1;
    }

    pub fn cycle(&mut self, backwards: bool) {
        let regions = self.regions.borrow();
        if regions.is_empty() {
            return;
        }
        let index = regions
            .iter()
            .position(|(chart, _)| *chart == self.focused)
            .unwrap_or(0);
        self.focused = regions[if backwards {
            (index + regions.len() - 1) % regions.len()
        } else {
            (index + 1) % regions.len()
        }]
        .0;
    }

    pub fn move_focus(&mut self, key: KeyCode) {
        let regions = self.regions.borrow();
        let Some((_, current)) = regions.iter().find(|(chart, _)| *chart == self.focused) else {
            if let Some((chart, _)) = regions.first() {
                self.focused = *chart;
            }
            return;
        };
        let center = |area: Rect| {
            (
                i32::from(area.x) * 2 + i32::from(area.width),
                i32::from(area.y) * 2 + i32::from(area.height),
            )
        };
        let (cx, cy) = center(*current);
        if let Some((chart, _)) = regions
            .iter()
            .filter(|(chart, area)| {
                let (x, y) = center(*area);
                *chart != self.focused
                    && match key {
                        KeyCode::Left => x < cx,
                        KeyCode::Right => x > cx,
                        KeyCode::Up => y < cy,
                        KeyCode::Down => y > cy,
                        _ => false,
                    }
            })
            .min_by_key(|(_, area)| {
                let (x, y) = center(*area);
                // Choose a directly aligned neighbor before a diagonal one.
                // Full-width prompt history must not steal Left/Right from
                // the adjacent generation and prefill charts above it.
                match key {
                    KeyCode::Left | KeyCode::Right => (
                        !(area.y < current.bottom() && current.y < area.bottom()),
                        0,
                        (y - cy).abs() * 4 + (x - cx).abs(),
                    ),
                    // Up and Down go to the adjacent row first, by the gap
                    // between edges: a short panel must not lose to a tall
                    // one further away just because their centres differ.
                    _ => (
                        !(area.x < current.right() && current.x < area.right()),
                        if key == KeyCode::Down {
                            i32::from(area.y) - i32::from(current.bottom())
                        } else {
                            i32::from(current.y) - i32::from(area.bottom())
                        },
                        (x - cx).abs(),
                    ),
                }
            })
        {
            self.focused = *chart;
        }
    }

    pub fn decorate(&self, frame: &mut Frame) {
        let regions = self.regions.borrow();
        let Some((_, area)) = regions.iter().find(|(chart, _)| *chart == self.focused) else {
            return;
        };
        if area.is_empty() {
            return;
        }
        // Highlight the rounded border in cyan when the panel is bordered;
        // on compact borderless panels, place `▸` beside the title.
        if self.focused.has_border(*area) {
            crate::theme::tint_panel_border(frame, *area, CYAN);
        } else {
            let buffer = frame.buffer_mut();
            let cell = &mut buffer[(area.x, area.y)];
            cell.set_symbol("▸");
            cell.set_fg(CYAN);
            cell.modifier.insert(ratatui::style::Modifier::BOLD);
        }
    }
}
