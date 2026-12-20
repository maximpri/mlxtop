// SPDX-License-Identifier: MIT
//! The digest on terminals too small for charts, the header strip without
//! session statuses, and the default row heights from forty rows.
use super::*;
use crate::digest::{DASHBOARD_MIN_HEIGHT, DASHBOARD_MIN_WIDTH};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};

/// Five agent sessions on one server, as the owner runs them: B and D
/// answering, C reading its prompt, A and E between requests. Memory as on
/// the owner's Mac Studio; the Apple GPU's power; a few Journal rows.
fn five_sessions() -> App {
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    app.collector.request_history = Default::default();
    app.collector.operator_history = Default::default();
    let mut base = app.collector.current.clone();
    base.llm_status = "prefilling".into();
    base.llm_waiting_requests = Some(0);
    base.llm_generation_tps_live = true;
    let answering = |id: &str, prompt: u64, tps: f64| RequestUsage {
        provider: base.llm_provider.clone(),
        model: base.llm_model.clone(),
        id: id.into(),
        prompt,
        output: Some(120),
        output_tps: Some(tps),
        ..RequestUsage::default()
    };
    let reading = |id: &str, prompt: u64, done: u64| RequestUsage {
        provider: base.llm_provider.clone(),
        model: base.llm_model.clone(),
        id: id.into(),
        prompt,
        prefilled: Some(done),
        ..RequestUsage::default()
    };
    // Each conversation opens below every one before it, so each is a
    // session of its own; then each continues its own context.
    let mut steps: Vec<Vec<RequestUsage>> = Vec::new();
    for (id, prompt) in [
        ("a1", 90_000),
        ("b1", 50_000),
        ("c1", 42_000),
        ("d1", 39_000),
        ("e1", 33_000),
        ("a2", 91_200),
        ("e2", 34_200),
    ] {
        steps.extend((0..3).map(|_| vec![answering(id, prompt, 110.0)]));
    }
    steps
        .extend((0..8).map(|_| vec![answering("b2", 52_000, 56.0), answering("d2", 40_300, 57.0)]));
    steps.extend((0..12).map(|_| {
        vec![
            answering("b2", 52_000, 56.0),
            answering("d2", 40_300, 57.0),
            reading("c2", 43_900, 41_700),
        ]
    }));
    let mut collector = crate::collector::Collector::with_host(
        600,
        offline_config(),
        Box::new(FakeHost::default()),
        Platform::MacOs,
        None,
    );
    let start = SystemTime::now() - Duration::from_secs(steps.len() as u64);
    let mut previous: Option<Sample> = None;
    let mut speeds = VecDeque::new();
    for (second, requests) in steps.into_iter().enumerate() {
        let mut sample = base.clone();
        let at = start + Duration::from_secs(second as u64);
        sample.llm_observed_at = Some(at);
        sample.llm_active_requests = Some(requests.len() as u64);
        speeds.push_back(
            requests
                .iter()
                .filter(|r| r.prefilled.is_none())
                .map(|r| (r.id.clone(), (r.output_tps.unwrap_or(0.0) * 10.0) as u64))
                .collect::<Vec<_>>(),
        );
        sample.llm_requests = requests
            .into_iter()
            .map(|mut request| {
                request.observed_at = Some(at);
                request
            })
            .collect();
        collector.record_journal_events(previous.as_ref(), &sample);
        previous = Some(sample);
    }
    app.collector.request_history = collector.view.request_history.clone();
    app.collector.operator_history = collector.view.operator_history.clone();
    app.collector.generation_requests = speeds;
    let mut current = previous.unwrap();
    current.llm_generation_tps = Some(113.8);
    // The owner's Mac Studio: 36 GiB, the GPU at 25.8 of a 32.0 GiB limit.
    let gib = |tenths: u64| tenths * (1 << 30) / 10;
    current.total_memory = gib(360);
    current.wired = gib(258) + gib(16);
    current.gpu_in_use = Some(gib(258));
    current.anonymous = gib(26);
    current.compressor = gib(22);
    current.file_backed = gib(23);
    current.metal.resource_limit = Some(gib(320));
    current.gpu_util = Some(87);
    app.collector.current = current;
    app.collector.gpu_history = (0..120)
        .map(|second| {
            let busy = if second % 9 < 6 { 100 } else { 52 };
            ChartPoint::new(
                Some(busy),
                ChartMetric::Gpu.tone(busy, Thresholds::default()),
            )
        })
        .chain([ChartPoint::new(
            Some(87),
            ChartMetric::Gpu.tone(87, Thresholds::default()),
        )])
        .collect();
    app.collector.gpu_power_history = (0..120)
        .map(|second| ChartPoint::new(Some(30_000 + (second % 7) * 1_000), Tone::Blue))
        .collect();
    app.collector.generation_history = (0..120)
        .map(|second| ChartPoint::new(Some(900 + (second % 11) * 40), Tone::Green))
        .chain([ChartPoint::new(Some(1_138), Tone::Green)])
        .collect();
    // The runtime's own disk traffic, so the KV cache column has its
    // runtime disk chart.
    app.collector.disk_history = (0..120)
        .map(|second| {
            let mut point =
                ChartPoint::new(Some(if second % 3 == 0 { 40 * MIB } else { 0 }), Tone::Cyan);
            point.split = Some(crate::domain::Split {
                lower: point.value.unwrap_or(0),
                lower_tone: Tone::Cyan,
                upper_tone: Tone::Cyan,
                table: 0,
            });
            point
        })
        .collect();
    app.collector.current.disk.read = Some(40 * MIB);
    app.collector.current.disk.write = Some(0);
    app.collector.signals.clear();
    for (time, state, summary, tone) in [
        (
            "21:43:17",
            "MODEL LOAD",
            "Qwen4-35B-A3B loaded in 14s",
            Tone::Cyan,
        ),
        (
            "21:43:21",
            "DONE",
            "A·146 91.2k prompt · 833 out                    prompt 49s → answer 10s",
            Tone::Cyan,
        ),
        (
            "21:43:26",
            "SLOWDOWN",
            "gen ↓62.0% (125.0→47.5 tok/s) · disk read 258.8 MiB/s",
            Tone::Red,
        ),
    ] {
        app.collector.signals.push_back(SignalEvent {
            time: time.into(),
            recorded_at: SystemTime::now(),
            kind: EventKind::from_state(state),
            state: state.into(),
            summary: summary.into(),
            tone,
            preview: true,
            conversation: None,
            request: None,
        });
    }
    app
}

