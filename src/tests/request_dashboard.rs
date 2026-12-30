use crate::request_history::HISTORY_LIMIT;
use crate::test_support::*;
// SPDX-License-Identifier: MIT
use super::*;

const TREND_CEILING: u64 = 65_536;
fn usage(id: &str, prompt: u64) -> domain::RequestUsage {
    domain::RequestUsage {
        provider: "oMLX".into(),
        model: "model".into(),
        id: id.into(),
        prompt,
        cached: None,
        output: None,
        completed: false,
        queued: false,
        prefilled: None,
        idle_for: None,
        ttft_ms: None,
        output_tps: None,
        observed_at: None,
        tools: None,
        ..domain::RequestUsage::default()
    }
}

#[test]
fn each_bar_shows_the_tokens_it_generated_under_its_prompt_size() {
    let now = SystemTime::now();
    let mut first = usage("a", 12000);
    first.output = Some(160);
    first.observed_at = Some(now);
    let mut second = usage("b", 20000);
    second.output = Some(300);
    second.observed_at = Some(now);
    let mut history = History::default();
    history.observe(&[first.clone(), second.clone()]);
    let sample = Sample {
        llm_provider: "oMLX".into(),
        llm_model: "model".into(),
        llm_source: TelemetrySource::Live,
        llm_status: "generating".into(),
        llm_observed_at: Some(now),
        llm_requests: vec![first, second],
        ..Sample::default()
    };
    let screen = crate::tests::render_view(90, 13, |frame| {
        draw(frame, frame.area(), &history, &sample, 0, 1)
    });
    // The bar's own size, then the tokens it generated: no subtraction needed.
    for label in ["12.0k", "20.0k", "160", "300"] {
        assert!(screen.contains(label), "missing {label}\n{screen}");
    }
    // The row is there before any output arrives, so the bars keep their height.
    let mut quiet = History::default();
    quiet.observe(&[usage("a", 12000), usage("b", 20000)]);
    let before = crate::tests::render_view(90, 13, |frame| {
        draw(frame, frame.area(), &quiet, &sample, 0, 1)
    });
    let size_row = |screen: &str| screen.lines().position(|line| line.contains("20.0k"));
    assert_eq!(size_row(&before), size_row(&screen), "{before}\n{screen}");
    assert!(
        !screen.contains("tok/s"),
        "rates live in the queue\n{screen}"
    );
    // A short panel keeps the size labels and drops the totals.
    let short = crate::tests::render_view(90, 7, |frame| {
        draw(frame, frame.area(), &history, &sample, 0, 1)
    });
    assert!(!short.contains("160"), "{short}");
    assert!(short.contains("20.0k"), "{short}");
}

#[test]
fn polls_update_one_bar_and_absent_requests_remain() {
    let mut history = History::default();
    history.observe(&[usage("a", 12000), usage("b", 20000)]);
    let mut updated = usage("a", 12000);
    updated.output = Some(80);
    history.observe(&[updated]);
    history.observe(&[]);
    assert_eq!(history.len(), 2);
    assert_eq!(history.entries[0].usage.output, Some(80));
    assert_eq!(history.entries[1].usage.prompt, 20000);
    assert_eq!(history.entries[0].number, 1);
}

#[test]
fn each_bar_shows_the_speed_its_request_generated_at() {
    let now = SystemTime::now();
    let mut first = usage("a", 12000);
    first.output = Some(160);
    first.output_tps = Some(24.5);
    first.observed_at = Some(now);
    let mut second = usage("b", 20000);
    second.output = Some(300);
    second.output_tps = Some(138.04);
    second.observed_at = Some(now);
    // A request that has generated nothing yet has no speed to show.
    let third = usage("c", 32000);
    let mut history = History::default();
    history.observe(&[first.clone(), second.clone(), third.clone()]);
    let sample = Sample {
        llm_provider: "oMLX".into(),
        llm_model: "model".into(),
        llm_source: TelemetrySource::Live,
        llm_status: "generating".into(),
        llm_observed_at: Some(now),
        llm_requests: vec![first, second, third],
        ..Sample::default()
    };
    let render = |height, zoom| {
        crate::tests::render_view(90, height, |frame| {
            draw(frame, frame.area(), &history, &sample, 0, zoom)
        })
    };
    let screen = render(13, 1);
    // Sizes, then speeds, then generated tokens, each under its own bar.
    let row = |label: &str| {
        screen
            .lines()
            .position(|line| line.contains(label))
            .unwrap_or_else(|| panic!("missing {label}\n{screen}"))
    };
    // The row is named at the plot's left edge, so each bar has the number
    // alone.
    assert_eq!(row("24.5"), row("20.0k") + 1, "{screen}");
    assert_eq!(row("138.0"), row("24.5"), "{screen}");
    assert_eq!(row(" 160 "), row("24.5") + 1, "{screen}");
    let speeds = screen.lines().nth(row("24.5")).unwrap_or_default();
    assert_eq!(
        speeds
            .trim_matches('│')
            .split_whitespace()
            .collect::<Vec<_>>(),
        ["tok/s", "24.5", "138.0"],
        "none for no output\n{screen}"
    );
    // Two rows fewer keep the speeds and drop the token counts; a short
    // panel keeps the sizes alone.
    let shorter = render(11, 1);
    assert!(
        shorter.contains("24.5") && !shorter.contains(" 160 ") && !shorter.contains("│out  "),
        "{shorter}"
    );
    // The Overview's panel, seven rows inside its border, keeps the speeds
    // over two rows of bars.
    let overview = render(9, 1);
    assert!(
        overview.contains("24.5") && overview.contains("138.0"),
        "{overview}"
    );
    let short = render(7, 1);
    assert!(
        short.contains("20.0k") && !short.contains("24.5") && !short.contains("tok/s"),
        "{short}"
    );
    // A plot its bars fill has no room to name the row: each speed says
    // its own unit, in the fullest wording its slot holds.
    let narrow = |scroll, zoom| {
        crate::tests::render_view(24, 13, |frame| {
            draw(frame, frame.area(), &history, &sample, scroll, zoom)
        })
    };
    let filled = narrow(0, 1);
    assert!(
        filled.contains("24.5/s") && filled.contains("138/s") && !filled.contains("tok/s"),
        "{filled}"
    );
    assert!(
        narrow(2, 3).contains("24.5 tok/s"),
        "a wider slot names the unit in full\n{}",
        narrow(2, 3)
    );
}

#[test]
fn the_rows_under_the_bars_are_named_at_the_plots_left_edge() {
    // The owner's screen: three unlabelled numbers under each bar.
    let now = SystemTime::now();
    let mut history = History::default();
    let mut requests = Vec::new();
    for index in 0..30u64 {
        let mut request = usage(&index.to_string(), 40_000 + index * 500);
        request.output = Some(100 + index);
        request.output_tps = Some(90.0 + index as f64);
        request.observed_at = Some(now);
        history.observe(std::slice::from_ref(&request));
        requests.push(request);
    }
    let sample = Sample {
        llm_provider: "oMLX".into(),
        llm_model: "model".into(),
        llm_source: TelemetrySource::Live,
        llm_observed_at: Some(now),
        ..Sample::default()
    };
    let render = |width| {
        crate::tests::render_view(width, 13, |frame| {
            draw(frame, frame.area(), &history, &sample, 0, 1)
        })
    };
    // More requests than fit: the plot still keeps its left edge for the
    // rows' names, one bar fewer, and no bar is drawn over them.
    let screen = render(120);
    let rows: Vec<&str> = screen.lines().collect();
    // The last row that starts with the name: the selected request's own
    // line above the bars starts with `out` too.
    let named = |name: &str| {
        rows.iter()
            .rposition(|row| row.starts_with(&format!("│{name} ")))
            .unwrap_or_else(|| panic!("no row named {name}\n{screen}"))
    };
    let (sizes, speeds, out) = (named("prompt"), named("tok/s"), named("out"));
    assert_eq!((speeds, out), (sizes + 1, sizes + 2), "{screen}");
    assert!(rows[sizes].contains("54.5k▲"), "{screen}");
    // The row's name carries the unit, so each bar has the number alone.
    assert!(
        rows[speeds].contains(" 119.0 ") && rows[speeds].matches("/s").count() == 1,
        "{screen}"
    );
    assert!(rows[out].contains(" 129 "), "{screen}");
    // The gutter is clear above the names too: bars start right of it.
    for row in &rows[4..sizes] {
        assert!(
            row.chars().skip(1).take(7).all(|cell| cell == ' '),
            "{screen}"
        );
    }
    // A narrow plot gives every column to its bars and names nothing.
    let narrow = render(38);
    assert!(
        narrow
            .lines()
            .skip(1)
            .all(|row| !row.starts_with("│prompt ") && !row.starts_with("│tok/s "))
            && narrow.contains("54.5k▲"),
        "{narrow}"
    );
    assert!(narrow.contains("119/s"), "{narrow}");
}

