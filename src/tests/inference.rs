// SPDX-License-Identifier: MIT
use super::*;
use crate::chart_render::{timeline::stats, RenderPoint};
use crate::domain::Tone;
use crate::{
    collector::Collector,
    host::Platform,
    test_support::{offline_config, FakeHost},
    tests::{render_app, test_app},
};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

fn fixture(target: Platform, end: u64) -> App {
    fleet_fixture(target, end, "2x5090,1xh100")
}
fn fleet_fixture(target: Platform, end: u64, spec: &str) -> App {
    let mut c = Collector::with_host(
        60,
        offline_config(),
        Box::new(FakeHost::default()),
        target,
        None,
    );
    let cards = crate::simulation::parse(&mut vec!["--simulate-nvidia".into(), spec.into()])
        .unwrap()
        .unwrap();
    for t in 1..=end {
        let mut sample = crate::simulation::sample(&cards, t, target, Default::default());
        sample.ts = Some(t * 1000);
        c.observe(sample);
    }
    let mut app = test_app(0);
    app.collector = c.view;
    app
}

fn key(app: &mut App, c: char) {
    app.handle_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
}

#[test]
fn shared_inference_axis_is_pinned_to_a_poll_and_released_by_space() {
    let mut app = fixture(Platform::Linux, 20);
    let s = render_app(&app, 166, 42);
    for text in [
        "GPU 0 96% vs GPU 2 50%",
        "46 pp spread",
        "1792 GB/s",
        "TTFT",
        "ITL",
        "queue",
        "p95",
        "last prompt reuse",
        "SSD I/O",
        "swap idle",
        "75.9/req",
        "VRAM",
        "−19s",
        "[,] [.] history",
        "Space pause",
        "i inspect",
    ] {
        assert!(s.contains(text), "{text}\n{s}");
    }
    let header = s.lines().next().unwrap();
    assert!(header.contains("Last 19s"), "{header}");
    assert!(!header.contains("polls") && !header.contains("inspect"));
    assert!(!s.contains("GPU power") && !s.contains("GPU temp"));
    for _ in 0..7 {
        key(&mut app, ',');
    }
    assert!(app.paused);
    let s = render_app(&app, 166, 42);
    let header = s.lines().next().unwrap();
    assert!(header.contains("PAUSED") && !header.contains("Last "));
    for text in [
        "−7s · gen 75.9",
        "prefill 2048.0 tok/s",
        "reuse 50%",
        "I/O 192.0 MiB/s",
    ] {
        assert!(s.contains(text), "{text}\n{s}");
    }
    key(&mut app, '.');
    assert!(app.cursor_line().contains("−6s"));
    key(&mut app, 'g');
    assert!(render_app(&app, 166, 42).contains("−6s · gen"));
    key(&mut app, ' ');
    assert!(!app.paused);
    assert_eq!(app.offset(), 0);
}

#[test]
fn header_tracks_the_zoomed_window_and_actual_poll_times() {
    let mut app = fixture(Platform::Linux, 25);
    app.charts.focused = crate::chart_navigation::Chart::Generation;
    let screen = render_app(&app, 166, 42);
    assert!(screen.lines().next().unwrap().contains("Last 21s"));
    key(&mut app, '+');
    let screen = render_app(&app, 166, 42);
    assert!(screen.lines().next().unwrap().contains("Last 10s"));
    assert!(screen.contains("−10s"));
    let last = app.collector.inference.back_mut().unwrap();
    last.stamp = Some(last.stamp.unwrap() + 52_000);
    let screen = render_app(&app, 166, 42);
    assert!(screen.lines().next().unwrap().contains("Last 1m02s"));
    assert!(screen.contains("−1m02s"));
    app.collector.inference.back_mut().unwrap().stamp = Some(24_999);
    assert_eq!(app.age_label(1), "−1s");
    app.collector.inference.back_mut().unwrap().stamp = Some(24_250);
    assert_eq!(app.age_label(1), "−250ms");
}