/// The rows of a render, as the terminal shows them.
fn rows(screen: &str) -> Vec<&str> {
    screen.lines().collect()
}

/// Writes `screen` under `MLXTOP_RENDER_DIR` when it is set, so a person
/// can look at what the tests assert.
fn keep(name: &str, screen: &str) {
    if let Some(dir) = std::env::var_os("MLXTOP_RENDER_DIR") {
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(name), screen).unwrap();
    }
}

fn press(app: &mut App, code: KeyCode) {
    app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
}

#[test]
fn a_terminal_one_row_short_of_24_keeps_its_charts() {
    // The owner's 81×23, and an 80×24 terminal under a tmux status line:
    // the dashboard, not a refusal and not the digest.
    let app = five_sessions();
    for (width, height) in [
        (81, 23),
        (80, 23),
        (DASHBOARD_MIN_WIDTH, DASHBOARD_MIN_HEIGHT),
    ] {
        let screen = render_app(&app, width, height);
        keep(&format!("five_sessions_{width}x{height}.txt"), &screen);
        assert!(!app.compact.get(), "{width}x{height}");
        assert!(!screen.contains("needs at least"), "{screen}");
        for panel in [" memory", " KV cache", " paging", "requests"] {
            assert!(
                screen.contains(panel),
                "no {panel} at {width}x{height}: {screen}"
            );
        }
        // Every chart keeps the rows its row was designed down to, and
        // none runs under the keys.
        let regions = app.charts.regions.borrow().clone();
        for (chart, area) in &regions {
            let floor = match chart {
                Chart::Memory | Chart::Cache | Chart::Paging => 6,
                Chart::Prompt | Chart::Queue => 7,
                _ => 4,
            };
            assert!(
                area.height >= floor,
                "{chart:?} {area:?} at {width}x{height}"
            );
            assert!(
                area.bottom() < height,
                "{chart:?} over the keys at {height}"
            );
        }
    }
    // Every view and overlay draws at that size.
    for tab in 0..4 {
        let mut app = five_sessions();
        app.tab = tab;
        render_app(&app, DASHBOARD_MIN_WIDTH, DASHBOARD_MIN_HEIGHT);
        app.help = true;
        assert!(render_app(&app, DASHBOARD_MIN_WIDTH, DASHBOARD_MIN_HEIGHT).contains("help"));
        app.help = false;
        app.diagnostics_open = true;
        render_app(&app, DASHBOARD_MIN_WIDTH, DASHBOARD_MIN_HEIGHT);
        app.diagnostics_open = false;
        app.summary_open = true;
        render_app(&app, DASHBOARD_MIN_WIDTH, DASHBOARD_MIN_HEIGHT);
    }
}