#[test]
fn requests_awaiting_their_prompt_size_are_one_count_not_a_row_of_empty_slots() {
    let now = SystemTime::now();
    let mut history = History::default();
    let mut live = Vec::new();
    for (id, prompt) in [("a", 41_800), ("b", 50_200), ("c", 46_400)] {
        let mut request = usage(id, prompt);
        request.observed_at = Some(now);
        history.observe(std::slice::from_ref(&request));
    }
    // Three requests the runtime lists before it has tokenized them.
    for id in ["w1", "w2", "w3"] {
        let mut request = usage(id, 0);
        request.prefilled = Some(0);
        request.observed_at = Some(now);
        history.observe(std::slice::from_ref(&request));
        live.push(request);
    }
    let sample = Sample {
        llm_provider: "oMLX".into(),
        llm_model: "model".into(),
        llm_source: TelemetrySource::Live,
        llm_status: "prefilling".into(),
        llm_observed_at: Some(now),
        llm_requests: live.clone(),
        ..Sample::default()
    };
    let screen = crate::tests::render_view(100, 12, |frame| {
        draw(frame, frame.area(), &history, &sample, 0, 1)
    });
    // One count, marked as holding the selected request; no `…` slots.
    assert!(screen.contains("+3 awaiting size▲"), "{screen}");
    assert!(!screen.contains('…'), "{screen}");
    assert_eq!(screen.matches("awaiting").count(), 1, "{screen}");
    // The sized bars keep their order (each led by its session's letter)
    // and sit left of it.
    let sizes = screen
        .lines()
        .find(|line| line.contains("+3 awaiting size"))
        .unwrap();
    assert_eq!(
        sizes
            .trim_matches('│')
            .split_whitespace()
            .collect::<Vec<_>>(),
        ["prompt", "41.8k", "50.2k", "46.4k", "+3", "awaiting", "size▲"],
        "{screen}"
    );
    // The headline still says which request is selected.
    assert!(screen.contains("#6 · Awaiting prompt size"), "{screen}");
    // Browsing back to a sized request moves the mark to its bar.
    let back = crate::tests::render_view(100, 12, |frame| {
        draw(frame, frame.area(), &history, &sample, 3, 1)
    });
    assert!(back.contains("46.4k▲"), "{back}");
    assert!(!back.contains("awaiting size"), "{back}");

    // One request awaiting its size keeps its own slot, as before.
    let mut single = History::default();
    let mut sized = usage("a", 41_800);
    sized.observed_at = Some(now);
    single.observe(&[sized]);
    single.observe(std::slice::from_ref(&live[0]));
    let one = Sample {
        llm_requests: vec![live[0].clone()],
        ..sample.clone()
    };
    let screen = crate::tests::render_view(100, 12, |frame| {
        draw(frame, frame.area(), &single, &one, 0, 1)
    });
    assert!(
        screen.contains("…▲") && !screen.contains("awaiting size▲"),
        "{screen}"
    );
}

#[test]
fn selected_prompt_keeps_its_own_output_speed_live_historical_and_completed() {
    let now = SystemTime::now();
    let mut first = usage("a", 12000);
    first.output = Some(160);
    first.output_tps = Some(24.5);
    first.observed_at = Some(now);
    let mut second = usage("b", 20000);
    second.first_visible_token_ms = Some(1250);
    second.output = Some(300);
    second.output_tps = Some(38.0);
    second.observed_at = Some(now);
    let mut history = History::default();
    history.observe(&[first.clone(), second.clone()]);
    let mut sample = Sample {
        llm_provider: "oMLX".into(),
        llm_model: "model".into(),
        llm_source: TelemetrySource::Live,
        llm_status: "generating".into(),
        llm_observed_at: Some(now),
        llm_requests: vec![first.clone(), second],
        llm_generation_tps: Some(99.0),
        ..Sample::default()
    };
    let render = |history: &History, sample: &Sample, scroll, width, height| {
        crate::tests::render_view(width, height, |frame| {
            draw(frame, frame.area(), history, sample, scroll, 1)
        })
    };
    for (width, height) in [(39, 6), (40, 7), (50, 8), (85, 8), (170, 30)] {
        let newest = render(&history, &sample, 0, width, height);
        assert!(newest.contains("out 300 · live 38.0 tok/s"), "{newest}");
        let older = render(&history, &sample, 1, width, height);
        assert!(older.contains("out 160 · live 24.5 tok/s"), "{older}");
        assert!(!older.contains("38.0 tok/s"));
        assert!(!older.contains("99.0 tok/s"));
    }
    sample.llm_requests.clear();
    sample.llm_status = "idle".into();
    assert!(render(&history, &sample, 1, 85, 8).contains("last 24.5 tok/s"));
    // A completion without final timing cannot promote a sampled rate to AVG.
    first.completed = true;
    first.output_tps = None;
    first.output = Some(200);
    first.observed_at = Some(now + Duration::from_secs(2));
    history.observe(&[first.clone()]);
    assert!(render(&history, &sample, 1, 85, 8).contains("out 200 · last 24.5 tok/s"));
    assert_eq!(history.entries[0].output_speed.unwrap().observed_at, now);
    first.output_tps = Some(25.0);
    history.observe(&[first]);
    assert!(render(&history, &sample, 1, 85, 8).contains("out 200 · avg 25.0 tok/s"));
    // Missing request-specific throughput never borrows the server average.
    history.observe(&[usage("unknown", 100)]);
    assert!(render(&history, &sample, 0, 40, 7).contains("out — · speed —"));
}

#[test]
fn missing_speed_updates_preserve_last_measured_age_and_model_scope() {
    let now = SystemTime::now();
    let mut request = usage("same-id", 100);
    request.output_tps = Some(0.0);
    request.observed_at = Some(now - Duration::from_secs(20));
    let mut history = History::default();
    history.observe(&[request.clone()]);
    request.observed_at = Some(now);
    for invalid in [None, Some(f64::NAN), Some(-1.0), Some(f64::INFINITY)] {
        request.output_tps = invalid;
        history.observe(&[request.clone()]);
        let line =
            output_summary(&history.entries[0], true, &Sample::default(), 90, false).to_string();
        assert!(line.contains("last 0.0 tok/s · 20s old"), "{line}");
    }
    request.model = "another-model".into();
    request.output_tps = None;
    history.observe(&[request]);
    assert!(
        output_summary(&history.entries[1], true, &Sample::default(), 90, false)
            .to_string()
            .contains("speed —")
    );
}

#[test]
fn history_is_bounded_and_ids_are_scoped_to_model_and_provider() {
    let mut history = History::default();
    let first = usage("a", 10);
    let mut second = first.clone();
    second.provider = "Ollama".into();
    let mut third = first.clone();
    third.model = "another".into();
    history.observe(&[first, second, third]);
    assert_eq!(history.len(), 3);
    for n in 0..300 {
        history.observe(&[usage(&n.to_string(), n)]);
    }
    assert_eq!(history.len(), HISTORY_LIMIT);
    assert_eq!(history.entries.back().unwrap().number, 303);
}
#[test]
fn comparison_is_explicit_and_handles_zero_and_provider_changes() {
    let mut history = History::default();
    history.observe(&[usage("previous", 22710)]);
    assert_eq!(
        compact_comparison(&usage("latest", 20055), history.entries.back(), None),
        "Δ −2,655 (−11.7%) vs previous"
    );
    assert_eq!(
        compact_comparison(&usage("same-size", 22710), history.entries.back(), None),
        ""
    );
    // A different runtime is not comparable, and the first request has nothing
    // before it: no line rather than a placeholder.
    let mut other = usage("other", 20055);
    other.model = "different".into();
    assert_eq!(compact_comparison(&other, history.entries.back(), None), "");
    assert_eq!(compact_comparison(&other, None, None), "");
    // A finished request that read nothing; one still running with no count
    // has a size not known yet, and nothing to compare with.
    let mut zero = usage("zero", 0);
    zero.completed = true;
    history.observe(&[zero]);
    assert_eq!(
        compact_comparison(&usage("new", 10), history.entries.back(), None),
        "Δ +10 vs previous"
    );
}

#[test]
fn live_requires_fresh_membership_and_file_history_keeps_its_age() {
    let now = SystemTime::now();
    let mut request = usage("active", 20055);
    request.observed_at = Some(now);
    let mut history = History::default();
    history.observe(&[request.clone()]);
    let mut sample = Sample {
        llm_source: TelemetrySource::Live,
        llm_status: "generating".into(),
        llm_observed_at: Some(now),
        llm_requests: vec![request.clone()],
        ..Sample::default()
    };
    let entry = history.entries.back().unwrap();
    assert!(is_live(entry, &sample));
    // Freshness is decided when the sample is taken: a stale sample is not
    // live, however recently it was drawn.
    sample.llm_status = "stale".into();
    assert!(!is_live(entry, &sample));
    sample.llm_status = "generating".into();
    sample.llm_requests.clear();
    assert!(!is_live(entry, &sample));
    request.completed = true;
    request.observed_at = Some(SystemTime::UNIX_EPOCH + Duration::from_secs(1700000000));
    history.observe(&[request.clone()]);
    history.observe(&[request]);
    assert_eq!(
        history.entries.back().unwrap().last_seen,
        SystemTime::UNIX_EPOCH + Duration::from_secs(1700000000)
    );
}