#[test]
fn adapts_to_pressure_queue_and_missing_counters() {
    let mut app = fixture(Platform::Windows, 10);
    let screen = render_app(&app, 166, 42);
    assert!(
        screen.contains("1 waiting") && screen.contains("swap —"),
        "{screen}"
    );
    assert!(!screen.contains("SSD I/O"));
    let size = |app: &App| {
        app.charts
            .regions
            .borrow()
            .iter()
            .find(|(chart, _)| *chart == Chart::Service)
            .unwrap()
            .1
            .height
    };
    let queued = size(&app);
    app.collector.current.llm_waiting_requests = Some(0);
    render_app(&app, 166, 42);
    assert_eq!(
        size(&app),
        queued,
        "queue changes must not move the top row"
    );
    app.collector.current.gpus[0].temperature = Some(95);
    let screen = render_app(&app, 166, 42);
    assert!(
        screen.contains("95°C")
            && screen.contains("POWER")
            && screen.contains("TEMP")
            && screen.contains("╭ latency ")
            && !screen.contains("╭ GPU load "),
        "{screen}"
    );
    app.collector.current.gpus[0].temperature = None;
    app.collector.current.paging_unavailable = false;
    app.collector.current.swap_in = 128 << 20;
    let screen = render_app(&app, 166, 42);
    assert!(screen.contains("swap activity"), "{screen}");
}

#[test]
fn missing_or_incomplete_observations_are_not_zeroes() {
    let mut s = fixture(Platform::Linux, 20).collector.current;
    assert!(Poll::new(&s).per_request.is_some());
    s.llm_requests[0].output_tps = None;
    assert_eq!(Poll::new(&s).per_request, None);
    s.llm_latency.as_mut().unwrap().first_token = Some((f64::NAN, None));
    assert!(Poll::new(&s).ttft.is_none());
    s.llm_status = "stale".into();
    let p = Poll::new(&s);
    assert!(p.itl.is_none() && p.waiting.is_none());
    for card in &mut s.gpus {
        card.uuid = "real".into();
    }
    let msg = balance(&s.gpus).unwrap();
    assert!(!msg.contains("equal shards"));
    assert!(msg.contains("check shard placement"));
    s.gpus[2].utilization = None;
    assert!(balance(&s.gpus).is_none());
}

#[test]
fn visible_stats_use_poll_values_and_exclude_missing() {
    let mut points: Vec<_> = (0..20)
        .map(|v| RenderPoint {
            value: Some(v),
            tone: Tone::Blue,
            split: None,
            break_before: false,
        })
        .collect();
    points.push(RenderPoint {
        value: None,
        ..points[0]
    });
    assert_eq!(stats(&points), Some([0., 9.5, 18., 19.]));
    assert_eq!(stats(&points[20..]), None);
}

#[test]
fn queued_and_idle_simulations_do_not_invent_throttling() {
    let mut app = fixture(Platform::Linux, 48);
    assert!(!app.sensor_priority());
    for (w, h) in [(80, 24), (100, 32), (120, 40), (166, 42), (220, 56)] {
        let screen = render_app(&app, w, h);
        assert!(
            screen.contains("H100") && screen.contains("RTX 5090") && !screen.contains("held back"),
            "{screen}"
        );
    }
    app.collector.current.gpus[1].throttle_reasons = Some(0x8);
    app.collector.current.gpus[1].utilization = Some(95);
    assert!(app.sensor_priority());
}

