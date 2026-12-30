// SPDX-License-Identifier: MIT
use super::*;
use crate::theme::CYAN;
use ratatui::backend::TestBackend;
use ratatui::Terminal;

#[test]
fn the_axis_spans_what_the_window_holds_and_starts_at_zero_for_a_load() {
    let mib = |values: &[u64]| axis(values.iter().map(|value| value * MIB));
    // A loaded model moving by 200 MiB: the axis is its own span, rounded
    // outward to 128 MiB, so the two labels read 27.5 and 27.1 GiB.
    assert_eq!(
        mib(&[27_850, 28_050, 27_950]),
        Some((27_776 * MIB, 28_160 * MIB))
    );
    assert_eq!(
        (bytes(27_776 * MIB), bytes(28_160 * MIB)),
        ("27.1 GiB".into(), "27.5 GiB".into())
    );
    // A model loading from next to nothing: from zero.
    assert_eq!(mib(&[100, 9_000, 20_480]), Some((0, 24_576 * MIB)));
    // One value, also one on a step: the axis still has a height.
    assert_eq!(mib(&[28_000]), Some((27_904 * MIB, 28_032 * MIB)));
    assert_eq!(mib(&[28_160]), Some((28_160 * MIB, 28_288 * MIB)));
    // A small runtime gets a finer step.
    assert_eq!(mib(&[300, 340]), Some((288 * MIB, 352 * MIB)));
    assert_eq!(mib(&[]), None);
}

#[test]
fn two_readings_make_a_trend() {
    assert!(!has_trend(&[None, Some(1), None].into_iter().collect()));
    assert!(has_trend(&[Some(1), None, Some(2)].into_iter().collect()));
}

#[test]
fn the_chart_labels_both_ends_and_marks_the_peak_the_axis_reaches() {
    let history: VecDeque<Option<u64>> = [Some(27_850), None, Some(27_950), Some(28_050)]
        .into_iter()
        .map(|value| value.map(|mib| mib * MIB))
        .collect();
    let render = |peak: u64| {
        let mut terminal = Terminal::new(TestBackend::new(30, 4)).unwrap();
        let mut drew = false;
        terminal
            .draw(|frame| drew = draw(frame, frame.area(), &history, Some(peak * MIB)))
            .unwrap();
        let buffer = terminal.backend().buffer().clone();
        let rows: Vec<String> = (0..4)
            .map(|y| (0..30).map(|x| buffer[(x, y)].symbol()).collect())
            .collect();
        (drew, rows, buffer)
    };
    let (drew, rows, buffer) = render(28_100);
    assert!(drew);
    // The newest reading is the right edge; a sample with none is a gap.
    assert_eq!(rows[0], format!(" 27.5 GiB {}", "┄".repeat(20)));
    assert_eq!(rows[1], format!("{}▇", " ".repeat(29)));
    assert_eq!(rows[2], format!("{}▇█", " ".repeat(28)));
    assert_eq!(rows[3], format!(" 27.1 GiB {}▆ ██", " ".repeat(16)));
    assert_eq!(buffer[(29, 1)].fg, CYAN);
    assert!((0..30).all(|x| (0..4).all(|y| buffer[(x, y)].bg != CYAN)));
    assert_eq!(buffer[(10, 0)].fg, MUTED);
    // A peak far above what the window holds is not on this axis.
    let (drew, rows, _) = render(31_000);
    assert!(!drew);
    assert!(!rows.concat().contains('┄'));
}
