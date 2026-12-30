// SPDX-License-Identifier: MIT
//! Which dashboards the Overview shows, and how a row lays out without them.
//!
//! Every dashboard is on. Settings (or the config file's `panels` object,
//! one key per dashboard) turns one off; the Overview then lays that row
//! out without it, the dashboards left sharing its columns, and a row with
//! none left takes no rows at all. What is kept is which are off, not where
//! anything was, so an arrangement applies at any terminal size.
use ratatui::layout::Rect;
use serde_json::{Map, Value};

use crate::chart_navigation::Chart;

/// A dashboard the Overview can show or hide.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Dashboard {
    /// Memory: what the model's memory holds.
    Memory,
    /// KV cache: what the cache saves, and the runtime's disk under it.
    KvCache,
    /// Paging: swap, compression and file I/O.
    Paging,
    /// Prompt load: one bar per observed request.
    PromptLoad,
    /// Sessions and the queue under them.
    Sessions,
    /// Generation: tokens a second.
    Generation,
    /// Prefill: prompt tokens a second.
    Prefill,
    /// GPU: load, and its power under it.
    Gpu,
    /// The recent Journal.
    Journal,
}

/// Every dashboard, in the order the Overview draws them.
pub(crate) const ALL: &[Dashboard] = &[
    Dashboard::Memory,
    Dashboard::KvCache,
    Dashboard::Paging,
    Dashboard::PromptLoad,
    Dashboard::Sessions,
    Dashboard::Generation,
    Dashboard::Prefill,
    Dashboard::Gpu,
    Dashboard::Journal,
];

/// `dashboard`'s place in [`ALL`], or `ALL.len()` for one not in it.
fn index(dashboard: Dashboard) -> usize {
    ALL.iter()
        .position(|listed| *listed == dashboard)
        .unwrap_or(ALL.len())
}

impl Dashboard {
    /// The key under `panels` in the config file.
    pub(crate) const fn id(self) -> &'static str {
        match self {
            Self::Memory => "memory",
            Self::KvCache => "kv_cache",
            Self::Paging => "paging",
            Self::PromptLoad => "prompt_load",
            Self::Sessions => "sessions",
            Self::Generation => "generation",
            Self::Prefill => "prefill",
            Self::Gpu => "gpu",
            Self::Journal => "journal",
        }
    }

    /// The key Settings edits: `panels` holds it.
    pub(crate) const fn key(self) -> &'static str {
        match self {
            Self::Memory => "panels.memory",
            Self::KvCache => "panels.kv_cache",
            Self::Paging => "panels.paging",
            Self::PromptLoad => "panels.prompt_load",
            Self::Sessions => "panels.sessions",
            Self::Generation => "panels.generation",
            Self::Prefill => "panels.prefill",
            Self::Gpu => "panels.gpu",
            Self::Journal => "panels.journal",
        }
    }

    /// The name Settings and the Overview call it.
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Memory => "Memory",
            Self::KvCache => "KV cache",
            Self::Paging => "Paging",
            Self::PromptLoad => "Prompt load",
            Self::Sessions => "Sessions",
            Self::Generation => "Generation",
            Self::Prefill => "Prefill",
            Self::Gpu => "GPU",
            Self::Journal => "Journal",
        }
    }

    /// What hiding it costs, as Settings' help.
    pub(crate) const fn help(self) -> &'static str {
        match self {
            Self::Memory => "What the model's memory holds: wired, app, compressed and cached.",
            Self::KvCache => "The cache's hit rate, and the runtime's own disk traffic under it.",
            Self::Paging => "Swap, compression and file I/O: what the OS moves instead of RAM.",
            Self::PromptLoad => "One bar per observed request, its size and what it generated.",
            Self::Sessions => "Every client session with a request in the last ten minutes, and the queue under them.",
            Self::Generation => "Tokens a second the server wrote.",
            Self::Prefill => "Prompt tokens a second the server read.",
            Self::Gpu => "GPU load, and its power draw under it.",
            Self::Journal => "The recent Journal, and first-token latency beside it.",
        }
    }

    /// The Overview row it sits in: host, requests, throughput, Journal.
    pub(crate) const fn row(self) -> usize {
        match self {
            Self::Memory | Self::KvCache | Self::Paging => 0,
            Self::PromptLoad | Self::Sessions => 1,
            Self::Generation | Self::Prefill | Self::Gpu => 2,
            Self::Journal => 3,
        }
    }

    /// The grid columns it takes while its row is whole: prompt load and
    /// the Journal span more than one.
    pub(crate) const fn span(self) -> u16 {
        match self {
            Self::PromptLoad | Self::Journal => 2,
            _ => 1,
        }
    }

    /// The charts it draws: hiding a dashboard hides each of them, the
    /// runtime disk under the cache and the GPU's power under its load.
    pub(crate) const fn charts(self) -> &'static [Chart] {
        match self {
            Self::Memory => &[Chart::Memory],
            Self::KvCache => &[Chart::Cache, Chart::RuntimeDisk],
            Self::Paging => &[Chart::Paging, Chart::Compression, Chart::FileIo],
            Self::PromptLoad => &[Chart::Prompt],
            Self::Sessions => &[Chart::Queue, Chart::Service],
            Self::Generation => &[Chart::Generation],
            Self::Prefill => &[Chart::Prefill],
            Self::Gpu => &[Chart::Gpu, Chart::GpuPower, Chart::GpuMemory],
            Self::Journal => &[Chart::Latency],
        }
    }

    /// The dashboard a chart belongs to.
    pub(crate) fn of(chart: Chart) -> Self {
        ALL.iter()
            .copied()
            .find(|dashboard| dashboard.charts().contains(&chart))
            .unwrap_or(Self::Journal)
    }
}

