// SPDX-License-Identifier: MIT
use crate::advisor::{AdvisorFocus, EngineKind, KvPrecision, QuantChoice};
use crate::app::App;
use crate::config::Config;
use crate::sampler::Sampler;
use crate::theme::Theme;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseEvent, MouseEventKind};
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::Terminal;
use std::sync::mpsc;

const GIB: u64 = 1 << 30;
const MIB: u64 = 1 << 20;

fn advisor_app() -> App {
    let (commands, _rx) = mpsc::channel();
    let (_tx, views) = mpsc::channel();
    let sampler = Sampler {
        commands,
        views,
        latest_view: Default::default(),
        handle: None,
        progress: Default::default(),
    };
    let mut app = App::with_sampler(1, 60, Config::default(), sampler);
    app.bell = || {};
    app.collector.current.total_memory = 36 * GIB;
    app.collector.current.metal.device_name = Some("Apple M4 Max".into());
    app.collector.current.metal.gpu_cores = Some(32);
    app.collector.current.metal.resource_limit = Some(32 * GIB);
    app.collector.current.pressure = "GREEN".into();
    app.collector.current.llm_provider = "Splash".into();
    app.collector.current.llm_model = "unsloth/Qwen4-35B-A3B-GGUF".into();
    app.collector.current.llm_generation_tps = Some(35.5);
    app.collector.current.llm_generation_tps_live = true;
    app.collector.current.llm_prefix_hit_rate = Some(96.5);
    app.collector.current.model.resident_weights_bytes = Some(22_500 * MIB);
    app.collector.current.model.parameters = Some(35_000_000_000);
    app.collector.current.model.active_parameters = Some(3_000_000_000);
    app.collector.current.model.bytes_per_pass = Some(2_400 * MIB);
    app.collector.current.model.quantization = Some("UD-Q4_K_XL".into());
    app.collector.current.model.kv_bytes_per_token_reported = Some(10_800);
    app.collector.current.model.kv_bytes_per_element = Some(1.015625);
    app.collector.current.model.sequence_state_bytes = Some(135 * MIB);
    app.collector.current.model.fixed_state_bytes = Some(407 * MIB);
    app.tab = 3;
    app
}

fn render_buffer(app: &App, width: u16, height: u16) -> Buffer {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("test terminal");
    terminal.draw(|frame| app.draw(frame)).expect("draw");
    terminal.backend().buffer().clone()
}