#[test]
fn selected_prompt_identifies_previous_model_without_losing_measurements() {
    let mut request = usage("old-request", 12_000);
    request.model = "previous-model".into();
    request.cached = Some(9_000);
    request.completed = true;
    request.observed_at = Some(SystemTime::now() - Duration::from_secs(120));
    let mut history = History::default();
    history.observe(&[request.clone()]);
    let mut sample = Sample {
        llm_provider: "oMLX".into(),
        llm_model: "current-model".into(),
        ..Sample::default()
    };
    let render = |history: &History, sample: &Sample, scroll, width, height| {
        let mut terminal =
            Terminal::new(ratatui::backend::TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|frame| draw(frame, frame.area(), history, sample, scroll, 1))
            .unwrap();
        terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect::<String>()
    };
    // Prompt context remains substantial at classic and wide terminals.
    for (width, height) in [(53, 10), (120, 20)] {
        let screen = render(&history, &sample, 0, width, height);
        for label in [
            "request oMLX · previous-model",
            "12,000 tokens",
            "reported",
            "cached 75%",
            "2m old",
            "UTC",
            "12.0k▲",
        ] {
            assert!(
                screen.contains(label),
                "missing {label} at {width}x{height}\n{screen}"
            );
        }
        assert!(!screen.contains("current-model"));
    }

    // Matching SYSINFO identity needs no repeated model metadata.
    sample.llm_model = request.model.clone();
    assert!(!render(&history, &sample, 0, 80, 6).contains("request oMLX"));
    // The provider is part of the identity, even if model names match.
    sample.llm_provider = "Ollama".into();
    assert!(render(&history, &sample, 0, 80, 6).contains("request oMLX · previous-model"));

    let mut newest = usage("current-request", 20_000);
    newest.model = "current-model".into();
    history.observe(&[newest]);
    sample.llm_provider = "oMLX".into();
    sample.llm_model = "current-model".into();
    assert!(!render(&history, &sample, 0, 80, 6).contains("request oMLX"));
    let older = render(&history, &sample, 1, 80, 6);
    assert!(older.contains("request oMLX · previous-model"));
    assert!(older.contains("12,000 tokens"));
    assert!(older.contains("12.0k▲"));
}

#[test]
fn recent_sizes_keep_model_boundaries_and_ignore_future_requests() {
    let mut history = History::default();
    for (i, prompt) in [20000, 21000, 20500, 20055, 40000].into_iter().enumerate() {
        history.observe(&[usage(&i.to_string(), prompt)]);
    }
    let summary = size_summary(&history, 3, 100, None).to_string();
    assert!(summary.contains("recent 4"));
    assert!(summary.contains("median 20,278 tokens"));
    assert!(
        !summary.contains("RANGE"),
        "the bars and axis show the range"
    );
    assert!(!summary.contains("40,000"));
    let mut other = usage("other", 100000);
    other.model = "different".into();
    history.observe(&[other]);
    assert_eq!(
        size_summary(&history, 5, 100, None).to_string(),
        "",
        "one request has no typical size"
    );
}

#[test]
fn cache_metadata_does_not_inflate_short_bars() {
    let mut history = History::default();
    let unknown = usage("unknown", 12000);
    let mut cached = usage("cached", 12000);
    cached.cached = Some(9000);
    history.observe(&[unknown, cached]);
    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(90, 8)).unwrap();
    terminal
        .draw(|frame| {
            frame.render_widget(
                Block::default().style(Style::default().bg(PANEL)),
                frame.area(),
            );
            draw_bar(
                frame,
                Rect::new(75, 3, 1, 3),
                &history.entries[0].usage,
                true,
                TREND_CEILING,
            );
            draw_bar(
                frame,
                Rect::new(82, 3, 1, 3),
                &history.entries[1].usage,
                true,
                TREND_CEILING,
            );
        })
        .unwrap();
    let buffer = terminal.backend().buffer();
    // Two equal prompts must have identical geometry even if one reports
    // cache reuse. In a partial cell, the background must stay empty.
    for y in 3..6 {
        assert_eq!(buffer[(75, y)].symbol(), buffer[(82, y)].symbol());
        assert_eq!(buffer[(82, y)].bg, PANEL);
        assert_ne!(buffer[(75, y)].fg, GREEN);
    }
    // A mixed partial cell stays unsplit: equal cache ratios must not flip
    // color with rounding. The readout carries the exact reuse.
    assert_eq!(buffer[(82, 5)].fg, buffer[(75, 5)].fg);
}

#[test]
fn every_visible_bar_has_a_size_at_supported_sizes() {
    let mut history = History::default();
    for i in 0..120 {
        let mut request = usage(&i.to_string(), 16_384 + i * 128);
        request.cached = Some(0);
        request.observed_at =
            Some(SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000 + i * 5));
        request.completed = true;
        history.observe(&[request]);
    }
    for (width, height) in [(80, 8), (100, 8), (90, 8), (140, 7)] {
        let mut terminal =
            Terminal::new(ratatui::backend::TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|f| draw(f, f.area(), &history, &Sample::default(), 0, 1))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let visible_columns = (1..width - 1)
            .filter(|x| {
                (3..height - 2)
                    .any(|y| buffer[(*x, y)].fg == BLUE && buffer[(*x, y)].symbol() != " ")
            })
            .count();
        // Seven columns at the left are the gutter that names the row.
        let visible = usize::from((width - 2 - 7) / 7);
        assert_eq!(visible_columns, visible * 5);
        let labels: String = (1..width - 1)
            .map(|x| buffer[(x, height - 2)].symbol())
            .collect();
        let expected: Vec<_> = std::iter::once("prompt".to_owned())
            .chain(
                history
                    .entries
                    .iter()
                    .skip(120 - visible)
                    .map(|entry| compact_tokens(entry.usage.prompt)),
            )
            .collect();
        assert_eq!(
            labels
                .replace('▲', " ")
                .split_whitespace()
                .collect::<Vec<_>>(),
            expected,
            "each bar needs its own readable size at {width}x{height}"
        );
        assert_eq!(buffer[(width - 3, height - 2)].symbol(), "▲");
        let text: String = buffer.content.iter().map(|cell| cell.symbol()).collect();
        for label in [
            "31,616 tokens",
            "reported",
            "cached 0%",
            "22:23:15",
            "UTC",
            "vs previous",
        ] {
            assert!(
                text.contains(label),
                "missing {label} at {width}x{height}\n{}",
                text.chars()
                    .collect::<Vec<_>>()
                    .chunks(usize::from(width))
                    .map(|row| row.iter().collect::<String>())
                    .collect::<Vec<_>>()
                    .join("\n")
            );
        }
        terminal
            .draw(|f| draw(f, f.area(), &history, &Sample::default(), usize::MAX, 1))
            .unwrap();
        let text: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(text.contains("16,384 tokens"));
        assert!(text.contains("22:13:20"));
        assert!(!text.contains("31,616"));
    }
}

#[test]
fn selection_survives_a_jump_and_overflow_and_zero_stays_zero() {
    let mut history = History::default();
    let mut zero = usage("zero", 0);
    zero.completed = true;
    history.observe(&[zero, usage("small", 12_000), usage("overflow", 100_000)]);
    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(80, 8)).unwrap();
    terminal
        .draw(|f| draw(f, f.area(), &history, &Sample::default(), 0, 1))
        .unwrap();
    let buffer = terminal.backend().buffer();
    assert_ne!(buffer[(71, 3)].symbol(), "↑");
    assert!((55..63).any(|x| buffer[(x, 5)].symbol() == "·"));
    assert!((55..63).all(|x| buffer[(x, 3)].symbol() == " "));
    let labels: String = (1..79).map(|x| buffer[(x, 6)].symbol()).collect();
    // A prompt eight times the last one is another conversation, not its
    // next turn: two sessions, so the bars carry their letters.
    assert_eq!(
        labels.split_whitespace().collect::<Vec<_>>(),
        ["prompt", "0", "12.0k", "100.0k▲"]
    );
    let text: String = buffer.content.iter().map(|cell| cell.symbol()).collect();
    assert!(text.contains("100,000 tokens"));
    assert!(text.contains("0–150,000 tokens"));
    assert!(!text.contains("auto"));
    assert!(text.contains("median 12,000 tokens"));
    assert!(!text.contains('!'));
}

#[test]
fn full_cell_stacks_preserve_both_segments_and_timestamp_rollover_is_explicit() {
    let mut request = usage("cached", TREND_CEILING);
    request.cached = Some(TREND_CEILING * 3 / 4);
    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(1, 3)).unwrap();
    terminal
        .draw(|f| draw_bar(f, f.area(), &request, false, TREND_CEILING))
        .unwrap();
    let buffer = terminal.backend().buffer();
    assert_eq!(buffer[(0, 0)].fg, GREEN);
    assert_eq!(buffer[(0, 0)].bg, BLUE);
    assert_eq!(buffer[(0, 2)].fg, GREEN);
    assert_eq!(
        clock_stamp(SystemTime::UNIX_EPOCH + Duration::from_secs(86_399), None),
        "23:59:59 UTC"
    );
    assert_eq!(
        clock_stamp(SystemTime::UNIX_EPOCH + Duration::from_secs(86_400), None),
        "00:00:00 UTC"
    );
    // A known local offset matches Journal's unlabeled local clock, across midnight.
    assert_eq!(
        clock_stamp(
            SystemTime::UNIX_EPOCH + Duration::from_secs(3_600),
            Some(-5 * 3_600)
        ),
        "20:00:00"
    );
    assert_eq!(
        clock_stamp(
            SystemTime::UNIX_EPOCH + Duration::from_secs(86_399),
            Some(5_400)
        ),
        "01:29:59"
    );
    assert_eq!(
        clock_stamp(SystemTime::UNIX_EPOCH - Duration::from_secs(1), Some(0)),
        "--:--:--"
    );
}

