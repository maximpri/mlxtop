//! Which dashboards the Overview shows, and how a row lays out without them.

use ratatui::layout::Rect;
use serde_json::{json, Value};

use crate::chart_navigation::Chart;
use crate::panels::{row_columns, Dashboard, Selection, ALL};

#[test]
fn every_dashboard_is_listed_once_and_finds_its_own_place() {
    let mut seen: Vec<Dashboard> = Vec::new();
    for dashboard in ALL {
        assert!(!seen.contains(dashboard), "{dashboard:?} listed twice");
        // Its place in the list is the place its flags are kept in.
        assert_eq!(ALL[super::index(*dashboard)], *dashboard);
        // Every dashboard is named, and named differently.
        assert!(!dashboard.id().is_empty());
        assert!(!dashboard.label().is_empty());
        assert!(!dashboard.help().is_empty());
        assert!(!dashboard.charts().is_empty());
        seen.push(*dashboard);
    }
    assert_eq!(seen.len(), ALL.len());
    let ids: Vec<&str> = ALL.iter().map(|d| d.id()).collect();
    let mut unique = ids.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(ids.len(), unique.len(), "two dashboards share a key");
}

#[test]
fn every_chart_belongs_to_a_dashboard_and_no_dashboard_claims_two() {
    const CHARTS: &[Chart] = &[
        Chart::Prompt,
        Chart::Generation,
        Chart::Prefill,
        Chart::Cache,
        Chart::Gpu,
        Chart::Memory,
        Chart::Paging,
        Chart::FileIo,
        Chart::Queue,
        Chart::Latency,
        Chart::Compression,
        Chart::GpuPower,
        Chart::RuntimeDisk,
        Chart::GpuMemory,
        Chart::Service,
    ];
    let mut claimed: Vec<Chart> = Vec::new();
    for dashboard in ALL {
        for chart in dashboard.charts() {
            assert!(CHARTS.contains(chart), "{chart:?} is no chart");
            assert_eq!(Dashboard::of(*chart), *dashboard, "{chart:?}");
            assert!(!claimed.contains(chart), "{chart:?} claimed twice");
            claimed.push(*chart);
        }
    }
    for chart in CHARTS {
        assert!(claimed.contains(chart), "{chart:?} belongs to no dashboard");
    }
}

#[test]
fn rows_hold_the_dashboards_the_overview_draws_in_them() {
    let rows: Vec<Vec<Dashboard>> = (0..4)
        .map(|row| {
            ALL.iter()
                .copied()
                .filter(|dashboard| dashboard.row() == row)
                .collect()
        })
        .collect();
    assert_eq!(
        rows,
        [
            vec![Dashboard::Memory, Dashboard::KvCache, Dashboard::Paging],
            vec![Dashboard::PromptLoad, Dashboard::Sessions],
            vec![Dashboard::Generation, Dashboard::Prefill, Dashboard::Gpu],
            vec![Dashboard::Journal],
        ]
    );
    // A row's spans fill its three columns while it is whole.
    let spans: Vec<u16> = rows[0].iter().map(|d| d.span()).collect();
    assert_eq!(spans, [1, 1, 1]);
    assert_eq!(Dashboard::PromptLoad.span() + Dashboard::Sessions.span(), 3);
    assert_eq!(Dashboard::Journal.span(), 2);
}

#[test]
fn a_selection_is_every_dashboard_on_until_one_is_turned_off() {
    let selection = Selection::default();
    assert!(selection.is_default());
    assert_eq!(selection.to_value(), None);
    assert!(ALL.iter().all(|d| selection.shown(*d)));

    let mut selection = Selection::default();
    assert_eq!(selection.toggle("paging"), Some(false));
    assert!(!selection.shown(Dashboard::Paging));
    assert!(selection.shown(Dashboard::Memory));
    assert_eq!(selection.hidden(), [Dashboard::Paging]);
    // Turning it back on leaves nothing to keep, so the file keeps nothing.
    assert_eq!(selection.toggle("paging"), Some(true));
    assert!(selection.is_default());
    assert_eq!(selection.to_value(), None);
    // A key that is no dashboard changes nothing.
    assert_eq!(selection.toggle("nonsense"), None);
}

#[test]
fn the_file_keeps_only_what_is_off_and_ignores_what_it_does_not_know() {
    let mut selection = Selection::default();
    selection.toggle("gpu");
    selection.toggle("journal");
    assert_eq!(
        selection.to_value(),
        Some(json!({"gpu": false, "journal": false}))
    );

    // A key that is not a dashboard, or not a boolean, is ignored; the rest
    // of the object still applies.
    let file = json!({"gpu": false, "nonsense": false, "memory": "off", "paging": true});
    let selection = Selection::from_value(Some(&file));
    assert!(!selection.shown(Dashboard::Gpu));
    assert!(selection.shown(Dashboard::Memory));
    assert!(selection.shown(Dashboard::Paging));
    assert_eq!(selection.hidden(), [Dashboard::Gpu]);

    // Nothing, an empty object and a wrong type are every dashboard on.
    for value in [None, Some(&Value::Null), Some(&json!("gpu"))] {
        assert!(Selection::from_value(value).is_default());
    }
}

#[test]
fn a_row_without_a_dashboard_takes_no_rows_and_the_rest_keep_their_shares() {
    let selection = Selection::default();
    assert!((0..4).all(|row| selection.row_shown(row)));
    assert_eq!(selection.row(0).len(), 3);

    let mut selection = Selection::default();
    selection.toggle("generation");
    selection.toggle("prefill");
    selection.toggle("gpu");
    assert!(!selection.row_shown(2));
    assert_eq!((0..4).filter(|row| selection.row_shown(*row)).count(), 3);
    assert_eq!(selection.row(2), Vec::<Dashboard>::new());
    // The other rows are untouched by one row being empty.
    assert_eq!(
        selection.row(0),
        [Dashboard::Memory, Dashboard::KvCache, Dashboard::Paging]
    );
}

#[test]
fn a_rows_columns_are_merged_by_what_is_left_of_them() {
    let grid = [
        Rect::new(0, 0, 30, 10),
        Rect::new(30, 0, 30, 10),
        Rect::new(60, 0, 30, 10),
    ];
    let whole = [Dashboard::Memory, Dashboard::KvCache, Dashboard::Paging];
    assert_eq!(row_columns(grid, &whole), grid);

    // Paging off: the cache column takes its width.
    let two = [Dashboard::Memory, Dashboard::KvCache];
    assert_eq!(
        row_columns(grid, &two),
        [Rect::new(0, 0, 30, 10), Rect::new(30, 0, 60, 10)]
    );
    // One left takes the whole row, whatever its span.
    assert_eq!(
        row_columns(grid, &[Dashboard::Paging]),
        [Rect::new(0, 0, 90, 10)]
    );
    // Prompt load's two columns and the sessions' one, as the Overview has it.
    let requests = [Dashboard::PromptLoad, Dashboard::Sessions];
    assert_eq!(
        row_columns(grid, &requests),
        [Rect::new(0, 0, 60, 10), Rect::new(60, 0, 30, 10)]
    );
    // The sessions alone take the row they were in.
    assert_eq!(
        row_columns(grid, &[Dashboard::Sessions]),
        [Rect::new(0, 0, 90, 10)]
    );
    // Nothing shown, nothing drawn.
    assert!(row_columns(grid, &[]).is_empty());
}
