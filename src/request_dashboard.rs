// SPDX-License-Identifier: MIT
use crate::config::Thresholds;
use crate::domain::{ChartMetric, Sample};
use crate::formatting::token_count as exact;
use crate::formatting::{
    compact_label, compact_tokens, duration_label, progress_percent, telemetry_age, time_left_label,
};
use crate::request_history::{same_request, Entry, History};
use crate::theme::{draw_canvas_panel, heading_span, BLUE, CYAN, DIM, EDGE, GREEN, MUTED, PANEL};
use crate::{chart_scale, domain};
use ratatui::layout::{Alignment, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;
use std::time::SystemTime;

impl Thresholds {
    pub(crate) fn request_cache_tone(self, prompt: u64, cached: u64, opens: bool) -> domain::Tone {
        if prompt < self.cache_graded_prompt || opens {
            return domain::Tone::Cyan;
        }
        ChartMetric::Cache.tone((u128::from(cached) * 100 / u128::from(prompt)) as u64, self)
    }
}

/// Local time when the offset is known, matching Journal; otherwise labeled UTC.
fn clock_stamp(at: SystemTime, utc_offset: Option<i32>) -> String {
    let Ok(elapsed) = at.duration_since(SystemTime::UNIX_EPOCH) else {
        return "--:--:--".into();
    };
    let shifted =
        i64::try_from(elapsed.as_secs()).unwrap_or(0) + i64::from(utc_offset.unwrap_or(0));
    let suffix = if utc_offset.is_some() { "" } else { " UTC" };
    let seconds = shifted.rem_euclid(86_400);
    let hours = seconds / 3_600;
    let minutes = (seconds % 3_600) / 60;
    let seconds = seconds % 60;
    format!("{hours:02}:{minutes:02}:{seconds:02}{suffix}")
}

/// A runtime can list a prefill before publishing the tokenized length.
fn pending_size(usage: &domain::RequestUsage) -> bool {
    // Mid-prefill on a runtime that counts as it reads, or passing through
    // `mlxtop proxy`, where the engine says its size when it ends.
    !usage.completed && usage.prompt == 0
}

/// The change from the request before in its conversation (`letter`), when there
/// is one to compare with.
fn compact_comparison(
    current: &domain::RequestUsage,
    previous: Option<&Entry>,
    letter: Option<&str>,
) -> String {
    let Some(previous) = previous else {
        return String::new();
    };
    if !comparable(current, &previous.usage)
        || current.prompt == previous.usage.prompt
        || pending_size(current)
        || pending_size(&previous.usage)
    {
        return String::new();
    }
    let sign = if current.prompt >= previous.usage.prompt {
        "+"
    } else {
        "−"
    };
    let amount = current.prompt.abs_diff(previous.usage.prompt);
    let percent = if previous.usage.prompt > 0 {
        format!(
            " ({sign}{:.1}%)",
            amount as f64 / previous.usage.prompt as f64 * 100.0
        )
    } else {
        String::new()
    };
    let within = letter
        .map(|letter| format!(" in {letter}"))
        .unwrap_or_default();
    format!("Δ {sign}{}{percent} vs previous{within}", exact(amount))
}

fn history_window(history: &History, index: usize, width: u16, zoom: u16) -> (usize, usize, u16) {
    let width = width.max(1);
    let label_width = history
        .entries
        .iter()
        .take(index + 1)
        .rev()
        .take(usize::from(width / 6).max(1))
        .map(|entry| compact_tokens(entry.usage.prompt).len() as u16)
        .max()
        .unwrap_or(1)
        .max(4);
    // Newest requests stay at the right edge, just like the time series.
    // A short history must not stretch its slots across the plot: one request
    // would float in the middle and move when another request arrived.
    let slot_width = (label_width + 2).saturating_mul(zoom.max(1)).min(width);
    let visible = (index + 1).min(usize::from(width / slot_width));
    (index + 1 - visible, visible, slot_width)
}

fn comparable(a: &domain::RequestUsage, b: &domain::RequestUsage) -> bool {
    a.provider == b.provider && a.model == b.model
}

/// Keep the Overview bars and the recent prompt median on the same horizon.
const RECENT_REQUESTS: usize = 8;
/// A label and its value, plus a gap before the bar labels.
const TOTALS_MIN_WIDTH: u16 = 21;
const TOTALS_GAP: u16 = 3;
pub(crate) const UNIFIED_MIN_WIDTH: u16 = 76;

fn size_summary(
    history: &History,
    index: usize,
    width: u16,
    shown: Option<usize>,
) -> Line<'static> {
    let current = &history.entries[index].usage;
    let mut sizes: Vec<_> = history
        .entries
        .iter()
        .take(index + 1)
        .rev()
        .take_while(|entry| comparable(current, &entry.usage))
        .filter(|entry| !pending_size(&entry.usage))
        .take(RECENT_REQUESTS)
        .map(|entry| entry.usage.prompt)
        .collect();
    sizes.sort_unstable();
    // One request has no typical size; the bar labels carry each size.
    if sizes.len() < 2 {
        return Line::default();
    }
    let middle = sizes.len() / 2;
    let sum = u128::from(sizes[middle]) + u128::from(sizes[(sizes.len() - 1) / 2]);
    // Token counts are whole numbers; round an even-sized median half up.
    let median = exact(sum.div_ceil(2) as u64);
    let mut line = Line::from(Span::styled(
        format!("median {median} tokens"),
        Style::default().fg(MUTED),
    ));
    if shown != Some(sizes.len()) {
        append_detail(&mut line, format!("recent {}", sizes.len()), MUTED, width);
    }
    line
}

/// A prompt more than this many times the median of the prompts shown does
/// not set the scale: it is drawn full height with a break mark, so one
/// huge prompt does not flatten every other bar until it scrolls out.
const OUTLIER_FACTOR: u64 = 3;

/// The most such prompts cut at the top: two, or a quarter of those shown.
/// More are no outliers but a conversation of large prompts beside one of
/// small ones, and set the scale themselves rather than stand cut.
fn outliers_cut(shown: usize) -> usize {
    (shown / 4).max(2)
}

/// The largest prompt the scale covers: every prompt shown up to three
/// times their median, while the prompts above that are few; those are
/// outliers, cut at the top. Prompts whose size is not known yet (zero) are
/// not counted.
pub(crate) fn scale_peak(prompts: impl Iterator<Item = u64>) -> u64 {
    let mut sizes: Vec<u64> = prompts.filter(|prompt| *prompt > 0).collect();
    if sizes.is_empty() {
        return 0;
    }
    sizes.sort_unstable();
    let middle = sizes.len() / 2;
    let sum = u128::from(sizes[middle]) + u128::from(sizes[(sizes.len() - 1) / 2]);
    let median = u64::try_from(sum.div_ceil(2)).unwrap_or(u64::MAX);
    let limit = median.saturating_mul(OUTLIER_FACTOR);
    let above = sizes.iter().filter(|size| **size > limit).count();
    if above > outliers_cut(sizes.len()) {
        return sizes.last().copied().unwrap_or(0);
    }
    sizes
        .into_iter()
        .rev()
        .find(|size| *size <= limit)
        .unwrap_or(0)
}

/// The inside width from which the change against the previous request and
/// the output (or prefill progress) share one row, leaving the plot a row
/// more. Decided by the width alone, so the bars never move as a request
/// goes from its prompt to its answer.
const ONE_ROW_DETAILS_WIDTH: u16 = 96;

/// Columns the output or prefill progress keeps on that shared row: room
/// for `prefill`, a short bar, the percentage and the time left.
const SHARED_ROW_OUTPUT: u16 = 30;

/// Plot rows the bars keep before a row of generated tokens goes under them.
const OUTPUT_ROW_MIN_PLOT: u16 = 4;

/// Plot rows the bars keep before a row of generation speeds does: fewer,
/// so the Overview's panel shows each prompt's speed without being expanded.
const SPEED_ROW_MIN_PLOT: u16 = 2;

/// The names of the rows under the bars, at the plot's left edge: each
/// prompt's size, the speed its answer was written at, the tokens it wrote.
const ROW_LABELS: [&str; 3] = ["prompt", "tok/s", "out"];

/// Columns those names take, with the space after the longest.
const ROW_LABEL_GUTTER: u16 = 7;

/// Bars a plot must have room for before it keeps that gutter clear of
/// them; a narrower plot gives every column to its bars.
const LABELLED_MIN_SLOTS: u16 = 5;