fn render_app(app: &App, width: u16, height: u16) -> String {
    let buffer = render_buffer(app, width, height);
    (0..height)
        .map(|y| {
            (0..width)
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn press(app: &mut App, code: KeyCode) {
    app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
}

#[test]
fn advisor_shows_what_fits_for_quant_ctx_and_kv_cache_without_jargon() {
    let app = advisor_app();
    for (w, h) in [(80, 24), (120, 36), (170, 42), (240, 60)] {
        let rendered = render_app(&app, w, h);
        assert!(rendered.contains("4 Advisor"), "{w}x{h}:\n{rendered}");
        let banner = rendered.lines().nth(1).unwrap();
        assert!(!banner.contains(" · budget "), "{banner}");
        assert!(rendered.contains("of 32.0 GiB"), "{rendered}");
        assert!(!rendered.contains("active ✓"), "{rendered}");
        assert!(rendered.contains("what fits"), "{w}x{h}:\n{rendered}");
        assert!(rendered.contains("FP16 KV"), "{w}x{h}:\n{rendered}");
        assert!(rendered.contains("int8 KV"), "{w}x{h}:\n{rendered}");
        assert!(rendered.contains("Q4_0 KV"), "{w}x{h}:\n{rendered}");
        assert!(
            rendered.contains("Splash parameters"),
            "{w}x{h}:\n{rendered}"
        );
        assert!(rendered.contains("q quit"), "{w}x{h}:\n{rendered}");
        if w >= 120 && h >= 30 {
            assert!(rendered.contains("tune parameters"), "{w}x{h}:\n{rendered}");
            assert!(rendered.contains("Parallel Users"), "{w}x{h}:\n{rendered}");
            assert!(rendered.contains("Context Window"), "{w}x{h}:\n{rendered}");
            assert!(rendered.contains("KV Cache"), "{w}x{h}:\n{rendered}");
        }
        // Never fabricates unrelated models.
        assert!(!rendered.contains("8B dense"), "{w}x{h}:\n{rendered}");
        assert!(!rendered.contains("70B dense"), "{w}x{h}:\n{rendered}");
        // Healthy Advisor screen never uses UNUSUAL yellow (reserved for slowdowns).
        let buf = render_buffer(&app, w, h);
        let unusual = buf
            .content
            .iter()
            .filter(|cell| cell.fg == crate::theme::UNUSUAL || cell.bg == crate::theme::UNUSUAL)
            .count();
        assert_eq!(unusual, 0, "unexpected UNUSUAL yellow at {w}x{h}");
    }
}

#[test]
fn advisor_renders_clean_no_model_state_and_all_five_themes() {
    let mut app = advisor_app();
    for theme in [
        Theme::Dark,
        Theme::Light,
        Theme::Contrast,
        Theme::Colorblind,
        Theme::Terminal,
    ] {
        app.theme = theme;
        let rendered = render_app(&app, 150, 44);
        assert!(rendered.contains("what fits"), "{theme:?}:\n{rendered}");
        assert!(
            rendered.contains("tune parameters"),
            "{theme:?}:\n{rendered}"
        );
    }

    // Idle state with no loaded model shows server capacity honestly.
    app.collector.current.llm_provider = "none".into();
    app.collector.current.llm_model = String::new();
    let idle = render_app(&app, 140, 36);
    assert!(idle.contains("No live model is currently loaded"), "{idle}");
    assert!(idle.contains("Weight capacity ceiling:"), "{idle}");
}

#[test]
fn advisor_arrows_pick_parameter_rows_and_adjust_values_live() {
    let mut app = advisor_app();
    app.tab = 0;
    press(&mut app, KeyCode::Char('4'));
    assert_eq!(app.tab, 3);

    // Default focus is Context: Left/Right adjusts context window directly.
    assert_eq!(app.advisor.focus, AdvisorFocus::Context);
    assert_eq!(app.advisor.context_tokens(), 32_768);
    press(&mut app, KeyCode::Right);
    assert_eq!(app.advisor.context_tokens(), 65_536);
    press(&mut app, KeyCode::Left);
    assert_eq!(app.advisor.context_tokens(), 32_768);

    // Up moves to Quant: Left moves to smaller Q4_K_M, Right moves to UD-Q4_K_XL then Q6_K.
    press(&mut app, KeyCode::Up);
    assert_eq!(app.advisor.focus, AdvisorFocus::Quant);
    press(&mut app, KeyCode::Left);
    assert_eq!(app.advisor.quant_choice, QuantChoice::Q4);
    press(&mut app, KeyCode::Right);
    assert_eq!(app.advisor.quant_choice, QuantChoice::Current);
    press(&mut app, KeyCode::Right);
    assert_eq!(app.advisor.quant_choice, QuantChoice::Q6);
    press(&mut app, KeyCode::Left);
    assert_eq!(app.advisor.quant_choice, QuantChoice::Current);

    // Down -> Context -> Kv -> Users -> Engine.
    press(&mut app, KeyCode::Down);
    assert_eq!(app.advisor.focus, AdvisorFocus::Context);
    press(&mut app, KeyCode::Down);
    assert_eq!(app.advisor.focus, AdvisorFocus::Kv);
    press(&mut app, KeyCode::Right);
    assert_eq!(app.advisor.kv_precision, KvPrecision::Int4);
    press(&mut app, KeyCode::Left);
    assert_eq!(app.advisor.kv_precision, KvPrecision::Int8);

    press(&mut app, KeyCode::Down);
    assert_eq!(app.advisor.focus, AdvisorFocus::Users);
    press(&mut app, KeyCode::Right);
    assert_eq!(app.advisor.concurrency(), 2);
    press(&mut app, KeyCode::Left);
    assert_eq!(app.advisor.concurrency(), 1);

    press(&mut app, KeyCode::Down);
    assert_eq!(app.advisor.focus, AdvisorFocus::Engine);
    press(&mut app, KeyCode::Right);
    assert_eq!(app.advisor.engine_override, Some(EngineKind::LlamaCpp));
    let llama_screen = render_app(&app, 150, 40);
    assert!(
        llama_screen.contains("llama.cpp parameters"),
        "{llama_screen}"
    );
    assert!(llama_screen.contains("-fa on -ctk q8_0"), "{llama_screen}");

    // Enter cycles active parameter; direct jump keys `[` / `]` / `e` / `w` / `c` / `C` / `k` / `n` / `0`.
    press(&mut app, KeyCode::Char('['));
    assert_eq!(app.advisor.engine_override, Some(EngineKind::Splash));
    press(&mut app, KeyCode::Char('e'));
    assert_eq!(app.advisor.engine_override, Some(EngineKind::LlamaCpp));
    press(&mut app, KeyCode::Char('w'));
    assert_eq!(app.advisor.quant_choice, QuantChoice::Q4);
    press(&mut app, KeyCode::Char('c'));
    press(&mut app, KeyCode::Char('C'));
    press(&mut app, KeyCode::Char('k'));
    press(&mut app, KeyCode::Char('n'));
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Char('0'));
    assert_eq!(app.advisor.engine_override, None);
    assert_eq!(app.advisor.quant_choice, QuantChoice::Current);
    assert_eq!(app.advisor.context_tokens(), 32_768);
    assert_eq!(app.advisor.concurrency(), 1);

    // Scroll parameter advice on a compact screen via PgUp/PgDn/Home/End and mouse wheel.
    render_app(&app, 80, 24);
    press(&mut app, KeyCode::PageDown);
    press(&mut app, KeyCode::End);
    let end_scroll = app.advisor.scroll;
    press(&mut app, KeyCode::PageUp);
    assert!(app.advisor.scroll <= end_scroll);
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::ScrollDown,
        column: 10,
        row: 10,
        modifiers: KeyModifiers::NONE,
    });
    press(&mut app, KeyCode::Home);
    assert_eq!(app.advisor.scroll, 0);

    // Help modal documents ↑↓ parameter and ←→ adjust.
    press(&mut app, KeyCode::Char('?'));
    let help = render_app(&app, 120, 38);
    assert!(
        help.contains("pick parameter (Quant, Context, KV, Users, Engine)"),
        "{help}"
    );
    press(&mut app, KeyCode::Esc);

    press(&mut app, KeyCode::Char('5'));
    assert_eq!(app.tab, 4);
}

