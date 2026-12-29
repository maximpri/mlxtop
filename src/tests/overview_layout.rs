use super::*;
use serde_json::json;

#[test]
fn shares_become_cells_that_sum_to_the_total_and_keep_their_minimums() {
    assert_eq!(apportion(40, [0.25, 0.25, 0.25, 0.25], [1; 4]), [10; 4]);
    let cells = apportion(37, [0.3, 0.25, 0.3, 0.15], ROW_MIN);
    assert_eq!(cells.iter().sum::<u16>(), 37);
    // A share too small for its minimum takes the minimum; the others give it.
    let cells = apportion(30, [0.9, 0.05, 0.04, 0.01], ROW_MIN);
    assert_eq!(cells.iter().sum::<u16>(), 30);
    for (cell, min) in cells.iter().zip(ROW_MIN) {
        assert!(*cell >= min, "{cells:?}");
    }
    // Without room for every minimum, plainly by share.
    assert_eq!(
        apportion(10, [0.5, 0.5, 0.0001, 0.0001], ROW_MIN)
            .iter()
            .sum::<u16>(),
        10
    );
}

#[test]
fn a_border_moves_cells_between_its_neighbours_and_stops_at_their_minimums() {
    assert_eq!(
        resize(&[10, 10, 10, 6], 0, 3, &ROW_MIN),
        Some(vec![13, 7, 10, 6])
    );
    // The second row stops at its three-row minimum.
    assert_eq!(
        resize(&[10, 10, 10, 6], 0, 9, &ROW_MIN),
        Some(vec![17, 3, 10, 6])
    );
    // The throughput row needs four lines.
    assert_eq!(
        resize(&[10, 10, 10, 6], 0, -9, &ROW_MIN),
        Some(vec![4, 16, 10, 6])
    );
    // No border after the last part.
    assert_eq!(resize(&[10, 10], 1, 1, &ROW_MIN), None);
}

#[test]
fn stored_row_weights_follow_their_panels_when_inference_moves_up() {
    let old = json!({"rows":[11.0,8.0,12.0,6.0]});
    let layout = Arrangement::from_value(Some(&old));
    assert_eq!(layout.rows, Some([12., 8., 11., 6.]));
    assert_eq!(layout.to_value().unwrap()["rows"], old["rows"]);
}

#[test]
fn a_moved_border_is_kept_as_shares_and_resets_alone() {
    let arranged = Arrangement::default().moved(Split::Row(2), &[11, 10, 10, 6], 2);
    let rows = arranged.rows.unwrap();
    assert_eq!(apportion(37, rows, ROW_MIN), [11, 10, 12, 4]);
    let both = arranged.moved(Split::Column(0), &[60, 60, 60], -10);
    assert_eq!(
        apportion(180, both.columns.unwrap(), [COLUMN_MIN; 3]),
        [50, 70, 60]
    );
    // GPU power stops at its four-row minimum.
    let stacked = both.moved(Split::Gpu, &[5, 5], 2);
    assert_eq!(stacked.gpu_split, Some(0.6));
    // Resetting one border leaves the others.
    let reset = stacked.reset(Split::Column(1));
    assert_eq!(reset.columns, None);
    assert_eq!(reset.rows, arranged.rows);
    assert_eq!(reset.gpu_split, Some(0.6));
}

#[test]
fn the_config_keeps_shares_and_ignores_what_is_malformed() {
    let arranged = Arrangement::default()
        .moved(Split::Row(0), &[11, 10, 10, 6], 1)
        .moved(Split::Cache, &[6, 6], -1);
    let value = arranged.to_value().unwrap();
    assert_eq!(Arrangement::from_value(Some(&value)), arranged);
    assert_eq!(Arrangement::default().to_value(), None);
    // Wrong shapes, negative or non-finite shares, splits outside 0–1.
    let odd =
        json!({"rows": [1, -1, 1, 1], "columns": [1, 1], "gpu_split": 1.5, "cache_split": 0.4});
    assert_eq!(
        Arrangement::from_value(Some(&odd)),
        Arrangement {
            cache_split: Some(0.4),
            ..Arrangement::default()
        }
    );
    assert_eq!(
        Arrangement::from_value(Some(&json!("tall"))),
        Arrangement::default()
    );
    assert_eq!(Arrangement::from_value(None), Arrangement::default());
}