/// The speed a bar's request generated at, so prompts can be compared by
/// what they cost: the fullest wording that leaves a gap to the next bar.
/// Where the row is named `tok/s` at the plot's edge (`labelled`), the
/// number alone.
fn speed_label(entry: &Entry, width: u16, labelled: bool) -> String {
    let Some(speed) = entry.output_speed.filter(|speed| speed.tps > 0.0) else {
        return String::new();
    };
    let room = usize::from(width.saturating_sub(1));
    let wordings = if labelled {
        vec![format!("{:.1}", speed.tps), format!("{:.0}", speed.tps)]
    } else {
        vec![
            format!("{:.1} tok/s", speed.tps),
            format!("{:.1}/s", speed.tps),
            format!("{:.0}/s", speed.tps),
        ]
    };
    wordings
        .into_iter()
        .find(|label| label.chars().count() <= room)
        .unwrap_or_default()
}

/// The tokens a bar's request has generated, so the size above needs no subtraction.
fn output_label(usage: &domain::RequestUsage, width: u16) -> String {
    let Some(output) = usage.output.filter(|output| *output > 0) else {
        return String::new();
    };
    let text = compact_tokens(output);
    if text.chars().count() <= usize::from(width) {
        text
    } else {
        String::new()
    }
}

fn is_live(entry: &Entry, sample: &Sample) -> bool {
    // Live means listed in the current, fresh sample: decided when the
    // sample was taken, not against the clock while it is drawn.
    sample.llm_fresh()
        && !entry.usage.completed
        && sample
            .llm_requests
            .iter()
            .any(|request| same_request(&entry.usage, request))
}

fn append_detail(line: &mut Line<'static>, text: String, color: Color, width: u16) {
    if text.is_empty() {
        return;
    }
    // The first detail on a line needs no separator before it.
    let separator = if line.width() == 0 { "" } else { " · " };
    let span = Span::styled(format!("{separator}{text}"), Style::default().fg(color));
    if line.width() + span.width() <= usize::from(width) {
        line.spans.push(span);
    }
}

/// The generation chart already shows the live aggregate rate. Repeat a live
/// request's speed only when it differs, as with concurrent requests.
fn repeats_generation_rate(entry: &Entry, sample: &Sample) -> bool {
    sample.llm_generation_tps_live
        && entry
            .output_speed
            .zip(sample.llm_generation_tps)
            .is_some_and(|(speed, rate)| (speed.tps - rate).abs() < 0.05)
}

/// Seconds until a prefilling request's prompt is read, at the live prefill
/// rate. A prefill reads only what the prefix cache does not hold, so the
/// time is over the new tokens. `None` without a live rate.
fn prefill_left(usage: &domain::RequestUsage, sample: &Sample) -> Option<f64> {
    let roster = sample.request_roster();
    if !roster.sole_reader(sample.llm_active_requests) {
        return None;
    }
    let done = usage.prefilled.filter(|done| *done < usage.prompt)?;
    let cached = usage.cached.unwrap_or(0).min(done);
    let (done, prompt) = (done - cached, (usage.prompt - cached).max(1));
    sample
        .llm_prefill_tps_live
        .then_some(sample.llm_prefill_tps)
        .flatten()
        .filter(|rate| *rate > 0.0)
        .map(|rate| (prompt - done) as f64 / rate)
}

/// What is in the prompt phase now, for a chart with nothing of its own in
/// its window meanwhile: saying "no prompts read" or "no samples" beside a
/// prompt that has been read for minutes contradicts the screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PromptPhase {
    /// Requests in the prompt phase, the runtime's queue aside.
    pub(crate) prompts: usize,
    /// Whether any of them is being read; the others wait for the model.
    pub(crate) reading: bool,
    /// Requests writing an answer now.
    pub(crate) answering: usize,
    /// The one prompt's size, where there is one and the runtime said it.
    pub(crate) size: Option<u64>,
    /// Seconds until that prompt is read, at the live prefill rate.
    pub(crate) left: Option<f64>,
}

/// The prompt phase of `sample`, with `history` telling a prompt that is
/// read from one that waits; `None` while no request is in it.
pub(crate) fn prompt_phase(history: &History, sample: &Sample) -> Option<PromptPhase> {
    if !sample.llm_fresh() {
        return None;
    }
    let running = || {
        sample
            .llm_requests
            .iter()
            .filter(|request| !request.completed && !request.queued)
    };
    let prompts: Vec<&domain::RequestUsage> = running()
        .filter(|request| request.prefilled.is_some())
        .collect();
    if prompts.is_empty() {
        return None;
    }
    let waiting = |request: &domain::RequestUsage| {
        history
            .entry_for(request)
            .is_some_and(|entry| entry.waiting())
    };
    let reading = prompts.iter().any(|request| !waiting(request));
    let one = (prompts.len() == 1).then(|| prompts[0]);
    Some(PromptPhase {
        prompts: prompts.len(),
        reading,
        answering: running()
            .filter(|request| request.prefilled.is_none() && request.output.is_some())
            .count(),
        size: one.map(|request| request.prompt).filter(|size| *size > 0),
        left: one
            .filter(|_| reading)
            .and_then(|request| prefill_left(request, sample)),
    })
}

/// The fullest of `wordings` that fits `width` columns; the last one
/// regardless, so a panel is never left blank.
fn fitting(wordings: Vec<String>, width: u16) -> String {
    let last = wordings.last().cloned().unwrap_or_default();
    wordings
        .into_iter()
        .find(|text| Line::from(text.as_str()).width() <= usize::from(width))
        .unwrap_or(last)
}

impl PromptPhase {
    /// `a 261.9k prompt is being read`, `3 prompts are waiting to be read`.
    fn what(&self, sized: bool) -> String {
        let state = match (self.prompts, self.reading) {
            (1, true) => "is being read",
            (1, false) => "is waiting to be read",
            (_, true) => "are being read",
            (_, false) => "are waiting to be read",
        };
        match (self.prompts, self.size.filter(|_| sized)) {
            (1, Some(size)) => format!("a {} prompt {state}", compact_tokens(size)),
            (1, None) => format!("a prompt {state}"),
            (prompts, _) => format!("{prompts} prompts {state}"),
        }
    }

    /// The same in fewer words: `reading a 261.9k prompt`, `2 prompts wait`.
    fn brief(&self) -> String {
        let prompts = match (self.prompts, self.size) {
            (1, Some(size)) => format!("a {} prompt", compact_tokens(size)),
            (1, None) => "a prompt".to_owned(),
            (prompts, _) => format!("{prompts} prompts"),
        };
        match (self.reading, self.prompts) {
            (true, _) => format!("reading {prompts}"),
            (false, 1) => format!("{prompts} waits"),
            (false, _) => format!("{prompts} wait"),
        }
    }

    /// For the KV cache chart with no sample in its window: a hit rate is
    /// counted when a prompt has been read, and one is in hand.
    pub(crate) fn cache_words(&self, width: u16) -> String {
        let (counted, short) = if self.prompts == 1 {
            (
                "its cache hit is counted when it ends",
                "hit counted when it ends",
            )
        } else {
            (
                "their cache hits are counted when they end",
                "hits counted when they end",
            )
        };
        fitting(
            vec![
                format!("{} · {counted}", self.what(true)),
                format!("{} · {counted}", self.brief()),
                format!("{} · {short}", self.brief()),
                self.what(true),
                self.what(false),
                if self.reading {
                    "reading a prompt".into()
                } else {
                    "a prompt is waiting".into()
                },
            ],
            width,
        )
    }

    /// For the generation chart with no sample in its window: no answer is
    /// being written yet, and when the first token is due where the prefill
    /// says. `None` while an answer is being written, which the chart's own
    /// words cover.
    pub(crate) fn generation_words(&self, width: u16) -> Option<String> {
        if self.answering > 0 {
            return None;
        }
        let then = match self.left {
            Some(left) if left < 1.0 => "first token in a moment".to_owned(),
            Some(left) => format!("first token in about {}", time_left_label(left)),
            None => self.what(false),
        };
        Some(fitting(
            vec![
                format!("no answer yet · {then}"),
                then,
                "no answer yet".into(),
            ],
            width,
        ))
    }