#[test]
fn six_card_table_keeps_details_accessible_and_frees_the_full_width_below() {
    for target in [Platform::Linux, Platform::Windows] {
        let mut app = fleet_fixture(target, 20, "4x5090,2x6000");
        let page = render_app(&app, 166, 42);
        for label in [
            "Model 20.0 GiB",
            "Host RSS 6.0 GiB",
            "34.5 / 320.0 GiB",
            "RTX PRO 6000 Blackwell",
            if target == Platform::Linux {
                "LLM VRAM 28.5 GiB"
            } else {
                "LLM VRAM —"
            },
        ] {
            assert!(page.contains(label), "{label}\n{page}");
        }
        assert!(!page.contains("LLM 6.0 GiB"));
        assert!(app.charts.geometry.get().gpu.is_none());
        let regions = app.charts.regions.borrow().clone();
        let region = |chart| regions.iter().find(|(id, _)| *id == chart).unwrap().1;
        let table = region(Chart::Gpu);
        assert_eq!(table.width, 166);
        assert_eq!(table.bottom(), region(Chart::Memory).y);
        assert_eq!(table.bottom(), region(Chart::Cache).y);
        assert_eq!(region(Chart::Memory).bottom(), region(Chart::Generation).y);
        assert_eq!(region(Chart::Prompt).width, 166);
        // The cache panel uses the disk column when I/O is unavailable.
        let rightmost = if target == Platform::Linux {
            Chart::RuntimeDisk
        } else {
            Chart::Cache
        };
        assert_eq!(region(rightmost).right(), 166);
        assert!(!page.contains("╭ GPU load ") && !page.contains("╭ VRAM "));
        for (index, row) in page
            .lines()
            .skip(usize::from(table.y) + 2)
            .take(6)
            .enumerate()
        {
            assert!(row.starts_with(&format!("│{} {index} ", if index == 0 { "▸" } else { " " })));
        }
        key(&mut app, 'g');
        let details = render_app(&app, 166, 42);
        assert!(details.contains("╭ GPU load ") && details.contains("╭ VRAM "));
        key(&mut app, 'g');
        for _ in 0..5 {
            key(&mut app, ']');
        }
        let compact = render_app(&app, 80, 24);
        assert!(
            compact.contains("PRO 6000") && compact.contains("5.8/96.0 GiB"),
            "{compact}"
        );
    }
}

#[test]
fn swap_out_hold_in_and_recovery_are_inspectable() {
    let mut app = fixture(Platform::Linux, 29);
    for (w, h) in [(80, 24), (166, 42)] {
        let page = render_app(&app, w, h);
        for text in [
            "swap activity",
            "1.5 GiB",
            "256.0 MiB/s",
            "122.0 / 128.0 GiB",
        ] {
            assert!(page.contains(text), "{text}\n{page}");
        }
    }
    app.alert = Some(crate::app::ActiveAlert {
        state: "MEMORY BOTTLENECK".into(),
        summary: "critical pressure".into(),
        time: "00:00:24".into(),
    });
    assert!(render_app(&app, 166, 42).contains("LLM VRAM 26.6 GiB"));
    key(&mut app, ',');
    assert!(render_app(&app, 166, 42).contains("swap out 256.0 MiB/s"));
    let mut app = fixture(Platform::Linux, 48);
    let page = render_app(&app, 166, 42);
    assert!(
        page.contains("swap idle") && !page.contains("swap activity"),
        "{page}"
    );
    for _ in 0..10 {
        key(&mut app, ',');
    }
    assert!(app.cursor_line().contains("swap in 256.0 MiB/s"));
    assert!(render_app(&app, 166, 42).contains("swap activity"));
    let win = fixture(Platform::Windows, 33);
    let page = render_app(&win, 166, 42);
    for text in [
        "page file",
        "commit over RAM",
        "2.0 GiB",
        "paging rates unavailable",
    ] {
        assert!(page.contains(text), "{text}\n{page}");
    }
    assert!(!page.contains("256.0 MiB/s"));
}