#[test]
fn prompt_sizes_and_cache_render_without_growth_warnings() {
    let now = SystemTime::now();
    let mut history = History::default();
    for (i, prompt) in [10000, 12000, 20000, 21000].into_iter().enumerate() {
        history.observe(&[usage(&i.to_string(), prompt)]);
    }
    let mut current = usage("live", 40000);
    current.cached = Some(36000);
    current.observed_at = Some(now);
    history.observe(&[current.clone()]);
    let sample = Sample {
        llm_source: TelemetrySource::Live,
        llm_status: "generating".into(),
        llm_observed_at: Some(now),
        llm_requests: vec![current],
        ..Sample::default()
    };
    let backend = ratatui::backend::TestBackend::new(180, 7);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal
        .draw(|frame| draw(frame, frame.area(), &history, &sample, 0, 1))
        .unwrap();
    let buffer = terminal.backend().buffer();
    let header = &rows_of(buffer)[0];
    for label in ["▪ cached", "▪ live", "▪ unknown"] {
        assert!(header.contains(label), "{header}");
    }
    assert!(!header.contains("▪ computed"), "{header}");
    for color in [MUTED, CYAN, GREEN] {
        assert!(
            buffer.content.iter().any(|cell| cell.fg == color),
            "missing semantic color {color:?}"
        );
    }
    let text: String = buffer.content.iter().map(|cell| cell.symbol()).collect();
    for label in [
        "live",
        "vs previous",
        "40,000 tokens",
        "cached 90%",
        "median 20,000 tokens",
        "10.0k",
        "12.0k",
        "20.0k",
        "21.0k",
        "40.0k▲",
    ] {
        assert!(text.contains(label), "missing prompt measurement: {label}");
    }
    // cached 90% already says it; the bar's green segment shows it.
    assert!(!text.contains("uncached"), "{text}");
    assert!(!text.contains('!'));
    assert!(!text.contains("PROMPT JUMP"));
    assert!(!buffer.content.iter().any(|cell| cell.fg == YELLOW));
}

#[test]
fn sparse_requests_stay_at_the_right_edge_with_fixed_spacing() {
    let mut history = History::default();
    for index in 0..3 {
        let mut request = usage(&index.to_string(), 2947);
        // Read in full: nothing came from the cache.
        request.cached = Some(0);
        history.observe(&[request]);
        for width in [53, 80, 120, 180] {
            for zoom in [1, 2, 4, 8] {
                let mut terminal =
                    Terminal::new(ratatui::backend::TestBackend::new(width, 12)).unwrap();
                terminal
                    .draw(|frame| draw(frame, frame.area(), &history, &Sample::default(), 0, zoom))
                    .unwrap();
                let buffer = terminal.backend().buffer();
                let labels: String = (1..width - 1).map(|x| buffer[(x, 9)].symbol()).collect();
                assert!(labels.trim_end().ends_with("2.9k▲"));
                assert!((1..width - 1).all(|x| buffer[(x, 10)].symbol() == " "));
                // The newest body and label stay in the last slot even
                // with a single request, at every supported zoom/width.
                let last_bar = (1..width - 1)
                    .rev()
                    .find(|x| {
                        (4..8).any(|y| {
                            // A whole cell is filled; a part of one is a glyph.
                            buffer[(*x, y)].bg == BLUE
                                || buffer[(*x, y)].fg == BLUE
                                    && matches!(
                                        buffer[(*x, y)].symbol(),
                                        "█" | "▁" | "▂" | "▃" | "▄" | "▅" | "▆" | "▇"
                                    )
                        })
                    })
                    .unwrap();
                assert!(last_bar >= width - 3, "bar floats away from latest edge");
                if zoom == 1 {
                    let occupied_start = width - 1 - (index + 1) * 6;
                    assert!((1..occupied_start).all(|x| buffer[(x, 7)].symbol() == " "));
                }
            }
        }
    }
}

#[test]
fn zoom_changes_history_range_without_changing_selected_prompt_size() {
    let mut history = History::default();
    for index in 0..120 {
        let mut request = usage(&index.to_string(), 12_000 + index * 128);
        request.observed_at =
            Some(SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000 + index));
        history.observe(&[request]);
    }
    // At 1× the plot keeps seven columns for the row's name: ten bars.
    for (zoom, first) in [(1, 110), (2, 115), (4, 118), (8, 119)] {
        let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(80, 8)).unwrap();
        terminal
            .draw(|frame| draw(frame, frame.area(), &history, &Sample::default(), 0, zoom))
            .unwrap();
        let text: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect();
        assert!(text.contains("27,232 tokens"));
        let labels: String = (1..79)
            .map(|x| terminal.backend().buffer()[(x, 6)].symbol())
            .collect();
        let expected: Vec<_> = std::iter::once("prompt".to_owned())
            .chain(
                history
                    .entries
                    .iter()
                    .skip(first)
                    .map(|entry| compact_tokens(entry.usage.prompt)),
            )
            .collect();
        assert_eq!(
            labels
                .replace('▲', " ")
                .split_whitespace()
                .collect::<Vec<_>>(),
            expected,
            "every bar must retain its size at {zoom}×"
        );
        assert!(labels.contains("27.2k▲"));
    }
}

#[test]
fn cached_share_uses_the_cache_chart_bands_for_large_prompts() {
    let color_of = |prompt: u64, cached: u64| {
        let mut request = usage("graded", prompt);
        request.cached = Some(cached);
        let mut history = History::default();
        // A follow-up in its conversation: a first prompt is not graded.
        let mut first = usage("first", prompt / 2);
        first.cached = Some(0);
        history.observe(&[first]);
        history.observe(&[request]);
        let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(60, 10)).unwrap();
        terminal
            .draw(|f| draw(f, f.area(), &history, &Sample::default(), 0, 1))
            .unwrap();
        let buffer = terminal.backend().buffer();
        (0..60)
            .find(|&x| buffer[(x, 1)].symbol() == "c")
            .map(|x| buffer[(x, 1)].fg)
            .expect("cached label")
    };
    assert_eq!(color_of(40_000, 30_000), GREEN);
    assert_eq!(color_of(40_000, 12_000), YELLOW);
    assert_eq!(color_of(40_000, 2_000), RED);
    // Reuse barely matters for small prompts: neutral, never a warning.
    assert_eq!(color_of(2_000, 0), CYAN);
    // A conversation's first prompt is new to the cache: neutral, and said.
    let mut opening = usage("opening", 40_000);
    opening.cached = Some(2_000);
    let mut history = History::default();
    history.observe(&[opening]);
    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(80, 10)).unwrap();
    terminal
        .draw(|f| draw(f, f.area(), &history, &Sample::default(), 0, 1))
        .unwrap();
    let buffer = terminal.backend().buffer();
    let row: String = (0..80).map(|x| buffer[(x, 1)].symbol()).collect();
    assert!(row.contains("cached 5% · new conversation"), "{row}");
    let x = (0..80).find(|&x| buffer[(x, 1)].symbol() == "c").unwrap();
    assert_eq!(buffer[(x, 1)].fg, CYAN);
}

#[test]
fn queued_requests_are_hatched_and_labelled_until_they_run() {
    let now = SystemTime::now();
    let running = domain::RequestUsage {
        observed_at: Some(now),
        ..usage("run", 1024)
    };
    let queued = domain::RequestUsage {
        queued: true,
        prefilled: None,
        observed_at: Some(now),
        ..usage("wait", 1024)
    };
    let mut history = History::default();
    history.observe(&[running.clone(), queued.clone()]);
    let sample = Sample {
        llm_provider: "oMLX".into(),
        llm_model: "model".into(),
        llm_source: TelemetrySource::Live,
        llm_status: "prefilling".into(),
        llm_observed_at: Some(now),
        llm_requests: vec![running, queued],
        ..Sample::default()
    };
    let render = |scroll| {
        crate::tests::render_view(60, 10, |frame| {
            draw(frame, frame.area(), &history, &sample, scroll, 1)
        })
    };
    // Newest (the queued one) is selected first.
    let screen = render(0);
    assert!(screen.contains("1,024 tokens · queued"), "{screen}");
    assert!(screen.contains('▒'), "a queued bar is hatched\n{screen}");
    let running = render(1);
    assert!(running.contains("1,024 tokens · live"), "{running}");
    // Selecting the running one shows the history up to it: solid, no hatch.
    assert!(!running.contains('▒'), "{running}");
}