#[test]
fn default_columns_and_stacks_are_unchanged() {
    // Wide terminals use weighted columns (wider memory/generation, leaner KV/prefill,
    // generous sessions/GPU); narrow terminals (< 96) fall back to equal thirds.
    let area = Rect::new(0, 0, 180, 40);
    let wide = columns(area, None);
    assert_eq!(wide.iter().map(|c| c.width).sum::<u16>(), 180);
    assert!(wide[0].width > wide[1].width && wide[2].width > wide[1].width);
    let compact = Rect::new(0, 0, 80, 24);
    let thirds: [Rect; 3] =
        ratatui::layout::Layout::horizontal([ratatui::layout::Constraint::Ratio(1, 3); 3])
            .areas(compact);
    assert_eq!(columns(compact, None), thirds);
    let [top, bottom] = stacked(Rect::new(0, 0, 60, 11), None);
    assert_eq!((top.height, bottom.height), (6, 5));
    // Arranged: every column at least twenty wide.
    let narrow = columns(area, Some([0.01, 0.5, 0.49]));
    assert!(narrow.iter().all(|c| c.width >= COLUMN_MIN), "{narrow:?}");
    assert_eq!(narrow.iter().map(|c| c.width).sum::<u16>(), 180);
    let [top, bottom] = stacked(Rect::new(0, 0, 60, 10), Some(0.95));
    assert_eq!((top.height, bottom.height), (6, 4));
}

fn geometry() -> Geometry {
    // Rows at 5, 16, 26 and 36, 180 columns of 60.
    let row = |y, height| Rect::new(0, y, 180, height);
    let column = |x| Rect::new(x, 0, 60, 0);
    Geometry {
        rows: Some([row(5, 11), row(16, 10), row(26, 10), row(36, 6)]),
        columns: Some([column(0), column(60), column(120)]),
        gpu: Some([Rect::new(120, 26, 60, 5), Rect::new(120, 31, 60, 5)]),
        grid_borders: [
            [
                Rect::new(59, 5, 2, 11),
                Rect::default(),
                Rect::new(59, 26, 2, 10),
            ],
            [
                Rect::new(119, 5, 2, 11),
                Rect::new(119, 16, 2, 10),
                Rect::new(119, 26, 2, 10),
            ],
        ],
        ..Default::default()
    }
}

#[test]
fn a_press_finds_the_border_under_it_and_a_title_row_stays_a_click() {
    let geometry = geometry();
    // The host row's lower edge.
    assert_eq!(geometry.border_at(10, 15), Some(Split::Row(0)));
    // The requests row's title row is not a border.
    assert_eq!(geometry.border_at(10, 16), None);
    // GPU load's lower edge wins over nothing else there.
    assert_eq!(geometry.border_at(130, 30), Some(Split::Gpu));
    // Either side of a vertical border, in the host row.
    assert_eq!(geometry.border_at(59, 8), Some(Split::Column(0)));
    assert_eq!(geometry.border_at(60, 8), Some(Split::Column(0)));
    // Prompt load spans the first two columns: no border there…
    assert_eq!(geometry.border_at(59, 20), None);
    // …but there is one before sessions.
    assert_eq!(geometry.border_at(120, 20), Some(Split::Column(1)));
    // The Journal has no columns.
    assert_eq!(geometry.border_at(60, 38), None);
    // Inside a panel, nothing.
    assert_eq!(geometry.border_at(30, 8), None);
    assert_eq!(Geometry::default().border_at(59, 8), None);
}

#[test]
fn a_nudge_moves_the_chart_s_own_edge() {
    let geometry = geometry();
    let generation = Rect::new(0, 26, 60, 10);
    assert_eq!(
        geometry.nudge(generation, true, true),
        Some((Split::Column(0), 1))
    );
    assert_eq!(
        geometry.nudge(generation, false, true),
        Some((Split::Row(2), 1))
    );
    // The last column grows by moving its left edge left.
    let paging = Rect::new(120, 5, 60, 11);
    assert_eq!(
        geometry.nudge(paging, true, true),
        Some((Split::Column(1), -1))
    );
    // The lower of two stacked charts grows by moving the split up.
    let power = Rect::new(120, 31, 60, 5);
    assert_eq!(geometry.nudge(power, false, true), Some((Split::Gpu, -1)));
    // The Journal, the last row, grows by moving the border above it up.
    let journal = Rect::new(0, 36, 180, 6);
    assert_eq!(
        geometry.nudge(journal, false, true),
        Some((Split::Row(2), -1))
    );
    assert_eq!(geometry.nudge(journal, true, true), None);
}

#[test]
fn a_dragged_border_is_highlighted_where_a_press_grabs_it() {
    let geometry = geometry();
    // A row border: the lower edge of the row above, along its whole
    // length. The title row under it selects a chart, so it is not marked.
    let row = geometry.border_cells(Split::Row(0));
    assert_eq!(row.len(), 180);
    assert!(row.contains(&(0, 15)) && row.contains(&(179, 15)));
    assert!(!row.iter().any(|(_, y)| *y == 16));
    // The first column border runs through the host and throughput rows
    // only, both edge columns.
    let column = geometry.border_cells(Split::Column(0));
    assert!(column.contains(&(59, 5)) && column.contains(&(60, 35)));
    assert!(!column.iter().any(|(_, y)| (16..26).contains(y)));
}