/// Hold the workload, window and dimensions fixed. Changing device count
/// or the host must leave *every* throughput cell and style unchanged.
#[test]
fn rate_panels_are_identical_across_platforms_and_fleet_sizes() {
    use crate::{
        domain::ChartMetric,
        theme::{BLUE, CYAN},
    };
    use ratatui::{backend::TestBackend, Terminal};
    for (metric, name, color) in [
        (ChartMetric::Generation, "generation", CYAN),
        (ChartMetric::Prefill, "prefill", BLUE),
    ] {
        for (width, height) in [(52, 4), (52, 9), (80, 12)] {
            let mut baseline = None;
            for (platform, n) in [
                (Platform::MacOs, 0),
                (Platform::Linux, 1),
                (Platform::Linux, 3),
                (Platform::Windows, 3),
            ] {
                let mut app = fixture(Platform::Linux, 25);
                app.collector.platform = platform;
                app.collector.current.gpus.truncate(n);
                assert_eq!(app.inference_active(), n > 0);
                app.charts.overview_samples.set(Some(25));
                let history = match metric {
                    ChartMetric::Generation => &app.collector.generation_history,
                    _ => &app.collector.prefill_history,
                };
                let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
                terminal
                    .draw(|frame| {
                        app.render_indicator_chart(frame, frame.area(), name, history, metric)
                    })
                    .unwrap();
                let buffer = terminal.backend().buffer();
                assert!(
                    buffer
                        .content
                        .iter()
                        .any(|c| c.fg == color && "▁▂▃▄▅▆▇█".contains(c.symbol())),
                    "{name} {width}×{height}"
                );
                assert!(!buffer
                    .content
                    .iter()
                    .any(|c| matches!(c.symbol().chars().next(), Some('\u{2801}'..='\u{28ff}'))));
                let first = baseline.get_or_insert_with(|| buffer.clone());
                assert_eq!(buffer, first, "{name} {platform:?} {n} devices");
            }
        }
    }
}

#[test]
fn sensor_traces_and_rate_bars_share_gaps_and_cursor_at_every_height() {
    use crate::{
        chart_render::plot::Series,
        domain::ChartMetric,
        theme::{CYAN, PANEL},
    };
    use ratatui::{backend::TestBackend, Terminal};
    let mut app = fixture(Platform::Linux, 25);
    render_app(&app, 166, 42);
    key(&mut app, ',');
    let points = [Some(75), None, Some(90), Some(0)].map(|value| RenderPoint {
        value,
        tone: Tone::Blue,
        split: None,
        break_before: false,
    });
    for height in [1, 2, 3, 8] {
        for series in [
            Series::Metric(ChartMetric::Gpu),
            Series::Metric(ChartMetric::GpuPower),
            Series::Temperature,
            Series::Level,
            Series::Metric(ChartMetric::Generation),
            Series::Metric(ChartMetric::Prefill),
            Series::Activity,
        ] {
            let mut term = Terminal::new(TestBackend::new(15, height)).unwrap();
            term.draw(|frame| {
                app.chart_engine()
                    .draw(frame, frame.area(), &points, 100, series)
            })
            .unwrap();
            let b = term.backend().buffer();
            // At width 15, the second bucket starts at 4 and the cursor
            // (one poll behind live) is on the first cell of bucket 3.
            for y in 0..height {
                assert!((4..8).all(|x| b[(x, y)].symbol() == " "));
                assert_eq!((b[(8, y)].fg, b[(8, y)].bg), (PANEL, CYAN));
            }
            let marks: String = (0..height).map(|y| b[(0, y)].symbol()).collect();
            assert!(marks.trim().chars().any(|c| "▁▂▃▄▅▆▇█".contains(c)));
            assert!(marks.ends_with(['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█']));
            assert!(!b.content.iter().any(|cell| cell
                .symbol()
                .chars()
                .any(|c| ('\u{2800}'..='\u{28ff}').contains(&c))));
        }
    }
}

#[test]
fn expanded_device_dashboard_uses_the_overview_forms() {
    for platform in [Platform::Linux, Platform::Windows] {
        let app = fleet_fixture(platform, 25, "4x5090,2x6000");
        let screen =
            crate::tests::render_view(166, 42, |frame| app.gpu_workload(frame, frame.area()));
        let rows: Vec<_> = screen.lines().collect();
        for name in [
            "GPU load",
            "VRAM",
            "KV cache",
            "Prefill",
            "Decode",
            "Cache reuse",
        ] {
            let (y, heading) = rows
                .iter()
                .enumerate()
                .find(|(_, s)| s.contains(&format!("╭ {name} ")))
                .unwrap();
            let x = if heading
                .chars()
                .take(83)
                .collect::<String>()
                .contains(&format!("╭ {name} "))
            {
                0
            } else {
                83
            };
            let body: String = rows
                .iter()
                .skip(y + 1)
                .take_while(|s| s.chars().nth(x) != Some('╰'))
                .flat_map(|s| s.chars().skip(x + 1).take(81))
                .collect();
            assert!(
                !body.chars().any(|c| ('\u{2800}'..='\u{28ff}').contains(&c)),
                "{name}: {body}"
            );
            assert!(
                body.chars().any(|c| "▁▂▃▄▅▆▇█".contains(c)),
                "{name}: {body}"
            );
        }
    }
}