#[test]
fn a_prefilling_request_shows_its_progress_and_the_time_left() {
    assert_eq!(crate::formatting::duration_label(38.4), "38s");
    assert_eq!(crate::formatting::duration_label(252.0), "4m 12s");
    assert_eq!(crate::formatting::duration_label(3_900.0), "1h 5m");
    // Work under way never reads finished: 12 tokens left is 99%, not 100%,
    // and a fraction of a second left is <1s, not 0s.
    assert_eq!(crate::formatting::progress_percent(35_616, 35_628), 99);
    assert_eq!(crate::formatting::progress_percent(35_628, 35_628), 100);
    assert_eq!(crate::formatting::progress_percent(5, 0), 0);
    assert_eq!(crate::formatting::time_left_label(0.1), "<1s");
    assert_eq!(crate::formatting::time_left_label(38.4), "38s");
    assert_eq!(crate::formatting::duration_label(f64::NAN), "0s");

    let now = SystemTime::now();
    let prefilling = domain::RequestUsage {
        prefilled: Some(34_078),
        observed_at: Some(now),
        ..usage("long", 65_536)
    };
    let mut history = History::default();
    history.observe(std::slice::from_ref(&prefilling));
    let mut sample = Sample {
        llm_provider: "oMLX".into(),
        llm_model: "model".into(),
        llm_source: TelemetrySource::Live,
        llm_status: "prefilling".into(),
        llm_observed_at: Some(now),
        llm_requests: vec![prefilling.clone()],
        llm_prefill_tps: Some(125.0),
        llm_prefill_tps_live: true,
        ..Sample::default()
    };
    let render = |sample: &Sample, width| {
        crate::tests::render_view(width, 10, |frame| {
            draw(frame, frame.area(), &history, sample, 0, 1)
        })
    };
    // (65,536 − 34,078) tokens at 125 tok/s ≈ 4m 12s.
    let wide = render(&sample, 100);
    assert!(wide.contains("prefill "), "{wide}");
    assert!(
        wide.contains("51% · 34,078 / 65,536 · 4m 12s left"),
        "{wide}"
    );
    assert!(
        wide.contains("░ unread") && !wide.contains("██"),
        "progress inside the column\n{wide}"
    );
    assert!(!wide.contains("speed —"), "{wide}");
    // Narrow: counts drop before the percentage and time left.
    let narrow = render(&sample, 40);
    assert!(narrow.contains("51% · 4m 12s left"), "{narrow}");
    // Without a live rate there is no time left to promise.
    sample.llm_prefill_tps_live = false;
    assert!(!render(&sample, 100).contains("left"));
    // A second prefill at once has no single progress for the badge.
    sample.llm_requests.push(domain::RequestUsage {
        id: "other".into(),
        ..prefilling
    });
}

/// mlxtop started after a request's prefill: what share of its prompt was
/// cached is not known, and its bar does not claim it was all computed.
#[test]
fn a_prompt_whose_cached_share_was_never_seen_is_grey_and_says_so() {
    let mut history = History::default();
    // The runtime lists a running request with its cached count.
    let mut seen = usage("seen", 40_000);
    seen.cached = Some(16_000);
    history.observe(std::slice::from_ref(&seen));
    seen.completed = true;
    let mut joined = usage("joined", 56_533);
    joined.completed = true;
    history.observe(&[seen, joined.clone()]);
    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(80, 10)).unwrap();
    terminal
        .draw(|f| draw(f, f.area(), &history, &Sample::default(), 0, 1))
        .unwrap();
    let buffer = terminal.backend().buffer();
    let text: String = buffer.content.iter().map(|cell| cell.symbol()).collect();
    assert!(text.contains("cached unknown"), "{text}");
    assert!(text.contains("▪ unknown"), "{text}");
    // The newest bar is grey, never blue; the one before keeps its split.
    // A whole cell is its background; a part of one, its glyph.
    let mut colors = Vec::new();
    for x in 1..79 {
        for y in 3..9 {
            let cell = &buffer[(x, y)];
            if cell.bg != PANEL {
                colors.push(cell.bg);
            }
            if "▁▂▃▄▅▆▇█".contains(cell.symbol()) {
                colors.push(cell.fg);
            }
        }
    }
    assert!(colors.contains(&MUTED), "{colors:?}");
    assert!(colors.contains(&GREEN), "{colors:?}");
    assert!(colors.contains(&BLUE), "{colors:?}");
    // Its count, settled from the runtime's totals as it ended, stays.
    joined.cached = Some(51_000);
    history.observe(&[joined.clone()]);
    joined.cached = None;
    history.observe(&[joined]);
    assert_eq!(history.entries[1].usage.cached, Some(51_000));
}

#[test]
fn the_change_is_against_the_previous_request_in_the_same_session() {
    // Two agent sessions interleaved: the latest request continues the
    // smaller one, not the 63.9k request just before it.
    let start = SystemTime::now();
    let mut history = History::default();
    for (second, (id, prompt)) in [("a", 62_500), ("b", 8_400), ("c", 63_947), ("d", 9_092)]
        .into_iter()
        .enumerate()
    {
        let mut request = usage(id, prompt);
        request.output = Some(100);
        request.observed_at = Some(start + Duration::from_secs(second as u64));
        history.observe(&[request]);
    }
    let latest = history.entries.back().unwrap().usage.clone();
    let sample = Sample {
        llm_provider: "oMLX".into(),
        llm_model: "model".into(),
        llm_source: TelemetrySource::Live,
        llm_status: "generating".into(),
        llm_observed_at: latest.observed_at,
        llm_requests: vec![latest],
        ..Sample::default()
    };
    let screen = crate::tests::render_view(120, 13, |frame| {
        draw(frame, frame.area(), &history, &sample, 0, 1)
    });
    assert!(screen.contains("Δ +692 (+8.2%) vs previous"), "{screen}");
    assert!(!screen.contains("54,855"), "{screen}");
}

/// A second since a fixed start, for requests that follow one another.
fn at(second: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000 + second)
}

/// The owner's max-size test: an agent session near 53k tokens, two small
/// ones, then one prompt of 261,889 tokens, 86% read. Only the request
/// before it has a speed.
fn max_prompt_event() -> (History, Sample) {
    let mut history = History::default();
    let finished = [
        ("a0", 49_000, None),
        ("b1", 11_300, None),
        ("a1", 51_100, None),
        ("a2", 53_000, None),
        ("c1", 11_100, None),
        ("a3", 53_200, Some(134.0)),
    ];
    for (index, (id, prompt, speed)) in finished.into_iter().enumerate() {
        let mut request = usage(id, prompt);
        request.output = Some(300);
        request.output_tps = speed;
        request.observed_at = Some(at(index as u64 * 20));
        history.observe(&[request]);
    }
    let mut big = usage("max", 261_889);
    big.prefilled = Some(225_280);
    big.observed_at = Some(at(200));
    history.observe(std::slice::from_ref(&big));
    let sample = Sample {
        llm_provider: "oMLX".into(),
        llm_model: "model".into(),
        llm_source: TelemetrySource::Live,
        llm_status: "prefilling".into(),
        llm_observed_at: Some(at(200)),
        llm_requests: vec![big],
        llm_prefill_tps: Some(1233.5),
        llm_prefill_tps_live: true,
        llm_active_requests: Some(1),
        llm_waiting_requests: Some(0),
        ..Sample::default()
    };
    (history, sample)
}

/// The panel drawn into a buffer, to read cells and their colours.
fn drawn(history: &History, sample: &Sample, width: u16, height: u16) -> ratatui::buffer::Buffer {
    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(width, height)).unwrap();
    terminal
        .draw(|frame| draw(frame, frame.area(), history, sample, 0, 1))
        .unwrap();
    terminal.backend().buffer().clone()
}

/// The buffer's rows as text.
fn rows_of(buffer: &ratatui::buffer::Buffer) -> Vec<String> {
    (0..buffer.area.height)
        .map(|y| {
            (0..buffer.area.width)
                .map(|x| buffer[(x, y)].symbol())
                .collect()
        })
        .collect()
}

/// Rows of the plot a bar reaches in column `x`: a filled cell or a part.
fn bar_rows(buffer: &ratatui::buffer::Buffer, x: u16, plot: std::ops::Range<u16>) -> usize {
    plot.filter(|y| {
        let cell = &buffer[(x, *y)];
        cell.bg != PANEL || "▁▂▃▄▅▆▇█↑".contains(cell.symbol())
    })
    .count()
}

/// The column in the middle of the bar labelled `size` on row `labels`.
fn bar_column(buffer: &ratatui::buffer::Buffer, labels: u16, size: &str) -> u16 {
    let row = &rows_of(buffer)[usize::from(labels)];
    let start = row[..row
        .find(size)
        .unwrap_or_else(|| panic!("no {size} in {row}"))]
        .chars()
        .count();
    (start + size.chars().count() / 2) as u16
}