#[test]
fn below_the_dashboards_size_the_digest_says_what_matters() {
    let app = five_sessions();
    let screen = render_app(&app, 81, 21);
    keep("digest_81x21.txt", &screen);
    assert!(app.compact.get());
    assert!(!screen.contains("needs at least"), "{screen}");
    let lines = rows(&screen);
    // The verdict leads, then the speeds with each session's own.
    assert!(lines[0].contains("Waiting for first token"), "{screen}");
    let speeds = lines
        .iter()
        .position(|line| line.contains("gen live 113.8 tok/s"))
        .unwrap_or_else(|| panic!("no speeds\n{screen}"));
    assert!(
        lines[speeds].contains("#8 56") && lines[speeds].contains("#9 57"),
        "{}",
        lines[speeds]
    );
    // A line per session, in letter order, each saying what it is doing.
    let conversation = |letter: &str| {
        lines
            .iter()
            .position(|line| line.trim_start().starts_with(&format!("{letter} ")))
            .unwrap_or_else(|| panic!("no session {letter}\n{screen}"))
    };
    let (a, b, c, d, e) = (
        conversation("A"),
        conversation("B"),
        conversation("C"),
        conversation("D"),
        conversation("E"),
    );
    assert!(speeds < a && a < b && b < c && c < d && d < e, "{screen}");
    assert!(lines[a].contains("91.2k idle"), "{screen}");
    assert!(lines[b].contains("52.0k answering 56 tok/s"), "{screen}");
    assert!(lines[c].contains("43.9k waiting"), "{screen}");
    assert!(lines[d].contains("40.3k answering 57 tok/s"), "{screen}");
    // Memory as the panel's headline says it, then the GPU, cache, paging.
    let memory = lines
        .iter()
        .position(|line| line.contains("memory 3.8 GiB for models before swapping"))
        .unwrap_or_else(|| panic!("no memory line\n{screen}"));
    assert!(lines[memory].contains("pressure normal"), "{screen}");
    assert!(e < memory, "{screen}");
    assert!(lines[memory + 1].contains("GPU 87%"), "{screen}");
    assert!(lines[memory + 1].contains("30 W"), "{screen}");
    assert!(lines[memory + 1].contains("memory not tight"), "{screen}");
    // From 14 rows, small histories of generation and the GPU, abreast.
    let chart = lines
        .iter()
        .position(|line| line.trim_start().starts_with("gen ") && line.contains("GPU"))
        .unwrap_or_else(|| panic!("no small histories\n{screen}"));
    assert!(chart > memory + 1, "{screen}");
    // Then the newest Journal rows, newest first.
    let slowdown = lines
        .iter()
        .position(|line| line.contains("21:43:26 SLOWDOWN"))
        .unwrap_or_else(|| panic!("no Journal rows\n{screen}"));
    assert!(slowdown > chart, "{screen}");
    assert!(lines[slowdown + 1].contains("21:43:21 DONE"), "{screen}");
    // The last row: the keys that act here, the size charts need, and
    // what runs.
    let last = lines[20];
    assert!(last.contains("q quit · Space pause"), "{screen}");
    assert!(
        last.contains(&format!(
            "charts from {DASHBOARD_MIN_WIDTH}×{DASHBOARD_MIN_HEIGHT}"
        )),
        "{screen}"
    );
    assert!(
        last.trim_end().ends_with("oMLX · Qwen3.8-27B-oQ4e-mtp"),
        "{screen}"
    );
}