#[test]
fn overview_keeps_the_combined_device_table_above_live_work_and_comparisons() {
    for platform in [Platform::Linux, Platform::Windows] {
        let mut app = fleet_fixture(platform, 22, "4x5090,2x6000");
        let screen = render_app(&app, 166, 42);
        let y = |name: &str| screen.lines().position(|row| row.contains(name)).unwrap();
        assert_eq!(y("╭ generation "), y("╭ latency "));
        assert_eq!(y("╭ generation "), y("╭ prefill "));
        assert!(y("╭ generation ") < y("╭ requests "));
        assert!(y("╭ memory ") < y("╭ generation "));
        assert!(y("╭ requests ") < y("╭ recent journal "));
        let devices = y("╭ GPU devices ");
        assert_eq!(devices, 4);
        assert_eq!(devices + 9, y("╭ memory "));
        let header = screen.lines().nth(devices + 1).unwrap();
        for label in [
            "UTILIZATION",
            "LOAD TREND",
            "VRAM USED / TOTAL",
            "POWER",
            "CLOCK",
            "MEM BUSY",
            "TEMP",
        ] {
            assert!(header.contains(label), "{label} missing from {header}");
        }
        for label in [
            "GPU 0 96% vs GPU 5 62% · 34 pp spread",
            "last 2048.0 tok/s · 9s ago",
            "p50 vs recent median",
            "+33%",
            "last prompt reuse",
            "SSD evictions 0 total",
            "50.0 GiB headroom",
        ] {
            assert!(screen.contains(label), "missing {label} on {platform:?}");
        }
        let attributed = platform == Platform::Linux;
        assert_eq!(screen.contains("LLM 28.5 GiB · other 6.0 GiB"), attributed);
        assert_eq!(screen.contains("per-process VRAM unavailable"), !attributed);
        app.collector.current.llm_extras.kv_evicted_tokens_delta = Some(304);
        assert!(render_app(&app, 166, 42).contains("evicted 304 tok"));
        app.collector.current.llm_extras.kv_evicted_tokens_delta = None;
        app.collector.current.ssd_cache = None;
        assert!(render_app(&app, 166, 42).contains("evictions —"));
        key(&mut app, ',');
        assert!(!render_app(&app, 166, 42).contains("50.0 GiB headroom"));
    }
}

#[test]
fn latency_comparisons_need_five_contiguous_samples_from_the_same_runtime() {
    let mut app = fixture(Platform::Linux, 6);
    for (poll, v) in app
        .collector
        .inference
        .iter_mut()
        .zip([10., 20., 30., 100., 900., 45.])
    {
        poll.ttft = Some((v, None));
    }
    let delta = |app: &App| app.latency_delta(|p| p.ttft);
    assert_eq!(delta(&app), Some(50.));
    app.collector.inference[1].new_runtime = true;
    assert_eq!(delta(&app), None);
    app.collector.inference[1].new_runtime = false;
    app.collector.inference[1].ttft = None;
    assert_eq!(delta(&app), None);
    app.collector.inference[1].ttft = Some((20., None));
    app.collector.current.llm_status = "stale".into();
    assert_eq!(delta(&app), None);
    app.collector.current.llm_status = "processing".into();
    for poll in app.collector.inference.iter_mut().take(5) {
        poll.ttft = Some((0., None));
    }
    assert_eq!(delta(&app), None);
}