#[test]
fn the_scale_covers_prompts_up_to_three_times_their_median() {
    // No outlier: the largest prompt sets the scale.
    assert_eq!(scale_peak([10_000, 12_000, 20_000].into_iter()), 20_000);
    // One prompt five times the others does not.
    assert_eq!(
        scale_peak([10_000, 10_000, 10_000, 50_000].into_iter()),
        10_000
    );
    // The owner's event: the session's 53.2k, not the 261.9k test prompt.
    assert_eq!(
        scale_peak([49_000, 11_300, 51_100, 53_000, 11_100, 53_200, 261_889].into_iter()),
        53_200
    );
    // Exactly three times the median still counts; a token more does not.
    assert_eq!(scale_peak([10_000, 10_000, 30_000].into_iter()), 30_000);
    assert_eq!(scale_peak([10_000, 10_000, 30_001].into_iter()), 10_000);
    // Two prompts have their mean for a median, one has itself, and a
    // prompt whose size is not known yet is not a prompt of zero tokens.
    assert_eq!(scale_peak([53_000, 262_000].into_iter()), 262_000);
    assert_eq!(scale_peak([262_000].into_iter()), 262_000);
    assert_eq!(scale_peak([0, 0, 8_000].into_iter()), 8_000);
    assert_eq!(scale_peak([0, 0].into_iter()), 0);
    // A conversation of large prompts beside one of small ones is no
    // outlier: half the bars would stand cut, so the largest sets the scale.
    let sessions = [
        26_400, 27_000, 28_000, 28_400, 29_800, 1_200, 1_100, 1_200, 1_200, 1_300, 577,
    ];
    assert_eq!(scale_peak(sessions.into_iter()), 29_800);
    // Two cut stay outliers at any count; a quarter of many do too.
    assert_eq!(
        scale_peak([1_000, 1_000, 1_000, 9_000, 9_000].into_iter()),
        1_000
    );
    let many = std::iter::repeat_n(1_000, 12).chain(std::iter::repeat_n(9_000, 4));
    assert_eq!(scale_peak(many), 1_000);
}

#[test]
fn one_huge_prompt_is_cut_at_the_top_and_the_others_keep_their_heights() {
    let (history, sample) = max_prompt_event();
    let buffer = drawn(&history, &sample, 110, 12);
    let rows = rows_of(&buffer);
    let screen = rows.join("\n");
    // The scale is the session's, said in the title with what is cut.
    assert_eq!(chart_scale::ceiling(53_200, 1), 60_000);
    assert!(
        rows[0].contains("prompt load  0–60,000 tokens · ↑ above scale"),
        "{screen}"
    );
    assert!(!screen.contains("300,000"), "{screen}");
    // Six plot rows (3 to 8), the sizes under them.
    let labels = rows.iter().position(|row| row.contains("261.9k")).unwrap() as u16;
    assert_eq!(labels, 9, "{screen}");
    let plot = 3..labels;
    // The test prompt, live and selected: full height, one arrow cut out
    // of its top cells, its own size under it.
    let big = bar_column(&buffer, labels, "261.9k");
    assert_eq!(bar_rows(&buffer, big, plot.clone()), 6, "{screen}");
    let marked: Vec<u16> = (0..110)
        .filter(|x| buffer[(*x, 3)].symbol() == "↑")
        .collect();
    let [arrow] = marked.as_slice() else {
        panic!("one arrow on the cut bar, not a row of them: {marked:?}\n{screen}");
    };
    assert_eq!(bar_rows(&buffer, *arrow, plot.clone()), 6, "{screen}");
    assert!(arrow.abs_diff(big) <= 6, "{screen}");
    let top = &buffer[(*arrow, 3)];
    assert_eq!((top.fg, top.bg), (CYAN, EDGE));
    assert!(rows[usize::from(labels)].contains("261.9k▲"), "{screen}");
    // The session's prompts stand nearly as tall, not a sliver each: 53.2k
    // of 60,000 is more than five rows of six. The small ones stay small.
    for (size, height) in [("53.2k", 6), ("51.1k", 6), ("11.3k", 2)] {
        assert_eq!(
            bar_rows(&buffer, bar_column(&buffer, labels, size), plot.clone()),
            height,
            "{size}\n{screen}"
        );
    }
    // Only the cut bar carries the mark, and the title's key.
    assert!((4..labels).all(|y| (0..110).all(|x| buffer[(x, y)].symbol() != "↑")));

    // Without an outlier the largest prompt sets the scale and nothing is
    // marked or said.
    let mut plain = History::default();
    for (index, prompt) in [10_000, 12_000, 20_000].into_iter().enumerate() {
        let mut request = usage(&index.to_string(), prompt);
        request.observed_at = Some(at(index as u64));
        plain.observe(&[request]);
    }
    let screen = rows_of(&drawn(&plain, &Sample::default(), 110, 12)).join("\n");
    assert!(screen.contains("0–25,000 tokens"), "{screen}");
    assert!(!screen.contains('↑'), "{screen}");
}

#[test]
fn a_queued_prompt_above_the_scale_keeps_its_hatching_and_its_mark() {
    let mut history = History::default();
    for (index, prompt) in [10_000, 10_000, 10_000].into_iter().enumerate() {
        let mut request = usage(&index.to_string(), prompt);
        request.observed_at = Some(at(index as u64));
        history.observe(&[request]);
    }
    let mut queued = usage("big", 90_000);
    queued.queued = true;
    queued.observed_at = Some(at(10));
    history.observe(std::slice::from_ref(&queued));
    let sample = Sample {
        llm_provider: "oMLX".into(),
        llm_model: "model".into(),
        llm_source: TelemetrySource::Live,
        llm_status: "generating".into(),
        llm_observed_at: Some(at(10)),
        llm_requests: vec![queued],
        ..Sample::default()
    };
    let buffer = drawn(&history, &sample, 110, 12);
    let rows = rows_of(&buffer);
    let labels = rows.iter().position(|row| row.contains("90.0k")).unwrap() as u16;
    let column = bar_column(&buffer, labels, "90.0k");
    // Hatched to the top, the arrow in the bar's own colour on the panel.
    let (arrow_x, top) = (3..labels)
        .find_map(|y| {
            (column.saturating_sub(1)..=(column + 1).min(buffer.area.width - 1))
                .find(|x| buffer[(*x, y)].symbol() == "↑")
                .map(|x| (x, y))
        })
        .unwrap();
    assert_eq!(top, 3, "{}", rows.join("\n"));
    assert_eq!(buffer[(arrow_x, top)].bg, PANEL);
    assert_ne!(buffer[(arrow_x, top)].fg, PANEL);
    assert_eq!(buffer[(arrow_x, top + 1)].symbol(), "▒");
}

#[test]
fn a_speed_row_of_mostly_blanks_gives_its_row_to_the_bars() {
    // One finished request in six has a speed: no row for one number.
    let (history, sample) = max_prompt_event();
    let rows = rows_of(&drawn(&history, &sample, 110, 12));
    let screen = rows.join("\n");
    assert!(!screen.contains("134.0"), "{screen}");
    assert!(!screen.contains("tok/s"), "{screen}");
    let sparse_labels = rows.iter().position(|row| row.contains("261.9k")).unwrap();

    // Half of them or more: the row is back, named, under the sizes.
    let mut history = history;
    for (id, tps) in [("a1", 120.0), ("a2", 126.5)] {
        let entry = history
            .entries
            .iter_mut()
            .find(|entry| entry.usage.id == id)
            .unwrap();
        entry.output_speed = Some(crate::request_history::OutputSpeed {
            tps,
            observed_at: at(100),
            completed: false,
        });
    }
    let rows = rows_of(&drawn(&history, &sample, 110, 12));
    let screen = rows.join("\n");
    let labels = rows.iter().position(|row| row.contains("261.9k")).unwrap();
    assert_eq!(
        labels + 1,
        sparse_labels,
        "the bars give the row back\n{screen}"
    );
    assert!(rows[labels + 1].starts_with("│tok/s"), "{screen}");
    for speed in ["120.0", "126.5", "134.0"] {
        assert!(rows[labels + 1].contains(speed), "{screen}");
    }

    // A request still running has no speed yet and counts neither way: one
    // finished request with a speed and one live without keep the row, so
    // it does not come and go as an answer starts.
    let mut history = History::default();
    let mut done = usage("done", 20_000);
    done.output = Some(200);
    done.output_tps = Some(98.0);
    done.observed_at = Some(at(0));
    history.observe(&[done]);
    let mut live = usage("live", 21_000);
    live.prefilled = Some(100);
    live.observed_at = Some(at(30));
    history.observe(std::slice::from_ref(&live));
    let sample = Sample {
        llm_requests: vec![live],
        llm_observed_at: Some(at(30)),
        ..sample
    };
    let screen = rows_of(&drawn(&history, &sample, 110, 12)).join("\n");
    assert!(screen.contains("98.0"), "{screen}");
}

#[test]
fn a_count_settled_from_totals_does_not_make_the_next_requests_gap_news() {
    // Splash under oMLX: no request comes with its cached count; mlxtop
    // settles a finished one from the runtime's totals. The request now
    // running has none until it ends, every time.
    let (mut history, sample) = max_prompt_event();
    for (id, cached) in [("a1", 49_000), ("a2", 51_000)] {
        history
            .entries
            .iter_mut()
            .find(|entry| entry.usage.id == id)
            .unwrap()
            .usage
            .cached = Some(cached);
    }
    assert!(!history.cache_reported);
    let screen = rows_of(&drawn(&history, &sample, 110, 12)).join("\n");
    assert!(!screen.contains("cached unknown"), "{screen}");
    // The grey bars and the legend's key still say which are unknown.
    assert!(screen.contains("▪ unknown"), "{screen}");

    // A runtime that lists each request's count: one without it is a gap.
    let mut listed = usage("listed", 54_000);
    listed.cached = Some(53_000);
    listed.observed_at = Some(at(210));
    history.observe(&[listed]);
    assert!(history.cache_reported);
    let mut missing = usage("missing", 54_500);
    missing.observed_at = Some(at(220));
    history.observe(&[missing]);
    let screen = rows_of(&drawn(&history, &Sample::default(), 110, 12)).join("\n");
    assert!(screen.contains("cached unknown this request"), "{screen}");
    // A request whose size is not known yet has no share to miss.
    let mut unsized_yet = usage("unsized", 0);
    unsized_yet.prefilled = Some(0);
    unsized_yet.observed_at = Some(at(230));
    history.observe(std::slice::from_ref(&unsized_yet));
    let sample = Sample {
        llm_requests: vec![unsized_yet],
        llm_observed_at: Some(at(230)),
        ..sample
    };
    let screen = rows_of(&drawn(&history, &sample, 110, 12)).join("\n");
    assert!(screen.contains("Awaiting prompt size"), "{screen}");
    assert!(!screen.contains("cached unknown"), "{screen}");
}

