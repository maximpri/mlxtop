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
        !narrow.contains("│prompt") && !narrow.contains("│tok/s") && narrow.contains("54.5k▲"),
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
        ["prompt", "A", "41.8k", "A", "50.2k", "B", "46.4k", "+3", "awaiting", "size▲"],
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
        let line = output_summary(&history.entries[0], true, &Sample::default(), 90).to_string();
        assert!(line.contains("last 0.0 tok/s · 20s old"), "{line}");
    }
    request.model = "another-model".into();
    request.output_tps = None;
    history.observe(&[request]);
    assert!(
        output_summary(&history.entries[1], true, &Sample::default(), 90)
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
    // A different runtime is not comparable, and the first request has nothing
    // before it: no line rather than a placeholder.
    let mut other = usage("other", 20055);
    other.model = "different".into();
    assert_eq!(compact_comparison(&other, history.entries.back(), None), "");
    assert_eq!(compact_comparison(&other, None, None), "");
    history.observe(&[usage("zero", 0)]);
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
    let summary = size_summary(&history, 3, 100).to_string();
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
        size_summary(&history, 5, 100).to_string(),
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
                BLUE,
                TREND_CEILING,
            );
            draw_bar(
                frame,
                Rect::new(82, 3, 1, 3),
                &history.entries[1].usage,
                BLUE,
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
            assert!(text.contains(label), "missing {label} at {width}x{height}");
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
    history.observe(&[
        usage("zero", 0),
        usage("small", 12_000),
        usage("overflow", 100_000),
    ]);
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
        ["prompt", "0", "A", "12.0k", "B", "100.0k▲"]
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
        .draw(|f| draw_bar(f, f.area(), &request, BLUE, TREND_CEILING))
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
    for color in [BLUE, CYAN, GREEN] {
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
                // Sizes sit above the rows kept for generation speed and
                // generated tokens, which stay blank while no request has
                // generated any.
                let labels: String = (1..width - 1).map(|x| buffer[(x, 8)].symbol()).collect();
                assert!(labels.trim_end().ends_with("2.9k▲"));
                assert!((1..width - 1)
                    .all(|x| buffer[(x, 9)].symbol() == " " && buffer[(x, 10)].symbol() == " "));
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
    assert!(screen.contains('░'), "a queued bar is hatched\n{screen}");
    let running = render(1);
    assert!(running.contains("1,024 tokens · live"), "{running}");
    // Selecting the running one shows the history up to it: solid, no hatch.
    assert!(!running.contains('░'), "{running}");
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
    assert!(wide.contains('█'), "a progress bar\n{wide}");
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
    let mut seen = usage("seen", 40_000);
    seen.cached = Some(16_000);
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
    assert!(text.contains("█ unknown"), "{text}");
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
    assert!(
        screen.contains("Δ +692 (+8.2%) vs previous in B"),
        "{screen}"
    );
    assert!(!screen.contains("54,855"), "{screen}");
}