#[test]
fn single_row_sparklines_match_inspector_and_leave_space_between_devices() {
    use crate::chart_render::plot::{InlineTrace, Series};
    use ratatui::{backend::TestBackend, Terminal};
    let app = fixture(Platform::Linux, 1);
    let values = [0, 0, 33, 33, 67, 67, 100, 100, 67, 33, 0, 100, 0];
    let points = values.map(|value| RenderPoint {
        value: Some(value),
        tone: Tone::Blue,
        split: None,
        break_before: false,
    });
    for scale in [1, 3] {
        let mut term = Terminal::new(TestBackend::new((values.len() * scale) as u16, 1)).unwrap();
        term.draw(|frame| {
            app.chart_engine()
                .draw(frame, frame.area(), &points, 100, Series::Level)
        })
        .unwrap();
        let mut line = InlineTrace::default();
        let expected = "▁▁▃▃▅▅▇▇▅▃▁▇▁".chars().collect::<Vec<_>>();
        for (x, cell) in term.backend().buffer().content.iter().enumerate() {
            let value = values[x / scale];
            let glyph = Series::Level.inline(value, 100, &mut line);
            assert_eq!(cell.symbol(), glyph.to_string());
            assert_eq!(glyph, expected[x / scale], "cell {x} at {scale}x");
        }
    }
    let mut line = InlineTrace::default();
    let history: String = [52, 48, 52, 48, 30, 48, 52, 100, 0]
        .into_iter()
        .map(|value| Series::Level.inline(value, 100, &mut line))
        .collect();
    assert_eq!(history, "▄▄▄▄▃▄▄▇▁");
}

#[test]
fn load_trend_resets_at_gaps_and_colours_exact_thresholds() {
    use crate::{chart_render::plot::Series, domain::ChartMetric};
    use ratatui::{backend::TestBackend, Terminal};
    let app = fixture(Platform::Linux, 1);
    let mut points = [
        Some(74),
        Some(75),
        None,
        Some(0),
        Some(89),
        Some(90),
        Some(88),
        Some(96),
    ]
    .map(|value| RenderPoint {
        value,
        tone: Tone::Blue,
        split: None,
        break_before: false,
    });
    points[4].break_before = true;
    let mut term = Terminal::new(TestBackend::new(points.len() as u16, 1)).unwrap();
    term.draw(|frame| {
        app.chart_engine().draw(
            frame,
            frame.area(),
            &points,
            100,
            Series::Metric(ChartMetric::Gpu),
        )
    })
    .unwrap();
    let cells = &term.backend().buffer().content;
    assert_eq!(
        cells.iter().map(|cell| cell.symbol()).collect::<String>(),
        "▅▅ ▁▆▆▆▇"
    );
    for (x, tone) in [
        (0, Tone::Green),
        (1, Tone::Yellow),
        (4, Tone::Yellow),
        (5, Tone::Red),
        (6, Tone::Yellow),
        (7, Tone::Red),
    ] {
        assert_eq!(cells[x].fg, tone.color());
    }
}

#[test]
fn metal_table_keeps_missing_sensors_unknown_and_does_not_create_vram() {
    let mut app = test_app(0);
    let s = &mut app.collector.current;
    s.metal.gpu_cores = Some(16);
    s.metal.resource_limit = Some(24 << 30);
    s.gpu_util = Some(52);
    s.gpu_alloc = Some(8 << 30);
    let gpu = crate::gpu_dashboard::metal_row(s).unwrap();
    assert_eq!(gpu.utilization, Some(52));
    assert!(gpu.unified && gpu.total.is_none() && gpu.used.is_none());
    assert_eq!(gpu.ram_percent(), None);
    assert_eq!(gpu.temperature, None);
    assert_eq!(gpu.limits.power_mw, None);
    assert!(s.gpus.is_empty() && s.runtime_vram().is_none());
    s.gpu_in_use = Some(6 << 30);
    let gpu = crate::gpu_dashboard::metal_row(s).unwrap();
    assert_eq!(gpu.ram_percent(), Some(25));
    assert_eq!(crate::gpu_dashboard::memory_label(&gpu), "6.0/24.0 GiB");
}