/// The max-prompt event's history with a live request that continues the
/// main session (100k after 53.2k is within a conversation's growth), so it
/// has a change against its previous request.
fn continuing_prompt_event() -> (History, Sample) {
    let (mut history, sample) = max_prompt_event();
    // Drop the one-off test prompt: it opens a session of its own.
    history.entries.pop_back();
    let mut next = usage("next", 100_000);
    next.prefilled = Some(86_000);
    next.observed_at = Some(at(200));
    history.observe(std::slice::from_ref(&next));
    let sample = Sample {
        llm_requests: vec![next],
        ..sample
    };
    (history, sample)
}

#[test]
fn a_wide_panel_puts_the_change_and_the_progress_on_one_row() {
    let (history, sample) = continuing_prompt_event();
    // Wide: the progress leads, the change after it, and the plot starts a
    // row higher.
    let wide = rows_of(&drawn(&history, &sample, 110, 12));
    assert!(wide[2].contains("prefill "), "{}", wide.join("\n"));
    assert!(
        wide[2].contains("86% · 86,000 / 100,000 · 11s left · Δ +46,800 (+88.0%) vs previous"),
        "{}",
        wide.join("\n")
    );
    // Narrower: a row each, as before.
    let narrow = rows_of(&drawn(&history, &sample, 90, 12));
    assert!(narrow[2].contains("vs previous"), "{}", narrow.join("\n"));
    assert!(!narrow[2].contains("prefill"), "{}", narrow.join("\n"));
    assert!(narrow[3].contains("prefill "), "{}", narrow.join("\n"));
    // The width alone decides: the same request writing its answer keeps
    // the same rows, so the bars do not move when the prompt is read.
    let mut history = history;
    let mut answering = history.entries.back().unwrap().usage.clone();
    answering.prefilled = None;
    answering.output = Some(40);
    answering.observed_at = Some(at(240));
    history.observe(std::slice::from_ref(&answering));
    let sample = Sample {
        llm_status: "generating".into(),
        llm_requests: vec![answering],
        llm_observed_at: Some(at(240)),
        ..sample
    };
    let later = rows_of(&drawn(&history, &sample, 110, 12));
    assert!(later[2].contains("out 40"), "{}", later.join("\n"));
    assert!(later[2].contains("vs previous"), "{}", later.join("\n"));
    let labels = |rows: &[String]| rows.iter().position(|row| row.contains("100.0k"));
    assert_eq!(labels(&wide), labels(&later));

    // The one-off test prompt opens a session of its own: it has no
    // previous request to compare with, so the progress has the row alone.
    let (history, sample) = max_prompt_event();
    let wide = rows_of(&drawn(&history, &sample, 110, 12));
    assert!(
        wide[2].contains("86% · 225,280 / 261,889 · 30s left"),
        "{}",
        wide.join("\n")
    );
    assert!(
        !wide.join("\n").contains("vs previous"),
        "{}",
        wide.join("\n")
    );
}

#[test]
fn a_prompt_in_hand_is_what_an_empty_chart_says() {
    // One prompt being read, with a live speed: its size, and when the
    // first token is due.
    let (history, sample) = max_prompt_event();
    let phase = prompt_phase(&history, &sample).unwrap();
    assert_eq!(
        phase,
        PromptPhase {
            prompts: 1,
            reading: true,
            answering: 0,
            size: Some(261_889),
            left: phase.left,
        }
    );
    // (261,889 − 225,280) tokens at 1,233.5 tok/s.
    assert!((phase.left.unwrap() - 29.68).abs() < 0.01);
    assert_eq!(
        phase.cache_words(80),
        "a 261.9k prompt is being read · its cache hit is counted when it ends"
    );
    // Narrower, fewer words, the count still explained while it fits.
    assert_eq!(
        phase.cache_words(64),
        "reading a 261.9k prompt · its cache hit is counted when it ends"
    );
    assert_eq!(
        phase.cache_words(54),
        "reading a 261.9k prompt · hit counted when it ends"
    );
    assert_eq!(phase.cache_words(40), "a 261.9k prompt is being read");
    assert_eq!(phase.cache_words(24), "a prompt is being read");
    assert_eq!(phase.cache_words(18), "reading a prompt");
    assert_eq!(
        phase.generation_words(60).unwrap(),
        "no answer yet · first token in about 30s"
    );
    assert_eq!(
        phase.generation_words(30).unwrap(),
        "first token in about 30s"
    );
    assert_eq!(phase.generation_words(20).unwrap(), "no answer yet");
    assert_eq!(
        phase.prefill_words(80),
        "a 261.9k prompt is being read · the runtime reports no speed for it"
    );

    // No live prefill speed: no time to promise.
    let slow = Sample {
        llm_prefill_tps_live: false,
        ..sample.clone()
    };
    let phase = prompt_phase(&history, &slow).unwrap();
    assert_eq!(phase.left, None);
    assert_eq!(
        phase.generation_words(60).unwrap(),
        "no answer yet · a prompt is being read"
    );
    // Almost read.
    let nearly = PromptPhase {
        left: Some(0.4),
        ..phase
    };
    assert_eq!(
        nearly.generation_words(60).unwrap(),
        "no answer yet · first token in a moment"
    );

    // A prompt that waits for the model is not being read.
    let mut waiting = history.clone();
    let entry = waiting.entries.back_mut().unwrap();
    entry.still = 30.0;
    entry.timing.stalled = 30.0;
    let phase = prompt_phase(&waiting, &slow).unwrap();
    assert!(!phase.reading);
    assert_eq!(
        phase.cache_words(80),
        "a 261.9k prompt is waiting to be read · its cache hit is counted when it ends"
    );
    assert_eq!(
        phase.generation_words(60).unwrap(),
        "no answer yet · a prompt is waiting to be read"
    );
    assert_eq!(
        phase.prefill_words(80),
        "a 261.9k prompt is waiting to be read"
    );

    // Two prompts, and an answer beside them: the generation chart keeps
    // its own words, since an answer is being written.
    let mut second = usage("second", 9_000);
    second.prefilled = Some(10);
    second.observed_at = Some(at(200));
    let mut writer = usage("writer", 30_000);
    writer.output = Some(12);
    writer.observed_at = Some(at(200));
    let mut history = history;
    history.observe(&[second.clone(), writer.clone()]);
    let mut busy = sample.clone();
    busy.llm_requests.extend([second, writer]);
    let phase = prompt_phase(&history, &busy).unwrap();
    assert_eq!((phase.prompts, phase.answering, phase.size), (2, 1, None));
    assert_eq!(phase.left, None);
    assert_eq!(
        phase.cache_words(80),
        "2 prompts are being read · their cache hits are counted when they end"
    );
    assert_eq!(phase.generation_words(60), None);
    assert_eq!(
        phase.prefill_words(80),
        "2 prompts are being read · the runtime reports no speed for them"
    );

    // Nothing in the prompt phase, a queued request aside, or a stale
    // sample: the charts keep their idle words.
    let mut queued = usage("queued", 5_000);
    queued.queued = true;
    queued.prefilled = Some(0);
    let idle = Sample {
        llm_requests: vec![queued],
        ..sample.clone()
    };
    assert_eq!(prompt_phase(&history, &idle), None);
    let stale = Sample {
        llm_status: "stale".into(),
        ..sample
    };
    assert_eq!(prompt_phase(&history, &stale), None);
}

/// A chart sample, measured or absent.
fn point(value: Option<u64>) -> domain::ChartPoint {
    domain::ChartPoint {
        value,
        tone: if value.is_some() {
            domain::Tone::Green
        } else {
            domain::Tone::Muted
        },
        observed_at: SystemTime::now(),
        slowdown: None,
        split: None,
    }
}

