// SPDX-License-Identifier: MIT
use super::*;

#[test]
fn table_trends_grade_every_poll_as_it_moves_into_history() {
    use crate::{
        domain::ChartPoint,
        tests::test_app,
        theme::{GREEN, RED, YELLOW},
    };
    use ratatui::{backend::TestBackend, Terminal};
    let observe = |app: &mut App, card: &mut Device, load| {
        card.utilization = load;
        app.collector
            .gpu_series
            .observe(std::slice::from_ref(card), 5);
        app.collector.gpu_history.push_back(ChartPoint {
            value: load.map(u64::from),
            tone: Tone::Red,
            observed_at: std::time::SystemTime::UNIX_EPOCH,
            slowdown: None,
            split: None,
        });
    };
    let render = |app: &App, card: &Device| {
        let mut term = Terminal::new(TestBackend::new(5, 1)).unwrap();
        term.draw(|frame| app.draw_load_trend(frame, frame.area(), card))
            .unwrap();
        term.backend().buffer().content.clone()
    };
    for vendor in [gpu::Vendor::Nvidia, gpu::Vendor::Apple] {
        let mut app = test_app(0);
        let mut card = gpu::parse("0, GPU-A, A, 91, 50, 100, 70\n").remove(0);
        card.vendor = vendor;
        for load in [Some(100), Some(80), None, Some(0), Some(90)] {
            observe(&mut app, &mut card, load);
        }
        let cells = render(&app, &card);
        assert_eq!(
            cells.iter().map(|c| c.symbol()).collect::<String>(),
            "▇▆ ▁▆"
        );
        // 80% and 90% share a height but cross the critical threshold.
        assert_eq!([0, 1, 3, 4].map(|x| cells[x].fg), [RED, YELLOW, GREEN, RED]);

        observe(&mut app, &mut card, Some(74));
        let cells = render(&app, &card);
        assert_eq!(cells[1].symbol(), " ");
        assert_eq!(
            [0, 2, 3, 4].map(|x| cells[x].fg),
            [YELLOW, GREEN, RED, GREEN]
        );

        app.thresholds.gpu_warn_load = 81;
        app.thresholds.gpu_critical_load = 91;
        let cells = render(&app, &card);
        assert_eq!(
            [0, 2, 3, 4].map(|x| cells[x].fg),
            [GREEN, GREEN, YELLOW, GREEN]
        );
    }
}

#[test]
fn history_follows_uuid_through_reorder_removal_and_replacement() {
    let mut cards = gpu::parse("0, GPU-A, A, 91, 50, 100, 70\n1, GPU-B, B, 12, 20, 100, 40\n");
    let mut h = History::default();
    h.observe(&cards, 3);
    cards.swap(0, 1);
    cards[0].utilization = Some(0);
    cards[0].temperature = None;
    h.observe(&cards, 3);
    h.observe(&cards[1..], 3);
    assert_eq!(
        h.values(&cards[0], Metric::Load, 3),
        [Some(12), Some(0), None]
    );
    assert_eq!(
        h.values(&cards[0], Metric::Temperature, 3),
        [Some(40), None, None]
    );
    assert_eq!(h.values(&cards[1], Metric::Memory, 3), [Some(50); 3]);
    cards[0].uuid = "GPU-new".into();
    h.observe(&cards, 3);
    assert_eq!(
        h.values(&cards[0], Metric::Load, 4),
        [None, None, None, Some(0)]
    );
    assert_eq!(
        h.values(&cards[1], Metric::Load, 4),
        [None, Some(91), Some(91), Some(91)]
    );
}

#[test]
fn device_detail_links_the_selected_card_to_its_own_compute_processes() {
    use crate::tests::{render_app, test_app};
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let mut app = test_app(0);
    let mut cards =
        gpu::parse("0, GPU-A, RTX A6000, 0, 26276, 49140, 27\n1, GPU-B, B, 90, 20, 100, 60\n");
    gpu::apply_limits(
        &mut cards,
        "GPU-A, 16, 300, 210, 1800, 0, 1, 4, 16, 16, 405, 30\n",
        std::time::Instant::now(),
    );
    gpu::apply_processes(
        &mut cards,
        "GPU-A, 88, 50\nGPU-A, 1868716, 26276\nGPU-B, 42322, 13",
    );
    app.collector.gpu_series.observe(&cards, 100);
    app.collector.current.gpus = cards;
    let key =
        |app: &mut App, c| app.handle_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
    key(&mut app, 'g');
    for (w, h) in [(80, 24), (144, 42)] {
        let page = render_app(&app, w, h);
        for item in [
            "GPU load",
            "VRAM",
            "RTX A6000",
            "405 MHz",
            "fan target 30%",
            "Gen1 x16",
            "1868716",
            "25.7 GiB",
        ] {
            assert!(page.contains(item), "{item}\n{page}");
        }
        assert!(!page.contains("42322"));
    }
    key(&mut app, ']');
    let page = render_app(&app, 108, 32);
    assert!(
        page.contains("42322") && !page.contains("1868716"),
        "{page}"
    );
    key(&mut app, 'п');
    assert!(!app.charts.expanded);
    app.collector.current.gpus.truncate(1);
    app.gpu_selected = 0;
    key(&mut app, 'g');
    let page = render_app(&app, 100, 28);
    assert!(
        page.contains("GPU load") && page.contains("VRAM") && page.contains("fan target"),
        "{page}"
    );
}