#[test]
fn the_digest_keeps_the_most_important_lines_as_the_terminal_shrinks() {
    let app = five_sessions();
    let screen = render_app(&app, 60, 16);
    keep("digest_60x16.txt", &screen);
    for wanted in [
        "Waiting for first token",
        "gen live 113.8 tok/s",
        "B 52.0k answering 56 tok/s",
        "C 43.9k waiting",
        "memory 3.8 GiB for models before swapping",
        "GPU 87%",
        "q quit",
    ] {
        assert!(screen.contains(wanted), "missing {wanted}\n{screen}");
    }
    // 40×10: every session still has its line; the advice, the small
    // histories and the Journal have given way.
    let screen = render_app(&app, 40, 10);
    keep("digest_40x10.txt", &screen);
    let lines = rows(&screen);
    assert!(lines[0].contains("Waiting for first token"), "{screen}");
    for letter in ["A", "B", "C", "D", "E"] {
        assert!(
            lines
                .iter()
                .any(|line| line.trim_start().starts_with(&format!("{letter} "))),
            "no session {letter}\n{screen}"
        );
    }
    assert!(
        screen.contains("memory 3.8 GiB before swapping"),
        "{screen}"
    );
    assert!(screen.contains("GPU 87%"), "{screen}");
    assert!(!screen.contains("SLOWDOWN"), "{screen}");
    assert!(lines[9].contains("q quit"), "{screen}");
    // 30×6: one row for the sessions, so their counts.
    let screen = render_app(&app, 30, 6);
    keep("digest_30x6.txt", &screen);
    let lines = rows(&screen);
    assert!(lines[0].contains("Waiting for first token"), "{screen}");
    assert!(lines[1].contains("gen live 113.8 tok/s"), "{screen}");
    assert!(lines[2].contains("5 sessions · 1 waiting"), "{screen}");
    assert!(lines[3].contains("3.8 GiB before swapping"), "{screen}");
    assert!(lines[4].contains("GPU 87%"), "{screen}");
    assert!(lines[5].contains("q quit"), "{screen}");
    // Smaller still: the verdict alone.
    let screen = render_app(&app, 29, 5);
    let lines = rows(&screen);
    assert!(lines[0].contains("Waiting for first token"), "{screen}");
    assert!(
        lines[1..].iter().all(|line| line.trim().is_empty()),
        "{screen}"
    );
}

#[test]
fn the_digest_never_panics_or_runs_a_line_past_the_width() {
    let loaded = five_sessions();
    let empty = test_app(0);
    for app in [&loaded, &empty] {
        for width in (1..=100).step_by(3) {
            for height in 1..DASHBOARD_MIN_HEIGHT {
                let screen = render_app(app, width, height);
                assert_eq!(rows(&screen).len(), usize::from(height));
            }
        }
        for height in 1..=40 {
            render_app(app, 71, height);
        }
    }
    // No runtime, nothing measured: the verdict and what the host has.
    let screen = render_app(&empty, 60, 12);
    keep("digest_empty_60x12.txt", &screen);
    assert!(screen.contains("q quit"), "{screen}");
    assert!(!screen.contains("session"), "{screen}");
}

