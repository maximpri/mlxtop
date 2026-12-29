// SPDX-License-Identifier: MIT
use super::*;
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
        "20 polls",
    ] {
        assert!(s.contains(text), "{text}\n{s}");
    }
    assert!(!s.contains("GPU power") && !s.contains("GPU temp"));
    for _ in 0..7 {
        key(&mut app, ',');
    }
    assert!(app.paused);
    let s = render_app(&app, 166, 42);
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
    assert!(size(&app) < queued);
    app.collector.current.gpus[0].temperature = Some(95);
    let screen = render_app(&app, 166, 42);
    assert!(
        screen.contains("GPU temp") && screen.contains("GPU power"),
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
fn six_card_charts_show_the_same_devices_and_separate_host_and_gpu_usage() {
    for target in [Platform::Linux, Platform::Windows] {
        let mut app = fleet_fixture(target, 20, "4x5090,2x6000");
        let page = render_app(&app, 166, 42);
        for label in [
            "Model 20.0 GiB",
            "Host RSS 6.0 GiB",
            "33.0 / 320.0 GiB",
            "RTX PRO 6000 Blackwell",
            if target == Platform::Linux {
                "LLM VRAM 27.0 GiB"
            } else {
                "LLM VRAM —"
            },
        ] {
            assert!(page.contains(label), "{label}\n{page}");
        }
        assert!(!page.contains("LLM 6.0 GiB"));
        let [load, memory] = app.charts.geometry.get().gpu.unwrap();
        let lanes = |r: Rect| -> Vec<String> {
            page.lines()
                .skip(usize::from(r.y) + 1)
                .take(usize::from(r.height) - 2)
                .map(|l| l.chars().skip(usize::from(r.x) + 1).take(2).collect())
                .collect()
        };
        assert_eq!(lanes(load), ["▸0", " 1", " 2", " 3", " 4", " 5"]);
        assert_eq!(lanes(load), lanes(memory));
        for _ in 0..5 {
            key(&mut app, ']');
        }
        let compact = render_app(&app, 80, 24);
        assert!(
            compact.contains("PRO 6000") && compact.contains("5.5/96.0 GiB"),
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
    assert!(render_app(&app, 166, 42).contains("LLM VRAM 25.5 GiB"));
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