/// The owner's event on the Overview at their terminal's size, at two
/// moments: while the 261.9k prompt is read, and two requests later. With
/// `MLXTOP_RENDER_DIR` set, both screens are written there.
#[test]
fn the_overview_agrees_with_itself_while_a_huge_prompt_is_read_and_after() {
    use crate::tests::{populate_dashboard_fixture, render_app, test_app};
    let keep = |name: &str, screen: &str| {
        if let Some(dir) = std::env::var_os("MLXTOP_RENDER_DIR") {
            std::fs::write(std::path::Path::new(&dir).join(name), screen).unwrap();
        }
    };
    let (history, sample) = max_prompt_event();
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    // The prompt has been read for minutes: the charts' windows hold no
    // answer and no cache count, only older ones.
    for (chart, value) in [
        (&mut app.collector.generation_history, 1_340),
        (&mut app.collector.cache_history, 96),
    ] {
        chart.clear();
        chart.push_back(point(Some(value)));
        chart.extend(std::iter::repeat_n(point(None), 300));
    }
    app.collector.generation_requests.clear();
    app.collector.prefill_history.clear();
    app.collector
        .prefill_history
        .extend(std::iter::repeat_n(point(Some(12_335)), 200));
    app.collector.request_history = history.clone();
    let current = &mut app.collector.current;
    current.correlation = Default::default();
    current.llm_provider = sample.llm_provider.clone();
    current.llm_model = sample.llm_model.clone();
    current.llm_status = sample.llm_status.clone();
    current.llm_observed_at = sample.llm_observed_at;
    current.llm_requests = sample.llm_requests.clone();
    current.llm_prefill_tps = sample.llm_prefill_tps;
    current.llm_prefill_tps_live = true;
    current.llm_generation_tps_live = false;
    current.llm_active_requests = Some(1);
    current.llm_waiting_requests = Some(0);
    let screen = render_app(&app, 166, 42);
    keep("prompt_load_reading_166x42.txt", &screen);
    // Unified requests card: the session's scale, the test prompt cut at the top.
    assert!(
        screen.contains("requests  0–60,000 tokens · ↑ above scale"),
        "{screen}"
    );
    assert!(!screen.contains("300,000"), "{screen}");
    assert!(screen.contains("261.9k▲"), "{screen}");
    // It opens a session of its own, so there is no previous to compare.
    assert!(
        screen.contains("225,280 / 261,889 tokens")
            && screen.contains("36,609 remaining · ETA 30s")
            && screen.matches("86%").count() == 1,
        "{screen}"
    );
    assert!(!screen.contains("(+392.3%)"), "{screen}");
    assert!(!screen.contains("cached unknown"), "{screen}");
    // The KV cache and generation charts say what is in hand, not that
    // nothing was read or sampled.
    assert!(
        screen.contains("a 261.9k prompt is being read")
            || screen.contains("reading a 261.9k prompt · hit counted when it ends"),
        "{screen}"
    );
    assert!(!screen.contains("No prompts read"), "{screen}");
    assert!(
        screen.contains("no answer yet · first token in about 30s"),
        "{screen}"
    );
    let generation = screen
        .lines()
        .position(|line| line.contains(" generation "))
        .unwrap();
    assert!(
        !screen
            .lines()
            .skip(generation)
            .take(8)
            .any(|line| line.contains("No samples in this window")),
        "{screen}"
    );

    // Two requests later: the session went on at 54.6k and 55.1k; the test
    // prompt is still among the bars, still cut, and the scale is still
    // the session's (55.1k rounds up to the next round top).
    let mut history = history;
    let mut big = sample.llm_requests[0].clone();
    big.prefilled = None;
    big.output = Some(304);
    big.observed_at = Some(at(240));
    history.observe(&[big]);
    let mut next = usage("a4", 54_564);
    next.output = Some(304);
    next.output_tps = Some(109.7);
    next.observed_at = Some(at(260));
    history.observe(&[next]);
    let mut latest = usage("a5", 55_145);
    latest.output = Some(120);
    latest.output_tps = Some(113.7);
    latest.observed_at = Some(at(300));
    history.observe(std::slice::from_ref(&latest));
    app.collector.request_history = history;
    app.collector
        .generation_history
        .extend(std::iter::repeat_n(point(Some(1_137)), 20));
    app.collector.cache_history.push_back(point(Some(99)));
    let current = &mut app.collector.current;
    current.llm_status = "generating".into();
    current.llm_observed_at = Some(at(300));
    current.llm_requests = vec![latest];
    current.llm_generation_tps = Some(113.7);
    current.llm_generation_tps_live = true;
    current.llm_prefill_tps_live = false;
    let screen = render_app(&app, 166, 42);
    keep("prompt_load_after_166x42.txt", &screen);
    assert!(
        screen.contains("requests  0–80,000 tokens · ↑ above scale"),
        "{screen}"
    );
    assert!(!screen.contains("300,000"), "{screen}");
    for size in ["53.2k", "261.9k", "54.6k", "55.1k▲"] {
        assert!(screen.contains(size), "missing {size}\n{screen}");
    }
    assert!(!screen.contains("is being read"), "{screen}");
    assert!(!screen.contains("no answer yet"), "{screen}");
}

#[test]
fn a_running_request_with_no_count_yet_awaits_its_size() {
    // Through `mlxtop proxy` the engine counts a prompt when the answer
    // ends: until then its size is not zero, it is not known.
    let mut running = usage("proxied", 0);
    running.output = Some(40);
    assert!(pending_size(&running));
    running.completed = true;
    assert!(!pending_size(&running));
    assert!(!pending_size(&usage("sized", 10)));
}

#[test]
fn overview_summarizes_only_the_eight_bars_ending_at_the_selected_request() {
    let mut history = History::default();
    for i in 1..=12 {
        let mut request = usage(&format!("r{i}"), i * 1000);
        request.completed = true;
        request.cached = Some(1000);
        request.output = Some(i);
        request.output_tps = (i != 12).then_some(i as f64 * 10.0);
        history.observe(&[request]);
    }
    let render = |history: &History, scroll, expanded, height| {
        crate::tests::render_view(166, height, |frame| {
            draw_unified(
                frame,
                frame.area(),
                history,
                &Default::default(),
                &Sample::default(),
                scroll,
                1,
                None,
                expanded,
                None,
            );
        })
    };
    let compact = render(&history, 0, false, 8);
    assert!(
        compact.contains("8 requests shown") && compact.contains("68.0k"),
        "{compact}"
    );
    let screen = render(&history, 0, false, 10);
    if let Some(dir) = std::env::var_os("MLXTOP_RENDER_DIR") {
        std::fs::write(std::path::Path::new(&dir).join("requests.txt"), &screen).unwrap();
    }
    let text = screen.split_whitespace().collect::<Vec<_>>().join(" ");
    for label in [
        "8 requests shown",
        "prompt tokens 68.0k",
        "cached 12%",
        "computed 60.0k",
        "output tokens 68",
        "median tok/s 80.0",
        "110.0 —",
        "5.0k 6.0k",
        "12.0k▲",
    ] {
        assert!(text.contains(label), "missing {label}\n{screen}");
    }
    assert!(!screen.contains("4.0k "), "{screen}");
    let older = render(&history, 1, false, 10);
    assert!(
        older.contains("60.0k") && older.contains("11.0k▲") && !older.contains("12.0k▲"),
        "{older}"
    );
    let expanded = render(&history, 0, true, 10);
    assert!(
        expanded.contains("4.0k ") && !expanded.contains("requests shown"),
        "{expanded}"
    );

    history.entries.back_mut().unwrap().usage.cached = None;
    let partial = render(&history, 0, false, 10);
    let text = partial.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        !text.contains("cached —")
            && !text.contains("computed —")
            && !text.contains("cached 12%")
            && text.contains("median tok/s 80.0"),
        "{partial}"
    );
}

#[test]
fn reading_progress_occupies_the_prompt_column_even_above_scale() {
    let mut req = usage("reading", 32_000);
    req.cached = Some(8_000);
    req.prefilled = Some(20_000);
    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(3, 4)).unwrap();
    for ceiling in [32_000, 10_000] {
        terminal
            .draw(|f| draw_bar(f, f.area(), &req, true, ceiling))
            .unwrap();
        let b = terminal.backend().buffer();
        assert_eq!(b[(0, 3)].bg, GREEN);
        assert_eq!(b[(0, 2)].bg, CYAN);
        assert_eq!(b[(0, 1)].symbol(), "▄");
        assert_eq!(b[(0, 0)].symbol(), "░");
        assert_eq!(b[(1, 0)].symbol() == "↑", ceiling < req.prompt);
    }
    // Historical prefill counters do not imply a request is still running.
    terminal
        .draw(|f| draw_bar(f, f.area(), &req, false, 32_000))
        .unwrap();
    assert_eq!(terminal.backend().buffer()[(0, 0)].bg, BLUE);
}

#[test]
fn every_catalogue_or_inventory_only_engine_suggests_its_own_proxy() {
    use crate::tests::{render_app, test_app};
    let mut seen = 0;
    for driver in crate::provider_registry::PROVIDERS
        .iter()
        .filter(|p| p.proxy_eligible)
    {
        let mut app = test_app(0);
        let s = &mut app.collector.current;
        s.llm_provider = driver.canonical.into();
        s.llm_model = "test".into();
        s.llm_source = domain::TelemetrySource::Live;
        s.llm_status = "available".into();
        let page = render_app(&app, 126, 38);
        assert!(
            page.contains(&format!("mlxtop proxy {}", driver.choice)),
            "{}\n{page}",
            driver.canonical
        );
        app.collector.current.llm_active_requests = Some(0);
        let page = render_app(&app, 126, 38);
        assert!(!page.contains("mlxtop proxy"), "{page}");
        seen += 1;
    }
    assert_eq!(seen, 7);
}