#[test]
fn the_digest_acts_on_pause_quit_and_help_and_on_nothing_it_cannot_show() {
    let mut app = five_sessions();
    render_app(&app, 60, 16);
    assert!(app.compact.get());
    // Pausing shows: the verdict and the key's label say so.
    press(&mut app, KeyCode::Char(' '));
    assert!(app.paused);
    let screen = render_app(&app, 60, 16);
    assert!(screen.contains("PAUSED"), "{screen}");
    assert!(screen.contains("Space resume"), "{screen}");
    press(&mut app, KeyCode::Char('p'));
    assert!(!app.paused);
    // Help lists the keys that act here; the same key closes it.
    press(&mut app, KeyCode::Char('?'));
    let screen = render_app(&app, 60, 16);
    assert!(screen.contains("help"), "{screen}");
    assert!(screen.contains("pause or resume"), "{screen}");
    press(&mut app, KeyCode::Char('?'));
    assert!(!render_app(&app, 60, 16).contains("pause or resume"));
    // A key whose effect the digest cannot show does nothing: no view
    // change, no reset prompt, no zoom from the wheel.
    press(&mut app, KeyCode::Char('2'));
    press(&mut app, KeyCode::Char('r'));
    assert_eq!(app.tab, 0);
    assert!(!app.reset_prompt);
    let zoom = app.charts.zoom(Chart::Generation);
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::ScrollUp,
        column: 5,
        row: 5,
        modifiers: KeyModifiers::NONE,
    });
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 5,
        row: 5,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(app.charts.zoom(Chart::Generation), zoom);
    // Quitting asks first with Esc, at once with q.
    press(&mut app, KeyCode::Esc);
    assert!(app.quit_prompt);
    assert!(render_app(&app, 60, 16).contains("quit mlxtop?"));
    press(&mut app, KeyCode::Char('n'));
    press(&mut app, KeyCode::Char('q'));
    assert!(app.quit);
}

#[test]
fn the_digest_is_every_view_below_the_dashboards_size() {
    for tab in 0..4 {
        let mut app = five_sessions();
        app.tab = tab;
        let screen = render_app(&app, 71, 30);
        assert!(
            screen.contains("gen live 113.8 tok/s"),
            "tab {tab}\n{screen}"
        );
        assert!(screen.contains("q quit"), "tab {tab}\n{screen}");
    }
    // At the dashboard's size the charts come back.
    let app = five_sessions();
    let screen = render_app(&app, DASHBOARD_MIN_WIDTH, DASHBOARD_MIN_HEIGHT);
    assert!(screen.contains(" memory"), "{screen}");
    assert!(!app.compact.get());
}

#[test]
fn a_key_in_the_digest_never_acts_on_the_view_hidden_under_it() {
    // Settings was open when the terminal shrank: Space pauses, as the
    // digest's last row says, and toggles no setting; Enter edits nothing.
    let mut app = five_sessions();
    app.tab = 4;
    render_app(&app, 60, 16);
    let alarms = app.alarms;
    press(&mut app, KeyCode::Char(' '));
    press(&mut app, KeyCode::Enter);
    assert!(app.paused);
    assert_eq!(app.alarms, alarms);
    assert!(app.settings.editing.is_none());
    // A process filter was being typed: q quits, it is not typed into it.
    let mut app = five_sessions();
    app.tab = 1;
    app.top_filtering = true;
    render_app(&app, 60, 16);
    press(&mut app, KeyCode::Char('x'));
    assert!(app.top_filter.is_empty());
    press(&mut app, KeyCode::Char('Q'));
    assert!(app.quit);
    // Diagnostics was open: the digest shows none, and Space still pauses.
    let mut app = five_sessions();
    app.diagnostics_open = true;
    render_app(&app, 60, 16);
    press(&mut app, KeyCode::Char('p'));
    assert!(app.paused && !app.diagnostics_open);
}

#[test]
fn a_critical_alarm_leads_the_digest_and_a_acknowledges_it() {
    let mut app = five_sessions();
    app.alert = Some(crate::app::ActiveAlert {
        state: "MEMORY BOTTLENECK".into(),
        summary: "swap 48 MiB/s".into(),
        time: "21:44:02".into(),
    });
    let screen = render_app(&app, 60, 16);
    keep("digest_alarm_60x16.txt", &screen);
    let lines = rows(&screen);
    assert!(
        lines[0].contains("⚠ MEMORY BOTTLENECK swap 48 MiB/s · a acknowledge"),
        "{screen}"
    );
    // The speeds follow at once: the alarm takes the advice's row.
    assert!(lines[1].contains("gen live 113.8 tok/s"), "{screen}");
    // Narrow, the alarm keeps its name and its key.
    let narrow = render_app(&app, 40, 10);
    assert!(
        rows(&narrow)[0].contains("⚠ MEMORY BOTTLENECK · a acknowledge"),
        "{narrow}"
    );
    press(&mut app, KeyCode::Char('a'));
    assert!(app.alert.is_none());
    assert!(rows(&render_app(&app, 60, 16))[0].contains("Waiting for first token"));
}