    /// For the prefill chart with no sample in its window: the runtime
    /// gives no speed for the prompt in hand.
    pub(crate) fn prefill_words(&self, width: u16) -> String {
        // A prompt that waits has no speed to report: saying it waits is all.
        let full = match (self.reading, self.prompts) {
            (true, 1) => format!("{} · the runtime reports no speed for it", self.what(true)),
            (true, _) => format!(
                "{} · the runtime reports no speed for them",
                self.what(true)
            ),
            (false, _) => self.what(true),
        };
        fitting(
            vec![
                full,
                self.what(true),
                self.what(false),
                if self.reading {
                    "reading a prompt".into()
                } else {
                    "a prompt is waiting".into()
                },
            ],
            width,
        )
    }
}

/// A live request still prefilling: exact progress beside its column,
/// with the time left at the current prefill rate. Other requests show their
/// output instead.
fn progress_or_output(
    entry: &Entry,
    live: bool,
    sample: &Sample,
    width: u16,
    rates: Option<&[(String, u64)]>,
    output_listed: bool,
) -> Line<'static> {
    let usage = &entry.usage;
    if pending_size(usage) {
        return Line::default();
    }
    let Some(done) = usage
        .prefilled
        .filter(|done| live && !usage.queued && *done < usage.prompt)
    else {
        return output_summary(entry, live, sample, width, output_listed);
    };
    // A prefill reads only what the prefix cache does not hold: progress and
    // time left are over the new tokens, or a 67.8k cached prefix would read
    // 98% before any work is done.
    let cached = usage.cached.unwrap_or(0).min(done);
    let (done, prompt) = (done - cached, (usage.prompt - cached).max(1));
    // The roster gives the percentage. The prompt column shows the unread part.
    if let Some(rates) = rates {
        let remaining = prompt - done;
        let mut line = Line::from(Span::styled(
            format!("{} remaining", exact(remaining)),
            Style::default().fg(CYAN),
        ));
        let rate = rates
            .iter()
            .find(|(id, _)| *id == usage.id)
            .map(|(_, v)| *v as f64 / 10.0);
        if let Some(tps) = rate {
            let prefix = if sample.llm_provider == "Splash"
                && (!sample.llm_prefill_tps_live
                    || !sample
                        .request_roster()
                        .sole_reader(sample.llm_active_requests))
            {
                "≈"
            } else {
                ""
            };
            append_detail(&mut line, format!("{prefix}{tps:.1} tok/s"), BLUE, width);
        }
        let eta = match rate {
            Some(tps) => (tps > 0.0).then_some(remaining as f64 / tps),
            None => prefill_left(usage, sample),
        };
        if let Some(seconds) = eta {
            append_detail(
                &mut line,
                format!("ETA {}", time_left_label(seconds)),
                CYAN,
                width,
            );
        }
        return line;
    }
    let percent = progress_percent(done, prompt);
    let left = prefill_left(usage, sample).map(time_left_label);
    let left = left
        .map(|left| format!(" · {left} left"))
        .unwrap_or_default();
    let counts = format!(" · {} / {}", exact(done), exact(prompt));
    let text = [
        format!("prefill {percent}%{counts}{left}"),
        format!("prefill {percent}%{left}"),
        format!("prefill {percent}%"),
    ]
    .into_iter()
    .find(|v| v.chars().count() <= usize::from(width))
    .unwrap_or_else(|| format!("{percent}%"));
    Line::styled(text, Style::default().fg(CYAN))
}

fn output_summary(
    entry: &Entry,
    live: bool,
    sample: &Sample,
    width: u16,
    output_listed: bool,
) -> Line<'static> {
    let live_duplicate = live && repeats_generation_rate(entry, sample);
    let speed = entry.output_speed.map(|speed| {
        let state = if speed.completed {
            "avg"
        } else if live && entry.usage.output_tps == Some(speed.tps) {
            "live"
        } else {
            "last"
        };
        (format!("{state} {:.1} tok/s", speed.tps), state)
    });
    let speed_label = speed
        .as_ref()
        .map(|(label, _)| label.as_str())
        .unwrap_or("speed —");
    let mut count = entry.usage.output.map(exact).unwrap_or_else(|| "—".into());
    if format!("out {count} · {speed_label}").chars().count() > usize::from(width) {
        count = entry
            .usage
            .output
            .map(compact_tokens)
            .unwrap_or_else(|| "—".into());
    }
    let listed = live && output_listed;
    let mut line = Line::from(Span::styled(
        // The live row abbreviates thousands. Keep the exact count here.
        if listed && entry.usage.output.is_some_and(|n| n < 1_000) {
            if entry.timing.decode > 0.0 {
                format!(
                    "answer {}",
                    crate::formatting::phase_seconds(entry.timing.decode)
                )
            } else {
                "answer started".to_owned()
            }
        } else {
            format!("out {count}")
        },
        Style::default().fg(CYAN),
    ));
    // While output is moving, its speed wins the available space. Once
    // finished, the cutoff and thinking share lead the final average.
    let notes = |line: &mut Line<'static>| {
        for note in entry.usage.output_notes() {
            append_detail(line, note, CYAN, width);
        }
    };
    if !live {
        notes(&mut line);
    }
    if !(listed || live_duplicate && speed.as_ref().is_some_and(|(_, state)| *state == "live")) {
        append_detail(
            &mut line,
            speed_label.into(),
            if speed.is_some() { CYAN } else { MUTED },
            width,
        );
    }
    if live {
        notes(&mut line);
    }
    if !listed && speed.is_some_and(|(_, state)| state == "last") {
        append_detail(
            &mut line,
            telemetry_age(entry.output_speed.map(|speed| speed.observed_at)),
            MUTED,
            width,
        );
    }
    append_detail(
        &mut line,
        crate::omlx::draft_note(sample, &entry.usage, live),
        MUTED,
        width,
    );
    if let Some(timing) = reported_timing(sample, &entry.usage) {
        if let Some(ms) = timing.load_ms.filter(|ms| *ms >= SHOWN_LOAD_MS) {
            append_detail(
                &mut line,
                format!("model load {}", load_label(ms)),
                CYAN,
                width,
            );
        }
        let usage = &entry.usage;
        let computed = usage.prompt.saturating_sub(usage.cached.unwrap_or(0));
        if let Some(speed) = timing
            .prefill_tps
            .filter(|_| computed >= TIMED_PROMPT_TOKENS)
        {
            append_detail(&mut line, format!("prefill {speed:.0} tok/s"), CYAN, width);
        }
    }
    line
}

/// A prompt computed in less than one batch of this many tokens (llama.cpp's
/// and Ollama's default) is timed mostly by fixed costs: its speed says
/// nothing about prefill.
const TIMED_PROMPT_TOKENS: u64 = 512;

/// A model load under a second is a runtime handing over a model it already
/// holds: Ollama reports one with every request.
const SHOWN_LOAD_MS: u64 = 1000;

/// What the runtime reported of a finished request's timing, if anything.
fn reported_timing<'a>(
    sample: &'a Sample,
    usage: &domain::RequestUsage,
) -> Option<&'a domain::RequestTiming> {
    sample
        .llm_request_timings
        .iter()
        .rev()
        .find(|timing| timing.belongs_to(usage))
}

/// A prompt whose cached share was never seen: mlxtop started after its
/// prefill, or the runtime does not say.
fn cache_unknown(usage: &domain::RequestUsage) -> bool {
    !usage.queued && usage.prompt > 0 && usage.cached.filter(|n| *n <= usage.prompt).is_none()
}

/// Keep the key in sync with the visible prompt bars in both layouts.
/// A live prompt may still lack a cache measurement.
fn prompt_legend(
    title: &mut Line<'static>,
    budget: usize,
    history: &History,
    sample: &Sample,
    window: Option<(usize, usize, u16)>,
) {
    let Some((start, visible, _)) = window else {
        return;
    };
    let mut reading = false;
    let (mut cached, mut computed, mut live, mut unknown, mut queued) =
        (false, false, false, false, false);
    for entry in history.entries.iter().skip(start).take(visible) {
        let usage = &entry.usage;
        if usage.prompt == 0 {
            continue;
        }
        if usage.queued {
            queued = true;
            continue;
        }
        let share = usage.cached.filter(|n| *n <= usage.prompt);
        cached |= share.is_some_and(|n| n > 0);
        if share == Some(usage.prompt) {
            continue;
        }
        if is_live(entry, sample) {
            live = true;
            reading |= usage.prefilled.is_some_and(|n| n < usage.prompt);
        } else if share.is_none() {
            unknown = true;
        } else {
            computed = true;
        }
    }
    let mut legend = Vec::new();
    for (shown, mark, label, color) in [
        (cached, "▪", "cached", GREEN),
        (computed, "▪", "computed", BLUE),
        (live, "▪", "live", CYAN),
        (reading, "░", "unread", DIM),
        (unknown, "▪", "unknown", MUTED),
        (queued, "▒", "queued", MUTED),
    ] {
        if shown {
            legend.push(Span::styled(
                format!("  {mark} "),
                Style::default().fg(color),
            ));
            legend.push(Span::styled(label, Style::default().fg(MUTED)));
        }
    }
    if title.width() + legend.iter().map(Span::width).sum::<usize>() <= budget {
        title.spans.extend(legend);
    }
}