/// Which dashboards are on: every one but those turned off.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Selection {
    off: [bool; ALL.len()],
}

impl Selection {
    /// The `panels` object of the config file; a key that is not a
    /// dashboard, or is not a boolean, is ignored.
    pub(crate) fn from_value(value: Option<&Value>) -> Self {
        let mut selection = Self::default();
        let Some(Value::Object(object)) = value else {
            return selection;
        };
        for (key, shown) in object {
            let Some(dashboard) = ALL.iter().copied().find(|d| d.id() == key) else {
                continue;
            };
            if let Some(shown) = shown.as_bool() {
                selection.off[index(dashboard)] = !shown;
            }
        }
        selection
    }

    /// As the config file keeps it: only what is off, and nothing at all
    /// when every dashboard is on.
    pub(crate) fn to_value(self) -> Option<Value> {
        if self.is_default() {
            return None;
        }
        let mut object = Map::new();
        for dashboard in ALL {
            if !self.shown(*dashboard) {
                object.insert(dashboard.id().to_owned(), Value::Bool(false));
            }
        }
        (!object.is_empty()).then_some(Value::Object(object))
    }

    /// Every dashboard on, as a fresh config is.
    pub(crate) fn is_default(&self) -> bool {
        !self.off.iter().any(|off| *off)
    }

    /// Whether `dashboard` is on. One not in [`ALL`] counts as on.
    pub(crate) fn shown(self, dashboard: Dashboard) -> bool {
        self.off.get(index(dashboard)).is_none_or(|off| !*off)
    }

    /// Whether any dashboard of `row` is on.
    pub(crate) fn row_shown(self, row: usize) -> bool {
        ALL.iter().any(|d| d.row() == row && self.shown(*d))
    }

    /// The row's dashboards that are on, in drawing order.
    pub(crate) fn row(self, row: usize) -> Vec<Dashboard> {
        ALL.iter()
            .copied()
            .filter(|d| d.row() == row && self.shown(*d))
            .collect()
    }

    /// A chart of a dashboard that is on, for the selection to fall back to
    /// when the one it was on is hidden. `None` when every dashboard is off.
    pub(crate) fn shown_chart(self) -> Option<Chart> {
        ALL.iter()
            .find(|dashboard| self.shown(**dashboard))
            .and_then(|dashboard| dashboard.charts().first().copied())
    }

    /// The dashboards turned off.
    pub(crate) fn hidden(self) -> Vec<Dashboard> {
        ALL.iter().copied().filter(|d| !self.shown(*d)).collect()
    }

    /// Turn `key`'s dashboard (`panels.<id>`) off or on; `None` when the key
    /// is not one. Whether the dashboard is on afterwards.
    pub(crate) fn toggle(&mut self, key: &str) -> Option<bool> {
        let dashboard = ALL.iter().copied().find(|d| d.id() == key)?;
        let at = index(dashboard);
        self.off[at] = !self.off[at];
        Some(!self.off[at])
    }
}

/// The columns a row's shown dashboards share: the grid's columns merged by
/// each dashboard's span, the last taking what is left of the row. A row
/// with one dashboard left gives it the whole row.
pub(crate) fn row_columns(grid: [Rect; 3], shown: &[Dashboard]) -> Vec<Rect> {
    let mut columns = Vec::with_capacity(shown.len());
    let mut column = 0usize;
    for (position, dashboard) in shown.iter().enumerate() {
        let room = grid.len().saturating_sub(column);
        let span = if position + 1 == shown.len() {
            room
        } else {
            usize::from(dashboard.span()).min(room)
        };
        if span == 0 {
            break;
        }
        columns.push(
            grid[column..column + span]
                .iter()
                .copied()
                .reduce(|left, right| left.union(right))
                .unwrap_or(grid[column]),
        );
        column += span;
    }
    columns
}

#[cfg(test)]
#[path = "tests/panels.rs"]
mod tests;
