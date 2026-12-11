// SPDX-License-Identifier: MIT
use super::*;

fn text(spans: &[Span]) -> String {
    spans.iter().map(|span| span.content.as_ref()).collect()
}

#[test]
fn parts_take_their_share_and_none_that_took_time_is_left_out() {
    assert_eq!(split(&[0.0, 8.0, 2.0], 10), [0, 8, 2]);
    // A one-second wait before a long answer still has its cell.
    assert_eq!(split(&[1.0, 0.0, 99.0], 10), [1, 0, 9]);
    // Fewer cells than parts: each part still has one.
    assert_eq!(split(&[1.0, 1.0, 1.0], 2), [1, 1, 1]);
    assert_eq!(split(&[0.0, 0.0, 0.0], 10), [0, 0, 0]);
    // Largest remainder: thirds of ten.
    assert_eq!(split(&[1.0, 1.0, 1.0], 10).iter().sum::<usize>(), 10);
}

#[test]
fn a_requests_bar_is_as_long_as_its_time_against_the_slowest_shown() {
    // Ten seconds of twenty: half of sixteen cells, prompt then answer.
    let spans = phase_spans([0.0, 8.0, 2.0], 20.0, 16);
    assert_eq!(
        text(&spans),
        format!("{}{}{}", "▂".repeat(6), "▄".repeat(2), " ".repeat(8))
    );
    assert_eq!(spans[0].style.fg, Some(BLUE));
    assert_eq!(spans[1].style.fg, Some(CYAN));
    // The slowest fills the bar; waiting leads in its own colour.
    let spans = phase_spans([5.0, 5.0, 10.0], 20.0, 16);
    assert_eq!(
        text(&spans),
        format!("{}{}{}", "·".repeat(4), "▂".repeat(4), "▄".repeat(8))
    );
    assert_eq!(spans[0].style.fg, Some(YELLOW));
    // A request far quicker than the slowest still shows what it did.
    assert_eq!(
        text(&phase_spans([0.0, 0.1, 0.1], 600.0, 16)).trim_end(),
        "▂▄"
    );
    // No time measured: a blank bar, the column kept.
    assert_eq!(
        text(&phase_spans([0.0, 0.0, 0.0], 20.0, 16)),
        " ".repeat(16)
    );
}

#[test]
fn shares_of_a_whole_leave_the_rest_as_a_track() {
    // 6 s reading and 4 s writing of 25 s watched.
    let spans = share_spans([0.0, 6.0, 4.0], 25.0, 25);
    assert_eq!(
        text(&spans),
        format!("{}{}{}", "▂".repeat(6), "▄".repeat(4), "▁".repeat(15))
    );
    assert_eq!(spans[2].style.fg, Some(EDGE));
    // The parts are the whole: no track.
    assert_eq!(
        text(&share_spans([0.0, 85.0, 15.0], 100.0, 20)),
        format!("{}{}", "▂".repeat(17), "▄".repeat(3))
    );
}

#[test]
fn the_cached_share_is_green_on_the_computed_blue() {
    let span = cached_span(880, 1000, 8);
    assert_eq!(span.content, "███████ ");
    assert_eq!((span.style.fg, span.style.bg), (Some(GREEN), Some(BLUE)));
    assert_eq!(cached_span(0, 1000, 8).content, "        ");
    assert_eq!(cached_span(5000, 1000, 8).content, "████████");
}