fn load_label(ms: u64) -> String {
    let seconds = ms as f64 / 1000.0;
    if seconds < 10.0 {
        format!("{seconds:.1}s")
    } else {
        duration_label(seconds)
    }
}

fn prompt_color(usage: &domain::RequestUsage, live: bool) -> Color {
    if live {
        CYAN
    } else if cache_unknown(usage) {
        MUTED
    } else {
        BLUE
    }
}

fn draw_bar(frame: &mut Frame, area: Rect, usage: &domain::RequestUsage, live: bool, ceiling: u64) {
    let color = prompt_color(usage, live);
    let queued = usage.queued;
    if area.is_empty() {
        return;
    }
    // Cache metadata must not change a bar's height. Only a full cell can
    // contain two segment colors without painting above the measured value.
    let total = (u128::from(usage.prompt.min(ceiling)) * u128::from(area.height) * 8)
        .div_ceil(u128::from(ceiling.max(1))) as u64;
    // Scale both boundaries inside the visible column. An above-scale
    // prompt keeps its progress even when the plot caps its total height.
    let progress = usage
        .prefilled
        .filter(|n| live && !queued && *n < usage.prompt);
    let units =
        |n: u64| (u128::from(n) * u128::from(total) / u128::from(usage.prompt.max(1))) as u64;
    let read = progress.map_or(total, units);
    let cached = usage
        .cached
        .filter(|n| *n <= usage.prompt)
        .map(units)
        .unwrap_or(0)
        .min(read);
    let blocks = [" ", "▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"];
    if total == 0 {
        for x in area.left()..area.right() {
            frame.buffer_mut()[(x, area.bottom() - 1)]
                .set_symbol("·")
                .set_fg(DIM);
        }
        return;
    }
    for row in 0..area.height {
        let part = total.saturating_sub(u64::from(row) * 8).min(8) as usize;
        if part == 0 {
            continue;
        }
        let cached_part = cached.saturating_sub(u64::from(row) * 8).min(8) as usize;
        // Full cells are filled backgrounds: terminals leave a gap between
        // rows of block glyphs. A queued request is hatched: not running yet.
        let read_part = read.saturating_sub(u64::from(row) * 8).min(8) as usize;
        let (glyph, fg, bg) = if queued {
            (if part == 8 { "▒" } else { blocks[part] }, color, PANEL)
        } else if read_part == 0 {
            (if part == 8 { "░" } else { blocks[part] }, DIM, PANEL)
        } else if read_part < part {
            // A cell has two colours. Prioritize the moving boundary
            // over a cache split that falls inside the same cell.
            let fill = if cached_part == read_part {
                GREEN
            } else {
                CYAN
            };
            (blocks[read_part], fill, EDGE)
        } else if cached_part == part && part == 8 {
            (" ", GREEN, GREEN)
        } else if cached_part == part {
            (blocks[part], GREEN, PANEL)
        } else if cached_part > 0 && part == 8 {
            (blocks[cached_part], GREEN, color)
        } else if part == 8 {
            (" ", color, color)
        } else {
            // A partial cell has an empty area too: keep its measured height
            // and leave a mixed cell unsplit, so equal cache ratios never flip
            // color with rounding. The readout retains exact reuse.
            (blocks[part], color, PANEL)
        };
        for x in area.left()..area.right() {
            let cell = &mut frame.buffer_mut()[(x, area.bottom() - 1 - row)];
            if part < 8 && read_part > 0 && read_part < part {
                // The top cell also has empty space above the prompt.
                // Share its width at the boundary to preserve its height.
                let across = usize::from(x - area.left()) * part;
                let fill = if across < cached_part * usize::from(area.width) {
                    GREEN
                } else if across < read_part * usize::from(area.width) {
                    CYAN
                } else {
                    DIM
                };
                cell.set_symbol(blocks[part]).set_fg(fill).set_bg(PANEL);
            } else {
                cell.set_symbol(glyph).set_fg(fg).set_bg(bg);
            }
        }
    }
    // Above the scale: the bar is cut at the top of the plot, and says so
    // with one arrow cut out of its top cell, in its middle column (in the
    // bar's colour where that cell is not filled, as on a queued request's
    // hatching).
    if usage.prompt > ceiling {
        let cell = &mut frame.buffer_mut()[(area.x + area.width / 2, area.y)];
        let arrow = if cell.bg == PANEL || cell.bg == EDGE {
            color
        } else {
            PANEL
        };
        cell.set_symbol("↑").set_fg(arrow);
    }
}

/// Totals for exactly the bars on screen. A partial count would understate
/// the work, so a missing observation leaves that total unknown.
fn draw_request_totals(frame: &mut Frame, area: Rect, shown: &[(usize, &Entry)]) {
    let prompt = shown.iter().try_fold(0u64, |sum, (_, entry)| {
        let size = (!pending_size(&entry.usage)).then_some(entry.usage.prompt)?;
        sum.checked_add(size)
    });
    let cached = shown.iter().try_fold(0u64, |sum, (_, entry)| {
        let usage = &entry.usage;
        sum.checked_add(usage.cached.filter(|n| *n <= usage.prompt)?)
    });
    let output = shown
        .iter()
        .try_fold(0u64, |sum, (_, entry)| sum.checked_add(entry.usage.output?));
    let computed = prompt.zip(cached).map(|(p, c)| p - c);
    let share = prompt
        .zip(cached)
        .filter(|(p, _)| *p > 0)
        .map(|(p, c)| format!("{:.0}%", 100.0 * c as f64 / p as f64));
    let speeds: Vec<_> = shown
        .iter()
        .filter_map(|(_, entry)| entry.output_speed.map(|speed| speed.tps))
        .filter(|speed| speed.is_finite() && *speed > 0.0)
        .collect();
    let median = crate::conversations::median(&speeds).map(|value| format!("{value:.1}"));
    let mut lines = vec![Line::from(Span::styled(
        format!("{} requests shown", shown.len()),
        Style::default().fg(MUTED),
    ))];
    for (label, value, color) in [
        ("prompt tokens", prompt.map(compact_tokens), Color::White),
        ("cached", share, GREEN),
        ("output tokens", output.map(compact_tokens), Color::White),
        ("median tok/s", median, CYAN),
        ("computed", computed.map(compact_tokens), BLUE),
    ] {
        let Some(value) = value.filter(|s| label.len() + 1 + s.len() <= usize::from(area.width))
        else {
            continue;
        };
        let pad = usize::from(area.width) - value.chars().count();
        lines.push(Line::from(vec![
            Span::styled(format!("{label:<pad$}"), Style::default().fg(MUTED)),
            Span::styled(value, Style::default().fg(color)),
        ]));
    }
    frame.render_widget(Paragraph::new(lines), area);
}

/// A model inventory cannot reveal requests made through other clients.
fn request_hint(s: &Sample) -> Option<String> {
    if s.llm_status == "proxy idle · API unavailable" {
        return Some("Proxy listening · check engine API with d".into());
    }
    if !s.llm_fresh() || s.llm_active_requests.is_some() || s.llm_waiting_requests.is_some() {
        return None;
    }
    let provider = crate::provider_registry::find_by_name(&s.llm_provider)?;
    provider.proxy_eligible.then(|| {
        format!(
            "mlxtop proxy {} · route client through proxy",
            provider.choice
        )
    })
}