#[test]
fn mixed_workload_keeps_card_identity_and_engine_metrics_separate() {
    use crate::tests::{render_app, test_app};
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let mut app = test_app(0);
    let fleet = crate::simulation::parse(&mut vec![
        "--simulate-nvidia".into(),
        "2x4090,1xh100".into(),
    ])
    .unwrap()
    .unwrap();
    app.collector.current =
        crate::simulation::sample(&fleet, 12, crate::host::Platform::Linux, Default::default());
    let key = |a: &mut App, c| a.handle_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
    key(&mut app, 'g');
    for (w, h) in [(80, 24), (132, 40), (166, 42)] {
        let page = render_app(&app, w, h);
        for label in [
            "0 RTX 4090",
            "1 RTX 4090",
            "2 H100",
            "128 GiB",
            "Prompt",
            "12,288 tok",
            "Prefill",
            "Decode",
            "KV cache",
            "Cache reuse",
            "SSD I/O",
            "SSD cache",
            "t sensors",
        ] {
            assert!(page.contains(label), "{label}\n{page}");
        }
        assert!(!page.contains("GPU power"));
    }
    key(&mut app, ']');
    key(&mut app, ']');
    let page = render_app(&app, 132, 40);
    assert!(
        page.contains("GPU 2 · SIM NVIDIA H100") && page.contains("3350 GB/s"),
        "{page}"
    );
    key(&mut app, 't');
    let page = render_app(&app, 132, 40);
    assert!(
        page.contains("GPU power") && page.contains("COMPUTE PID") && page.contains("8102"),
        "{page}"
    );
    key(&mut app, 't');
    assert!(render_app(&app, 132, 40).contains("Prompt"));
    app.collector.current.llm_status = "stale".into();
    assert_eq!(crate::gpu_workload::prompt(&app.collector.current), None);
    assert_eq!(crate::gpu_workload::occupancy(&app.collector.current), None);
}

#[test]
fn compact_vram_tracks_sub_percent_changes_and_gaps_with_a_shared_scale() {
    let mut cards =
        gpu::parse("0, GPU-A, A, 91, 5120, 98304, 70\n1, GPU-B, B, 12, 5120, 98304, 40\n");
    let mut h = History::default();
    h.observe(&cards, 3);
    assert_eq!(h.vram_bounds(&cards, 3), None);
    h.observe(&cards[1..], 3);
    cards[0].used = Some(5248 << 20);
    h.observe(&cards, 3);
    assert_eq!(
        h.values(&cards[0], Metric::Memory, 3),
        [Some(5), None, Some(5)]
    );
    assert_eq!(
        h.series(&cards[0], 3, |r| r.used),
        [Some(5120 << 20), None, Some(5248 << 20)]
    );
    assert_eq!(h.vram_bounds(&cards, 3), Some((5120 << 20, 5376 << 20)));
    assert_eq!(h.vram_bounds(&cards[1..], 3), None);
}

#[test]
fn allocation_deltas_follow_card_identity_and_require_both_readings() {
    let mut cards = gpu::parse("0, GPU-A, A, 91, 50, 100, 70\n1, GPU-B, B, 12, 20, 100, 40\n");
    let mut h = History::default();
    h.observe(&cards, 3);
    assert!(h.allocation_change(&cards[0]).is_none());
    cards.swap(0, 1);
    cards[0].used = Some(25 << 20);
    cards[1].used = Some(49 << 20);
    h.observe(&cards, 3);
    assert_eq!(h.allocation_change(&cards[0]), Some(5 << 20));
    assert_eq!(h.allocation_change(&cards[1]), Some(-(1 << 20)));
    assert_eq!(
        h.fleet_note(&cards, Metric::Memory).as_deref(),
        Some("25–49% used · +4.0 MiB total")
    );
    h.observe(&cards[1..], 3);
    cards[0].used = Some(26 << 20);
    h.observe(&cards, 3);
    assert!(h.allocation_change(&cards[0]).is_none());
    assert_eq!(
        h.fleet_note(&cards, Metric::Memory).as_deref(),
        Some("26–49% used")
    );
}