#[test]
fn the_cards_table_raises_the_dashboards_minimum_where_cards_are_read() {
    let mut app = test_app(0);
    assert_eq!(
        app.dashboard_minimum(),
        (DASHBOARD_MIN_WIDTH, DASHBOARD_MIN_HEIGHT)
    );
    assert_eq!((DASHBOARD_MIN_WIDTH, DASHBOARD_MIN_HEIGHT), (72, 22));
    app.collector.current.gpus = crate::gpu::parse("0, GPU-s, NVIDIA GB10, 42, [N/A], [N/A], 51\n");
    // Cards are read on Linux and Windows only; a Mac has no table.
    let rows = if app.collector.current.has_discrete_gpus() {
        crate::digest::DASHBOARD_MIN_HEIGHT_CARDS
    } else {
        DASHBOARD_MIN_HEIGHT
    };
    assert_eq!(app.dashboard_minimum(), (DASHBOARD_MIN_WIDTH, rows));
    assert!(app.too_small_for_charts(Rect::new(0, 0, 71, 40)));
    assert!(app.too_small_for_charts(Rect::new(0, 0, 100, rows - 1)));
    assert!(!app.too_small_for_charts(Rect::new(0, 0, 72, rows)));
}

#[test]
fn a_stopped_sampler_is_the_digests_verdict() {
    let mut app = five_sessions();
    app.sampler_disconnected = true;
    let screen = render_app(&app, 60, 16);
    assert!(
        rows(&screen)[0].contains("✖ Sampling stopped · restart mlxtop"),
        "{screen}"
    );
    // The verdict alone, on a terminal too small for anything else.
    let tiny = render_app(&app, 24, 3);
    assert!(rows(&tiny)[0].contains("✖ Sampling stopped"), "{tiny}");
}

#[test]
fn the_header_names_no_session_and_keeps_the_machine() {
    let app = five_sessions();
    let screen = render_app(&app, 180, 43);
    keep("five_sessions_180x43.txt", &screen);
    let header = rows(&screen)[1];
    assert!(
        header.contains("prefilling + generating · live"),
        "{header}"
    );
    for word in ["answering", "reading", "52.0k", "40.3k"] {
        assert!(!header.contains(word), "{word} in the header: {header}");
    }
    for fact in ["Apple M4 Max", "32 GPU cores", "410 GB/s", "thermal ok"] {
        assert!(header.contains(fact), "missing {fact}: {header}");
    }
    // The unified requests card lists active requests without cluttering the header.
    assert!(screen.contains("requests"), "{screen}");
    // One request in the server: its own counts, as before.
    let mut one = test_app(0);
    populate_dashboard_fixture(&mut one);
    one.collector.request_history = Default::default();
    let sample = &mut one.collector.current;
    sample.llm_prompt_tokens = Some(63_900);
    sample.llm_output_tokens = Some(146);
    sample.llm_requests.truncate(1);
    let header = render_app(&one, 180, 43);
    let header = rows(&header)[1];
    assert!(header.contains("prompt 63.9k · out 146"), "{header}");
    // Two in the server: nobody's counts.
    let mut two = test_app(0);
    populate_dashboard_fixture(&mut two);
    two.collector.request_history = Default::default();
    let sample = &mut two.collector.current;
    sample.llm_prompt_tokens = Some(63_900);
    sample.llm_output_tokens = Some(146);
    let mut second = sample.llm_requests.first().cloned().unwrap_or_default();
    second.id = "second".into();
    second.completed = false;
    if sample.llm_requests.is_empty() {
        let mut first = second.clone();
        first.id = "first".into();
        sample.llm_requests.push(first);
    }
    sample.llm_requests[0].completed = false;
    sample.llm_requests.push(second);
    let header = render_app(&two, 180, 43);
    let header = rows(&header)[1];
    assert!(!header.contains("prompt 63.9k"), "{header}");
    assert!(header.contains("Apple M4 Max"), "{header}");
}