#[test]
fn advisor_renders_basalt_nvfp4_and_512k_context_without_clipping() {
    let mut app = advisor_app();
    app.collector.current.total_memory = 56 * GIB;
    app.collector.current.metal = Default::default();
    app.collector.current.gpus = vec![crate::gpu::Device {
        index: 0,
        uuid: "GPU-0".into(),
        vendor: crate::gpu::Vendor::Nvidia,
        name: "NVIDIA GeForce RTX 5060 Ti".into(),
        utilization: Some(35),
        used: Some(14_913 * MIB),
        total: Some(16_311 * MIB),
        temperature: Some(58),
        throttle_reasons: None,
        unified: false,
        limits: Default::default(),
    }];
    app.collector.current.llm_provider = "Basalt".into();
    app.collector.current.llm_model = "Qwen4-35B-A3B".into();
    app.collector.current.llm_model_memory = Some(14_913 * MIB);
    app.collector.current.model = crate::model_facts::ModelFacts {
        kv_dtype: Some("nvfp4".into()),
        kv_bytes_per_element: Some(0.5625),
        kv_bytes_per_token_reported: Some(5_722),
        loaded_bytes: Some(11_800 * MIB),
        loaded_includes_overhead: true,
        context_configured: Some(524_288),
        context_trained: Some(524_288),
        ..Default::default()
    };

    for (w, h) in [(80, 24), (120, 36), (170, 42)] {
        let rendered = render_app(&app, w, h);
        assert!(rendered.contains("524.3k ctx"), "{w}x{h}:\n{rendered}");
        assert!(rendered.contains("NVFP4 KV"), "{w}x{h}:\n{rendered}");
        assert!(
            rendered.contains("Basalt parameters"),
            "{w}x{h}:\n{rendered}"
        );
        if w >= 120 && h >= 30 {
            assert!(
                rendered.contains("512k") || rendered.contains("524.3k"),
                "{w}x{h}:\n{rendered}"
            );
            assert!(rendered.contains("K8V4"), "{w}x{h}:\n{rendered}");
        }
        let buf = render_buffer(&app, w, h);
        let unusual = buf
            .content
            .iter()
            .filter(|cell| cell.fg == crate::theme::UNUSUAL || cell.bg == crate::theme::UNUSUAL)
            .count();
        assert_eq!(unusual, 0, "unexpected UNUSUAL yellow at {w}x{h}");
    }

    // Asymmetric K8V5 from live Basalt renders cleanly too.
    app.collector.current.model.kv_dtype = Some("k8v5".into());
    app.advisor.reset_defaults();
    let k8v5 = render_app(&app, 120, 36);
    assert!(k8v5.contains("K8V5 KV"), "{k8v5}");
}

#[test]
fn advisor_keeps_commands_whole_and_separates_remote_capacity() {
    let mut app = advisor_app();
    app.collector.current.metal.resource_limit = None;
    app.collector.current.llm_provider = "none".into();
    app.collector.current.llm_model.clear();
    for width in [80, 104, 108, 136] {
        let page = render_app(&app, width, 32);
        assert!(
            page.contains("sudo sysctl iogpu.wired_limit_mb=30228"),
            "{page}"
        );
        assert!(page.contains("context, slots and KV."), "{page}");
    }
    app.collector.current.llm_remote = true;
    let page = render_app(&app, 80, 24);
    assert!(
        page.contains("remote engine") && page.contains("replay FILE --inspect"),
        "{page}"
    );
    assert!(
        !page.contains("sysctl") && !page.contains("usable budget"),
        "{page}"
    );
}

#[test]
fn advisor_compares_plans_on_open_and_keeps_selection_under_manual_control() {
    let mut app = advisor_app();
    for (w, h) in [(72, 22), (80, 24), (104, 27), (120, 36), (160, 50)] {
        let page = render_app(&app, w, h);
        assert!(
            page.contains("Best options")
                && page.contains("Target only")
                && page.contains("More room"),
            "{page}"
        );
        assert!(page.contains("32768") && page.contains("MARGIN"), "{page}");
    }
    press(&mut app, KeyCode::Char('c'));
    let page = render_app(&app, 120, 36);
    assert!(page.contains("65536"), "{page}");
    assert_eq!(app.advisor.context_tokens(), 65536);
    app.collector.current.llm_remote = true;
    assert!(!render_app(&app, 120, 36).contains("Best options"));
    app.collector.current.llm_remote = false;
    app.collector.current.llm_status = "stale".into();
    assert!(!render_app(&app, 120, 36).contains("Best options"));
}