/// A manually reduced three-row card still follows the selected request.
fn draw_request_strip(
    frame: &mut Frame,
    area: Rect,
    history: &History,
    operator: &crate::operator_history::History,
    sample: &Sample,
    scroll: usize,
    zoom: u16,
) {
    let mut title = Line::from(heading_span("requests & queue"));
    let status = crate::operator_charts::live_status_summary(
        operator,
        sample,
        usize::from(area.width.saturating_sub(28)),
    );
    let room = area.width.saturating_sub(status.width() as u16 + 7);
    let index = history.len().saturating_sub(scroll.saturating_add(1));
    let selected = history.entries.get(index);
    let current = selected.filter(|entry| is_live(entry, sample));
    let count = operator.stretches.len();
    if let Some(entry) = current {
        append_detail(&mut title, history.entry_name(entry), CYAN, room);
    } else if count > 0 {
        append_detail(&mut title, format!("{count} in 10m"), MUTED, room);
        let waited = operator
            .stretches
            .iter()
            .filter(|s| s.waiting >= 1.0)
            .count();
        if waited > 0 {
            append_detail(&mut title, format!("{waited} waited"), MUTED, room);
        }
    }
    let inner = crate::theme::draw_bordered_panel(frame, area, title, Some(status), None);
    let width = inner.width.saturating_sub(2);
    let mut line = Line::default();
    if let Some(entry) = current {
        if entry.waiting() || pending_size(&entry.usage) {
            let label = if entry.usage.queued {
                "queued"
            } else if entry.stalled() {
                "waiting for first token"
            } else {
                "waiting for prompt size"
            };
            append_detail(&mut line, label.into(), crate::theme::YELLOW, width);
            if !pending_size(&entry.usage) {
                append_detail(
                    &mut line,
                    format!("{} prompt", exact(entry.usage.prompt)),
                    Color::White,
                    width,
                );
            }
        } else {
            if entry.usage.prefilled.is_none() {
                append_detail(
                    &mut line,
                    format!("{} prompt", exact(entry.usage.prompt)),
                    Color::White,
                    width,
                );
                line.spans
                    .push(Span::styled(" · ", Style::default().fg(DIM)));
            }
            let room = width.saturating_sub(line.width() as u16);
            line.spans
                .extend(progress_or_output(entry, true, sample, room, None, false).spans);
        }
    } else if let Some(entry) = selected {
        let usage = &entry.usage;
        let state = if scroll > 0 {
            "Selected"
        } else if usage.completed {
            "Last"
        } else {
            "Last seen"
        };
        append_detail(
            &mut line,
            format!("{state} {}", history.entry_name(entry)),
            BLUE,
            width,
        );
        if (usage.provider != sample.llm_provider || usage.model != sample.llm_model)
            && (!usage.provider.is_empty() || !usage.model.is_empty())
        {
            let source = format!("{} {}", usage.provider, usage.model);
            append_detail(&mut line, compact_label(source.trim(), 24), MUTED, width);
        }
        if !pending_size(usage) {
            append_detail(
                &mut line,
                format!("{} prompt", exact(usage.prompt)),
                Color::White,
                width,
            );
        }
        if let Some(out) = usage.output {
            if out > 0 {
                append_detail(
                    &mut line,
                    format!("{} out", exact(out)),
                    Color::White,
                    width,
                );
            } else if usage.completed {
                append_detail(&mut line, "no output".into(), MUTED, width);
            }
        }
        for note in usage.output_notes() {
            append_detail(&mut line, note, CYAN, width);
        }
        if let Some(cached) = usage
            .cached
            .filter(|n| usage.prompt > 0 && *n <= usage.prompt)
        {
            append_detail(
                &mut line,
                format!("{:.0}% cached", cached as f64 * 100.0 / usage.prompt as f64),
                sample
                    .chart_thresholds
                    .request_cache_tone(usage.prompt, cached, history.opens_conversation(usage))
                    .color(),
                width,
            );
        }
        if let Some(speed) = entry
            .output_speed
            .filter(|s| s.tps > 0.0 && usage.output != Some(0))
        {
            let kind = if speed.completed { "avg" } else { "last" };
            append_detail(
                &mut line,
                format!("{kind} {:.1} tok/s", speed.tps),
                CYAN,
                width,
            );
        }
        append_detail(
            &mut line,
            telemetry_age(Some(entry.last_seen)),
            MUTED,
            width,
        );

        // Keep the direction of recent prompt growth without gratuitous
        // axes. Never mix different runtimes or draw a missing size as zero.
        let sizes: Vec<_> = history
            .entries
            .iter()
            .take(index + 1)
            .rev()
            .take(RECENT_REQUESTS.div_ceil(usize::from(zoom.max(1))))
            .take_while(|e| comparable(usage, &e.usage) && !pending_size(&e.usage))
            .map(|e| e.usage.prompt)
            .collect();
        if let Some(&peak) = sizes.iter().max().filter(|n| sizes.len() > 1 && **n > 0) {
            let bars: String = sizes
                .iter()
                .rev()
                .map(|n| {
                    let percent = (100 * u128::from(*n) / u128::from(peak)) as u64;
                    crate::chart_render::bar_cells(percent, 1)
                        .first()
                        .copied()
                        .unwrap_or('▁')
                })
                .collect();
            let mut trend = Line::from(vec![
                Span::styled("prompts ", Style::default().fg(MUTED)),
                Span::styled(bars, Style::default().fg(BLUE)),
            ]);
            let room = width.saturating_sub(line.width() as u16 + 3);
            let median = size_summary(history, index, room, Some(sizes.len()));
            append_detail(&mut trend, median.to_string(), MUTED, room);
            if trend.width() <= usize::from(room) {
                frame.render_widget(
                    Paragraph::new(trend).alignment(Alignment::Right),
                    Rect::new(inner.right() - room - 1, inner.y, room, 1),
                );
            }
        }
    } else {
        let label = if sample.llm_active_requests.unwrap_or(0) > 0
            || sample.llm_waiting_requests.unwrap_or(0) > 0
        {
            "Aggregate counts only"
        } else {
            "No requests yet"
        };
        append_detail(
            &mut line,
            request_hint(sample).unwrap_or_else(|| label.into()),
            MUTED,
            width,
        );
    }
    frame.render_widget(
        Paragraph::new(line),
        Rect::new(inner.x + 1, inner.y, width, 1),
    );
}