#[test]
fn the_footer_names_the_paging_panel_paging() {
    let mut app = five_sessions();
    app.charts.focused = Chart::Paging;
    let screen = render_app(&app, 180, 43);
    let footer = rows(&screen)[42];
    assert!(footer.trim_start().starts_with("paging · 1×"), "{footer}");
    assert_eq!(Chart::Paging.label(), "paging");
}

/// The four rows' heights as drawn at `height` terminal rows.
fn drawn_rows(app: &App, height: u16) -> [u16; 4] {
    render_app(app, 180, height);
    app.charts
        .geometry
        .get()
        .rows
        .expect("the full layout was drawn")
        .map(|row| row.height)
}

#[test]
fn from_forty_rows_the_host_row_keeps_both_stacked_charts() {
    let app = five_sessions();
    assert!(
        app.shows_runtime_disk(),
        "the fixture has runtime disk traffic"
    );
    for height in 40..=60 {
        let [host, requests, throughput, journal] = drawn_rows(&app, height);
        assert!(host >= 11, "host {host} at {height} rows");
        assert!(throughput >= 8, "throughput {throughput} at {height} rows");
        assert!(requests >= 9 && journal >= 4, "at {height} rows");
        // 2 rows of tabs and keys, 3 of runtime strip and verdict.
        assert_eq!(host + requests + throughput + journal, height - 5);
        // Both stacked charts in the KV cache column, five rows or more each.
        let regions = app.charts.regions.borrow().clone();
        let region = |chart| {
            regions
                .iter()
                .find(|(id, _)| *id == chart)
                .unwrap_or_else(|| panic!("{chart:?} not drawn at {height} rows"))
                .1
        };
        let (cache, disk) = (region(Chart::Cache), region(Chart::RuntimeDisk));
        assert!(cache.height >= 5 && disk.height >= 5, "at {height} rows");
    }
    // 40 and 41 rows held ten; the row comes from the Journal, then from
    // prompt load, never from throughput.
    assert_eq!(drawn_rows(&app, 40), [11, 9, 10, 5]);
    assert_eq!(drawn_rows(&app, 41), [11, 9, 10, 6]);
    // The owner's 42 and 43 rows are as they were.
    assert_eq!(drawn_rows(&app, 42), [11, 10, 10, 6]);
    assert_eq!(drawn_rows(&app, 43), [11, 10, 11, 6]);
    // The rule itself, and that a compact terminal keeps its own rows.
    assert_eq!(
        crate::ui::default_rows(35, false, false, true),
        [11, 9, 10, 5]
    );
    assert_eq!(
        crate::ui::default_rows(34, false, false, true),
        [10, 9, 9, 6]
    );
    // Before the first request the host row keeps what prompt load leaves.
    assert_eq!(
        crate::ui::default_rows(35, false, false, false),
        [13, 7, 10, 5]
    );
    assert_eq!(crate::ui::default_rows(19, true, false, true), [7, 7, 5, 0]);
}

#[test]
fn a_saved_arrangement_still_wins_over_the_held_host_row() {
    let app = five_sessions();
    // The owner's screenshot: the host row dragged to nine of 37 rows.
    app.charts
        .arrangement
        .set(crate::overview_layout::Arrangement {
            rows: Some([9.0, 12.0, 10.0, 6.0]),
            ..Default::default()
        });
    assert_eq!(drawn_rows(&app, 42), [9, 12, 10, 6]);
}

#[test]
fn the_overview_renders_at_the_sizes_people_use() {
    let app = five_sessions();
    for (width, height) in [(100, 30), (120, 40), (180, 43)] {
        let screen = render_app(&app, width, height);
        keep(&format!("five_sessions_{width}x{height}.txt"), &screen);
        assert!(screen.contains(" memory"), "{width}x{height}\n{screen}");
        assert!(screen.contains("requests"), "{width}x{height}\n{screen}");
    }
}

#[test]
fn engine_activity_preserves_the_compact_charts() {
    let mut app = five_sessions();
    for (width, height) in [(60, 14), (54, 18)] {
        for batch in [None, Some(2.0)] {
            app.collector.current.llm_extras.decode_batch_width = batch;
            let screen = render_app(&app, width, height);
            assert!(
                screen.contains("114/s") && screen.contains("87%  "),
                "{screen}"
            );
        }
    }
}