#[test]
fn a_single_gpu_gets_the_same_poll_cursor_and_latency_panel() {
    let mut app = fleet_fixture(Platform::Linux, 25, "1x5090");
    let wide = render_app(&app, 166, 42);
    assert!(wide.contains("TTFT · first token") && wide.contains("ITL · token gap"));
    key(&mut app, ',');
    assert_eq!(app.offset(), 1);
    assert!(render_app(&app, 166, 42).contains("−1s · gen"));
    key(&mut app, ' ');
    assert!(!app.paused);
}

fn service_rows(app: &App, width: u16) -> Vec<String> {
    use ratatui::{backend::TestBackend, Terminal};
    let mut terminal = Terminal::new(TestBackend::new(width, 8)).unwrap();
    terminal
        .draw(|frame| app.service_panel(frame, frame.area()))
        .unwrap();
    terminal
        .backend()
        .buffer()
        .content
        .chunks(width as usize)
        .map(|row| row.iter().map(|c| c.symbol()).collect())
        .collect()
}

#[test]
fn unchanged_splash_percentiles_stay_thin_and_changes_are_visible() {
    let mut app = fixture(Platform::Linux, 31);
    app.charts.overview_samples.set(Some(31));
    let s = &mut app.collector.current;
    s.llm_provider = "Splash".into();
    s.llm_status = "idle".into();
    s.llm_active_requests = Some(0);
    s.llm_waiting_requests = Some(0);
    let latency = s.llm_latency.as_mut().unwrap();
    latency.first_token = Some((2913., Some(22159.)));
    latency.inter_token = Some((22., Some(67.)));
    for (i, p) in app.collector.inference.iter_mut().enumerate() {
        *p = Poll::new(s);
        p.stamp = Some(i as u64 * 1000);
    }
    for platform in [Platform::MacOs, Platform::Linux, Platform::Windows] {
        app.collector.platform = platform;
        let rows = service_rows(&app, 52);
        assert!(rows[1].contains("p50 2913 · p95 22159 ms"), "{rows:?}");
        assert!(rows[3].contains("p50 22 · p95 67 ms"));
        for i in [2, 4] {
            assert!(rows[i].contains("p50 steady · 30s"), "{rows:?}");
            assert!(rows[i].contains('▁') && !rows[i].contains('█'));
            assert!(!rows[i - 1].contains("0%"));
        }
    }
    // A small real change used to round both endpoints up to a full block.
    for p in app.collector.inference.iter_mut().take(15) {
        p.ttft = Some((2880., Some(22159.)));
    }
    let rows = service_rows(&app, 52);
    assert!(!rows[2].contains("steady"));
    assert!(rows[2].contains('▁') && rows[2].contains('▂'), "{rows:?}");
    assert!(rows[4].contains("steady"));
    // A different model has its own history. A missing reading is a gap.
    app.collector.inference[15].new_runtime = true;
    app.collector.inference[22].itl = None;
    let rows = service_rows(&app, 33);
    assert!(
        rows[2].contains(&format!("{}{}", " ".repeat(15), "▁".repeat(16))),
        "{rows:?}"
    );
    assert!(rows[4].contains("▁▁ ▁▁") && !rows[4].contains("steady"));
}

#[test]
fn mean_only_latency_has_a_trace_and_no_percentile_comparison() {
    let mut app = fixture(Platform::Linux, 8);
    let s = &mut app.collector.current;
    s.llm_latency = None;
    s.llm_extras.mean_ttft_ms = Some(420.);
    s.llm_extras.mean_itl_ms = Some(11.);
    for (i, p) in app.collector.inference.iter_mut().enumerate() {
        *p = Poll::new(s);
        p.stamp = Some(i as u64 * 1000);
    }
    app.collector.inference[4].mean_ttft = Some(900.);
    let rows = service_rows(&app, 52);
    assert!(rows[1].contains("mean 420 ms"));
    assert!(rows[2].contains('▁') && rows[2].contains('▇'), "{rows:?}");
    assert!(rows[4].contains("mean steady · 7s"));
    assert!(!rows.join("").contains("p50"));
    app.collector.current.llm_status = "stale".into();
    let stale = Poll::new(&app.collector.current);
    assert!(stale.mean_ttft.is_none() && stale.mean_itl.is_none());
}