/// Unified Row 2 `requests` card: live in-flight requests + queue depth on the
/// left, recent prompt load bars (cached vs computed + tok/s) on the right —
/// one card telling the full request story without cross-chart letter matching.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_unified(
    frame: &mut Frame,
    area: Rect,
    history: &History,
    operator_history: &crate::operator_history::History,
    sample: &Sample,
    scroll: usize,
    zoom: u16,
    live_share: Option<f64>,
    expanded: bool,
    queue_window: Option<usize>,
) -> Option<[Rect; 2]> {
    use crate::overview_layout::{apportion, REQUEST_MINS};
    if area.height == 3 && !expanded && area.width >= UNIFIED_MIN_WIDTH {
        draw_request_strip(frame, area, history, operator_history, sample, scroll, zoom);
        return None;
    }
    let inner_w = area.width.saturating_sub(2);
    // Exclude the divider and its padding from both pane shares.
    let available = inner_w.saturating_sub(2);
    let share = live_share.unwrap_or(crate::overview_layout::DEFAULT_REQUEST_SHARE);
    let [left_w, right_w] = apportion(available, [share, 1.0 - share], REQUEST_MINS);
    let selected = history
        .len()
        .checked_sub(1)
        .map(|last| last - scroll.min(last));
    let window = selected.map(|index| {
        let whole = history_window(history, index, right_w.max(1), zoom);
        if right_w >= ROW_LABEL_GUTTER + LABELLED_MIN_SLOTS * whole.2 {
            history_window(history, index, right_w - ROW_LABEL_GUTTER, zoom)
        } else {
            whole
        }
    });
    // Cap the Overview before calculating the scale and legend so an older
    // request cannot flatten the visible bars. Enter restores the full window.
    let compact_history = !expanded && zoom == 1;
    let window = window.map(|(start, count, slot)| {
        let visible = if compact_history {
            count.min(RECENT_REQUESTS)
        } else {
            count
        };
        (start + count - visible, visible, slot)
    });
    let summarize = compact_history
        && area.height >= 8
        && window.is_some_and(|(_, count, slot)| {
            count >= 2
                && right_w >= ROW_LABEL_GUTTER + count as u16 * slot + TOTALS_MIN_WIDTH + TOTALS_GAP
        });
    let shown_prompts = || {
        window.into_iter().flat_map(|(start, visible, _)| {
            history
                .entries
                .iter()
                .skip(start)
                .take(visible)
                .map(|entry| entry.usage.prompt)
        })
    };
    let ceiling = chart_scale::ceiling(scale_peak(shown_prompts()), 1);
    let above_scale = shown_prompts().any(|prompt| prompt > ceiling);
    let live = selected.is_some_and(|i| is_live(&history.entries[i], sample));
    let cached = selected.and_then(|i| {
        let usage = &history.entries[i].usage;
        usage
            .cached
            .filter(|n| !pending_size(usage) && *n <= usage.prompt)
    });
    let status_right = crate::operator_charts::live_status_summary(
        operator_history,
        sample,
        usize::from(inner_w).saturating_sub(38),
    );
    let title_budget = usize::from(inner_w).saturating_sub(status_right.width() + 4);
    let mut title = Line::from(vec![
        heading_span("requests"),
        Span::styled(
            if selected.is_some() {
                format!("  0–{} tokens", exact(ceiling))
            } else {
                String::new()
            },
            Style::default().fg(MUTED),
        ),
    ]);
    if selected.is_some() {
        let note = "· ↑ above scale";
        if above_scale && title.width() + 1 + Line::from(note).width() <= title_budget {
            title
                .spans
                .push(Span::styled(format!(" {note}"), Style::default().fg(MUTED)));
        }
        prompt_legend(&mut title, title_budget, history, sample, window);
    }
    let mut footer = selected
        .map(|index| {
            size_summary(
                history,
                index,
                inner_w,
                window.filter(|_| summarize).map(|(_, count, _)| count),
            )
        })
        .unwrap_or_default();
    for note in crate::operator_charts::extra_footer_notes(operator_history) {
        if footer.spans.is_empty() {
            if note.chars().count() + 2 <= usize::from(inner_w) {
                footer
                    .spans
                    .push(Span::styled(note, Style::default().fg(MUTED)));
            }
        } else {
            append_detail(&mut footer, note, MUTED, inner_w);
        }
    }
    let footer_opt = (!footer.spans.is_empty()).then_some(footer);
    let inner = draw_canvas_panel(frame, area, title, Some(status_right), footer_opt);
    if inner.is_empty() {
        return None;
    }
    let left = Rect::new(inner.x, inner.y, left_w, inner.height);
    let selected_name = selected.map(|index| history.entry_name(&history.entries[index]));
    let (spare, output_listed) = crate::operator_charts::draw_live_and_queue_pane(
        frame,
        left,
        operator_history,
        history,
        sample,
        queue_window,
        selected_name.as_deref(),
    );
    // Quiet hairline divider separating LIVE/QUEUE from RECENT TURNS.
    let divider_x = inner.x + left_w;
    if divider_x < inner.right() {
        let buffer = frame.buffer_mut();
        for y in inner.y..inner.bottom() {
            buffer[(divider_x, y)].set_symbol("│").set_fg(EDGE);
        }
    }
    let right = Rect::new(divider_x + 2, inner.y, right_w, inner.height);
    draw_prompt_body(
        frame,
        right,
        history,
        sample,
        selected,
        window,
        ceiling,
        live,
        cached,
        zoom,
        summarize,
        true,
        output_listed,
        spare,
    );
    Some([left, right])
}

pub(super) fn draw(
    frame: &mut Frame,
    area: Rect,
    history: &History,
    sample: &Sample,
    scroll: usize,
    zoom: u16,
) {
    let selected = history
        .len()
        .checked_sub(1)
        .map(|last| last - scroll.min(last));
    let plot_width = area.width.saturating_sub(2);
    let window = selected.map(|index| {
        let whole = history_window(history, index, plot_width, zoom);
        // A plot wide enough for several bars keeps a gutter at its left for
        // the names of the rows under them; a narrow one keeps every bar,
        // and names the rows only while its bars leave the room.
        if plot_width >= ROW_LABEL_GUTTER + LABELLED_MIN_SLOTS * whole.2 {
            history_window(history, index, plot_width - ROW_LABEL_GUTTER, zoom)
        } else {
            whole
        }
    });
    // The scale covers the prompts shown up to three times their median: one
    // huge prompt is cut at the top instead of flattening the others.
    let shown_prompts = || {
        window.into_iter().flat_map(|(start, visible, _)| {
            history
                .entries
                .iter()
                .skip(start)
                .take(visible)
                .map(|entry| entry.usage.prompt)
        })
    };
    let ceiling = chart_scale::ceiling(scale_peak(shown_prompts()), 1);
    let above_scale = shown_prompts().any(|prompt| prompt > ceiling);
    let live = selected.is_some_and(|i| is_live(&history.entries[i], sample));
    let cached = selected.and_then(|i| {
        let usage = &history.entries[i].usage;
        usage
            .cached
            .filter(|n| !pending_size(usage) && *n <= usage.prompt)
    });
    let mut title = Line::from(vec![
        heading_span("prompt load"),
        Span::styled(
            if selected.is_some() {
                format!("  0–{} tokens", exact(ceiling))
            } else {
                String::new()
            },
            Style::default().fg(MUTED),
        ),
    ]);
    if selected.is_some() {
        // A prompt cut at the top of the plot: the range is not all of it.
        let note = "· ↑ above scale";
        if above_scale
            && title.width() + 1 + Line::from(note).width() + 3 <= usize::from(area.width)
        {
            title
                .spans
                .push(Span::styled(format!(" {note}"), Style::default().fg(MUTED)));
        }
        prompt_legend(
            &mut title,
            usize::from(area.width).saturating_sub(4),
            history,
            sample,
            window,
        );
    }
    let footer =
        selected.map(|index| size_summary(history, index, area.width.saturating_sub(2), None));
    let inner = draw_canvas_panel(frame, area, title, None, footer);
    if inner.is_empty() {
        return;
    }
    draw_prompt_body(
        frame,
        inner,
        history,
        sample,
        selected,
        window,
        ceiling,
        live,
        cached,
        zoom,
        false,
        false,
        false,
        Rect::default(),
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_prompt_body(
    frame: &mut Frame,
    inner: Rect,
    history: &History,
    sample: &Sample,
    selected: Option<usize>,
    window: Option<(usize, usize, u16)>,
    ceiling: u64,
    live: bool,
    cached: Option<u64>,
    zoom: u16,
    summarize: bool,
    unified: bool,
    output_listed: bool,
    spare: Rect,
) {
    let rates = unified.then(|| {
        history
            .prefill_requests
            .back()
            .map(Vec::as_slice)
            .unwrap_or_default()
    });
    let Some(index) = selected else {
        // Nothing to chart yet: one line says why, and the Overview gives
        // this panel no more rows than that line needs.
        let hint = request_hint(sample);
        let line = if let Some(hint) = hint.as_deref() {
            hint
        } else if sample.llm_status == "untracked" {
            "busy outside oMLX · requests sent straight to Splash report no prompt counts"
        } else if sample.llm_active_requests.is_some_and(|n| n > 0) {
            "waiting for the prompt size"
        } else {
            "No requests yet"
        };
        frame.render_widget(
            Paragraph::new(line)
                .alignment(Alignment::Center)
                .style(Style::default().fg(MUTED)),
            Rect::new(
                inner.x,
                inner.y + inner.height.saturating_sub(1) / 2,
                inner.width,
                1,
            ),
        );
        return;
    };
    let entry = &history.entries[index];
    // The request before it in its own conversation: interleaved conversations would
    // otherwise compare one conversation's context with another's.
    let previous = match entry.conversation {
        Some(conversation) => history
            .entries
            .iter()
            .take(index)
            .rev()
            .find(|earlier| earlier.conversation == Some(conversation)),
        None => index.checked_sub(1).and_then(|i| history.entries.get(i)),
    };
    // Plain request numbers (`#16`) — no guessed cross-panel session letters.
    let conversation_letter: Option<String> = None;
    let color = if live { CYAN } else { BLUE };
    let state = if live && entry.usage.queued {
        "queued"
    } else if live {
        "live"
    } else if entry.usage.completed {
        "reported"
    } else {
        "last seen"
    };
    // A conversation's first prompt is new to the cache: its reuse is
    // a reading, not a loss, so it is not graded.
    let opens = history.opens_conversation(&entry.usage);
    let cache_label = cached
        .map(|n| {
            let ratio = if entry.usage.prompt == 0 {
                0.0
            } else {
                n as f64 / entry.usage.prompt as f64
            };
            if opens {
                format!("cached {:.0}% · new conversation", ratio * 100.0)
            } else {
                format!("cached {:.0}% this request", ratio * 100.0)
            }
        })
        // A runtime that never says what its requests reused (Splash) gets
        // no words on each request: the legend's `unknown` key and the grey
        // bar say it. That holds when a count is only known once a request
        // has ended (settled from the runtime's totals, or given by a usage
        // record): a running request then has none until it ends, every
        // time, which is no news. Only where the runtime lists running
        // requests with their counts is this one's gap worth words.
        // A request whose size is not known yet has no share to miss.
        .or_else(|| {
            (history.cache_reported && !pending_size(&entry.usage))
                .then(|| "cached unknown this request".to_owned())
        })
        .unwrap_or_default();
    // The cache chart's bands; reuse barely matters for small prompts.
    let cache_color = match cached {
        None => MUTED,
        Some(n) => sample
            .chart_thresholds
            .request_cache_tone(entry.usage.prompt, n, opens)
            .color(),
    };
    let cache_span = Span::styled(cache_label, Style::default().fg(cache_color));
    // Plain `#16` request numbering across all panels — no letter-matching.
    let progress = entry
        .usage
        .prefilled
        .filter(|done| unified && live && !entry.usage.queued && *done < entry.usage.prompt);
    let mut headline = Line::from(vec![
        Span::styled("#", Style::default().fg(color).add_modifier(Modifier::BOLD)),
        Span::styled(
            format!("{} · ", entry.number),
            Style::default().fg(color).add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            if pending_size(&entry.usage) {
                "Awaiting prompt size".into()
            } else if let Some(done) = progress {
                format!("{} / {} tokens", exact(done), exact(entry.usage.prompt))
            } else {
                format!("{} tokens", exact(entry.usage.prompt))
            },
            Style::default().fg(color).add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            if progress.is_some() || (live && output_listed) {
                String::new()
            } else {
                format!(" · {state}")
            },
            Style::default().fg(color),
        ),
    ]);
    // Cache and observation age outrank the clock on narrow primary panels.
    // Reserve cache space before adding optional metadata to the headline.
    let headline_width = inner.width.saturating_sub(cache_span.width() as u16 + 2);
    // A live request is happening now: its age and clock say nothing new.
    let timestamp = clock_stamp(entry.last_seen, sample.utc_offset);
    let mut clock_in_header = live;
    if !live {
        append_detail(
            &mut headline,
            telemetry_age(Some(entry.last_seen)),
            MUTED,
            headline_width,
        );
        let before_clock = headline.width();
        append_detail(&mut headline, timestamp.clone(), MUTED, headline_width);
        clock_in_header = headline.width() > before_clock;
    }
    // Short of room, the reading drops its words before leaving the header.
    let mut cache_span = cache_span;
    if headline.width() + cache_span.width() + 2 > usize::from(inner.width) {
        if let Some(short) = cache_span
            .content
            .strip_suffix(" this request")
            .or_else(|| cache_span.content.strip_suffix(" · new conversation"))
        {
            cache_span = Span::styled(short.to_owned(), cache_span.style);
        }
    }
    let unsaid = cache_span.content.is_empty();
    let cache_in_header =
        unsaid || headline.width() + cache_span.width() + 2 <= usize::from(inner.width);
    if cache_in_header && !unsaid {
        headline.spans.push(Span::raw(
            " ".repeat(usize::from(inner.width) - headline.width() - cache_span.width()),
        ));
        headline.spans.push(cache_span.clone());
    }
    frame.render_widget(
        Paragraph::new(headline),
        Rect::new(inner.x, inner.y, inner.width, 1),
    );
    if inner.height < 2 {
        return;
    }
    // History survives runtime/model changes. Attribute the selected request
    // when SYSINFO describes a different runtime, without taking a plot row
    // away from its size labels. Exact count, cache and age retain priority.
    let other_runtime =
        entry.usage.provider != sample.llm_provider || entry.usage.model != sample.llm_model;
    // Under the headline go the change against the request before and the
    // output (or prefill progress). A wide panel puts both on one row, so
    // the plot keeps a row more; a narrower one gives each its row. Which it
    // is depends on the width alone, so the bars never move while a request
    // goes from its prompt to its answer.
    let tall = inner.height >= 5;
    let one_row = tall && (summarize || inner.width >= ONE_ROW_DETAILS_WIDTH);
    let details_room = if one_row {
        inner.width - SHARED_ROW_OUTPUT - 3
    } else {
        inner.width
    };
    let comparison = compact_comparison(&entry.usage, previous, conversation_letter.as_deref());
    let mut details = if progress.is_some() && !other_runtime {
        Line::default()
    } else if other_runtime {
        let cache_width = if cache_in_header {
            0
        } else {
            cache_span.width() + 3
        };
        Line::from(Span::styled(
            compact_label(
                &format!("request {} · {}", entry.usage.provider, entry.usage.model),
                usize::from(details_room).saturating_sub(cache_width),
            ),
            Style::default().fg(color),
        ))
    } else {
        Line::from(Span::styled(comparison.clone(), Style::default().fg(MUTED)))
    };
    if !cache_in_header {
        append_detail(
            &mut details,
            cache_span.content.into_owned(),
            cache_color,
            details_room,
        );
    }
    if other_runtime {
        append_detail(&mut details, comparison.clone(), MUTED, details_room);
    }
    // Position in the history only matters while browsing older requests.
    if index + 1 < history.len() {
        append_detail(
            &mut details,
            format!("of {}", history.next_number),
            MUTED,
            details_room,
        );
    }
    let metadata_height = if one_row || (unified && details.width() == 0) {
        // The output leads: it is what moves while the request runs. It
        // keeps the row's width less what the details after it take.
        let mut taken = match details.width() {
            0 => 0,
            width => width as u16 + 3,
        };
        // Leave room for a reported cutoff and thinking share before
        // comparing this prompt with the one before it.
        if inner.width.saturating_sub(taken) < 42
            && (entry.usage.at_token_limit() || entry.usage.reasoning_tokens.is_some_and(|n| n > 0))
            && !other_runtime
            && cache_in_header
        {
            details = Line::default();
            taken = 0;
        }
        let room = inner.width - taken;
        let mut output = progress_or_output(entry, live, sample, room, rates, output_listed);
        if !clock_in_header {
            append_detail(&mut output, timestamp, MUTED, room);
            append_detail(
                &mut output,
                telemetry_age(Some(entry.last_seen)),
                MUTED,
                room,
            );
        }
        if details.width() > 0 {
            if output.width() > 0 {
                output
                    .spans
                    .push(Span::styled(" · ", Style::default().fg(MUTED)));
            }
            output.spans.extend(details.spans);
        }
        frame.render_widget(
            Paragraph::new(output),
            Rect::new(inner.x, inner.y + 1, inner.width, 1),
        );
        2
    } else if tall {
        frame.render_widget(
            Paragraph::new(details),
            Rect::new(inner.x, inner.y + 1, inner.width, 1),
        );
        let mut output = progress_or_output(entry, live, sample, inner.width, rates, output_listed);
        if !clock_in_header {
            append_detail(&mut output, timestamp, MUTED, inner.width);
            append_detail(
                &mut output,
                telemetry_age(Some(entry.last_seen)),
                MUTED,
                inner.width,
            );
        }
        frame.render_widget(
            Paragraph::new(output),
            Rect::new(inner.x, inner.y + 2, inner.width, 1),
        );
        3
    } else {
        let mut output = progress_or_output(entry, live, sample, inner.width, rates, output_listed);
        if other_runtime {
            append_detail(
                &mut output,
                format!("request {} · {}", entry.usage.provider, entry.usage.model),
                color,
                inner.width,
            );
        }
        append_detail(&mut output, comparison, MUTED, inner.width);
        frame.render_widget(
            Paragraph::new(output),
            Rect::new(inner.x, inner.y + 1, inner.width, 1),
        );
        2
    };
    let (start, visible, slot_width) = window.unwrap();
    let shown: Vec<(usize, &Entry)> = history
        .entries
        .iter()
        .enumerate()
        .skip(start)
        .take(visible)
        .collect();
    // Give the recent columns enough width to show a partial fill.
    // Keep a stable eight-slot grid as the first requests arrive.
    let totals_left = summarize
        && spare.height >= inner.height - metadata_height
        && spare.width >= TOTALS_MIN_WIDTH;
    let slot_width = if unified && zoom == 1 && visible <= RECENT_REQUESTS {
        let reserved = ROW_LABEL_GUTTER
            + if summarize && !totals_left {
                TOTALS_MIN_WIDTH + TOTALS_GAP
            } else {
                0
            };
        slot_width.max((inner.width.saturating_sub(reserved) / RECENT_REQUESTS as u16).min(14))
    } else {
        slot_width
    };
    let first_x = inner.right() - visible as u16 * slot_width;
    let label_x = if totals_left {
        draw_request_totals(frame, spare, &shown);
        first_x - ROW_LABEL_GUTTER
    } else if summarize {
        let label_x = first_x - ROW_LABEL_GUTTER;
        let width = (label_x - inner.x - TOTALS_GAP).min(32);
        let area = Rect::new(
            inner.x,
            inner.y + metadata_height,
            width,
            inner.height - metadata_height,
        );
        draw_request_totals(frame, area, &shown);
        label_x
    } else {
        inner.x
    };
    // Requests whose prompt size the runtime has not said yet have nothing
    // to draw: several of them are one count at the right, not a row of
    // empty slots.
    let awaiting: Vec<usize> = shown
        .iter()
        .filter(|(_, entry)| pending_size(&entry.usage))
        .map(|(position, _)| *position)
        .collect();
    let collapsed = awaiting.len() >= 2;
    let sized: Vec<(usize, &Entry)> = shown
        .into_iter()
        .filter(|(position, _)| !(collapsed && awaiting.contains(position)))
        .collect();
    // The prompt size sets the bar's height and is named under it. Under
    // that go the speed each request generated at, then the tokens it
    // generated, each when the plot keeps enough rows without it. That
    // depends on the panel's height, so the bars never shrink when output
    // first arrives. Size labels outrank both, speed outranks counts.
    //
    // A speed row that is mostly blanks gives its row to the bars: it is
    // kept only while at least half of the finished requests shown have a
    // speed. A running request's speed is still to come, so it does not
    // count either way, and the row does not come and go as answers start.
    let finished: Vec<&Entry> = sized
        .iter()
        .map(|(_, entry)| *entry)
        .filter(|entry| !is_live(entry, sample))
        .collect();
    let with_speed = finished
        .iter()
        .filter(|entry| entry.output_speed.is_some_and(|speed| speed.tps > 0.0))
        .count();
    let speeds_sparse = !finished.is_empty() && with_speed * 2 < finished.len();
    let show_speeds = !speeds_sparse && inner.height >= metadata_height + 2 + SPEED_ROW_MIN_PLOT;
    let min_plot = if summarize { 3 } else { OUTPUT_ROW_MIN_PLOT };
    let show_outputs = inner.height >= metadata_height + 2 + u16::from(show_speeds) + min_plot
        && (!summarize
            || sized
                .iter()
                .any(|(_, entry)| entry.usage.output.is_some_and(|n| n > 0)));
    // Link concurrent live rows to their columns. If no answer speeds
    // exist the request numbers can use that space even at eight rows.
    let show_ids = unified
        && sized.len() > 1
        && inner.height
            >= metadata_height
                + 4
                + u16::from(show_speeds && with_speed > 0)
                + u16::from(show_outputs)
        && sized
            .iter()
            .all(|(_, e)| format!("#{}", e.number).len() < usize::from(slot_width));
    let show_speeds = show_speeds && (!show_ids || with_speed > 0);
    let footer = 1 + u16::from(show_speeds) + u16::from(show_outputs) + u16::from(show_ids);
    if inner.height < metadata_height + footer + 1 {
        return;
    }
    // Reserve enough horizontal space for every bar's size, including the
    // selection marker. History remains ordinal, with new requests at right.
    let plot = Rect::new(
        inner.x,
        inner.y + metadata_height + u16::from(show_ids),
        inner.width,
        inner.height - metadata_height - footer,
    );
    // The rows under the size labels, in order: speeds, then tokens out.
    let speed_row = plot.bottom() + 1;
    let output_row = plot.bottom() + 1 + u16::from(show_speeds);
    // What the rows under the bars are, at the plot's left edge, where the
    // bars leave it clear: the prompt's size, the speed its answer was
    // written at, the tokens out. A row with nothing in it has no name.
    let labelled = first_x >= inner.x + ROW_LABEL_GUTTER;
    if labelled {
        let rows = [
            (true, plot.bottom()),
            (
                show_speeds
                    && sized
                        .iter()
                        .any(|(_, entry)| !speed_label(entry, slot_width, true).is_empty()),
                speed_row,
            ),
            (
                show_outputs
                    && sized
                        .iter()
                        .any(|(_, entry)| !output_label(&entry.usage, slot_width).is_empty()),
                output_row,
            ),
        ];
        for (name, (_, y)) in ROW_LABELS.iter().zip(rows).filter(|(_, (shown, _))| *shown) {
            frame.render_widget(
                Paragraph::new(*name).style(Style::default().fg(DIM)),
                Rect::new(label_x, y, ROW_LABEL_GUTTER - 1, 1),
            );
        }
    }
    if collapsed {
        let span = awaiting.len() as u16 * slot_width;
        let chosen = awaiting.contains(&index);
        let mark = if chosen { "▲" } else { "" };
        let text = [
            format!("+{} awaiting size{mark}", awaiting.len()),
            format!("+{} awaiting{mark}", awaiting.len()),
            format!("+{} …{mark}", awaiting.len()),
        ]
        .into_iter()
        .find(|text| text.chars().count() < usize::from(span))
        .unwrap_or_default();
        frame.render_widget(
            Paragraph::new(text)
                .alignment(Alignment::Center)
                .style(if chosen {
                    Style::default().fg(CYAN).add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(MUTED)
                }),
            Rect::new(plot.right() - span, plot.bottom(), span, 1),
        );
    }
    for (offset, (position, old)) in sized.into_iter().enumerate() {
        let x = first_x + offset as u16 * slot_width;
        // A finished request whose cached share was never seen is neither
        // cached nor computed as far as anyone here knows.
        let live = is_live(old, sample);
        let color = prompt_color(&old.usage, live);
        let bar_width = slot_width
            .saturating_sub(2)
            .min(12_u16.saturating_mul(zoom.max(1)))
            .max(1);
        let bar_x = x + slot_width.saturating_sub(bar_width) / 2;
        draw_bar(
            frame,
            Rect::new(bar_x, plot.y, bar_width, plot.height),
            &old.usage,
            live,
            ceiling,
        );
        let selected = position == index;
        let size = format!(
            "{}{}",
            if pending_size(&old.usage) {
                "…".into()
            } else {
                compact_tokens(old.usage.prompt)
            },
            if selected { "▲" } else { "" }
        );
        let size_style = if selected {
            Style::default().fg(color).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(MUTED)
        };
        if show_ids {
            frame.render_widget(
                Paragraph::new(format!("#{}", old.number))
                    .alignment(Alignment::Center)
                    .style(if live {
                        Style::default().fg(CYAN)
                    } else {
                        size_style
                    }),
                Rect::new(x, plot.y - 1, slot_width, 1),
            );
        }
        let label = Line::from(Span::styled(size, size_style));
        frame.render_widget(
            Paragraph::new(label).alignment(Alignment::Center),
            Rect::new(x, plot.bottom(), slot_width, 1),
        );
        if show_speeds {
            let mut speed = speed_label(old, slot_width, labelled);
            if speed.is_empty() && with_speed > 0 {
                speed = "—".into();
            }
            frame.render_widget(
                Paragraph::new(speed)
                    .alignment(Alignment::Center)
                    .style(if selected {
                        Style::default().fg(color)
                    } else {
                        Style::default().fg(MUTED)
                    }),
                Rect::new(x, speed_row, slot_width, 1),
            );
        }
        if show_outputs {
            frame.render_widget(
                Paragraph::new(output_label(&old.usage, slot_width))
                    .alignment(Alignment::Center)
                    .style(Style::default().fg(MUTED)),
                Rect::new(x, output_row, slot_width, 1),
            );
        }
    }
}

#[cfg(test)]
#[path = "tests/request_dashboard.rs"]
mod tests;
