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
    app.collector.current.model.resident_weights_bytes = Some(26_800 * MIB);
    app.collector.current.model.parameters = Some(35_000_000_000);
    app.collector.current.model.active_parameters = Some(3_000_000_000);
    app.collector.current.model.bytes_per_pass = Some(2_400 * MIB);
    app.collector.current.model.quantization = Some("UD-Q4_K_XL".into());
    app.collector.current.model.kv_bytes_per_token_reported = Some(5_740);
    app.collector.current.model.kv_bytes_per_element = Some(1.015625);
    app.collector.current.model.sequence_state_bytes = Some(720 * MIB);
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
fn advisor_renders_parameter_combinations_for_active_model_without_synthetic_models() {
    let app = advisor_app();
    for (w, h) in [(80, 24), (120, 36), (170, 42), (240, 60)] {
        let rendered = render_app(&app, w, h);
        assert!(rendered.contains("4 Advisor"), "{w}x{h}:\n{rendered}");
        assert!(
            rendered.contains("parameter combinations"),
            "{w}x{h}:\n{rendered}"
        );
        assert!(rendered.contains("CTX \\ SLOT"), "{w}x{h}:\n{rendered}");
        assert!(
            rendered.contains("Splash parameters"),
            "{w}x{h}:\n{rendered}"
        );
        if w >= 120 && h >= 30 {
            assert!(
                rendered.contains("what-if scenarios"),
                "{w}x{h}:\n{rendered}"
            );
            assert!(rendered.contains("[ ] max quality"), "{w}x{h}:\n{rendered}");
            assert!(rendered.contains("ELSE "), "{w}x{h}:\n{rendered}");
            assert!(!rendered.contains("context→"), "{w}x{h}:\n{rendered}");
        }
        assert!(rendered.contains("q quit"), "{w}x{h}:\n{rendered}");
        assert!(!rendered.contains("FP16max"), "{w}x{h}:\n{rendered}");
        assert!(!rendered.contains("SLOTS★"), "{w}x{h}:\n{rendered}");
        assert!(!rendered.contains("SLOT★"), "{w}x{h}:\n{rendered}");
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
        assert!(
            rendered.contains("weight quant impact"),
            "{theme:?}:\n{rendered}"
        );
        assert!(
            rendered.contains("kv cache precision impact"),
            "{theme:?}:\n{rendered}"
        );
        assert!(
            rendered.contains("concurrency tradeoff"),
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
fn advisor_keys_and_mouse_scroll_switch_engines_quant_ctx_kv_slots_and_help() {
    let mut app = advisor_app();
    app.tab = 0;
    press(&mut app, KeyCode::Char('4'));
    assert_eq!(app.tab, 3);

    // Default focus is Context: Up / Down arrows select ctx immediately.
    assert_eq!(app.advisor.focus, AdvisorFocus::Context);
    assert_eq!(app.advisor.context_tokens(), 32_768);
    press(&mut app, KeyCode::Down);
    assert_eq!(app.advisor.context_tokens(), 65_536);
    press(&mut app, KeyCode::Up);
    assert_eq!(app.advisor.context_tokens(), 32_768);

    // Right arrow steps focus: Context -> Kv -> Slots -> Scenario.
    press(&mut app, KeyCode::Right);
    assert_eq!(app.advisor.focus, AdvisorFocus::Kv);
    press(&mut app, KeyCode::Down);
    assert_eq!(app.advisor.kv_precision, KvPrecision::Int4);
    press(&mut app, KeyCode::Up);
    assert_eq!(app.advisor.kv_precision, KvPrecision::Int8);

    press(&mut app, KeyCode::Right);
    assert_eq!(app.advisor.focus, AdvisorFocus::Slots);
    press(&mut app, KeyCode::Down);
    assert_eq!(app.advisor.concurrency(), 2);
    press(&mut app, KeyCode::Up);
    assert_eq!(app.advisor.concurrency(), 1);

    // Focus Scenario: Up/Down moves cursor; Enter and Space toggle multi-select checkboxes!
    press(&mut app, KeyCode::Right);
    assert_eq!(app.advisor.focus, AdvisorFocus::Scenario);
    assert_eq!(app.advisor.scenario_cursor, 0);
    assert_eq!(app.advisor.selected_scenarios, [false, false, false, false]);
    press(&mut app, KeyCode::Enter); // check [0] max quality
    assert_eq!(app.advisor.selected_scenarios, [true, false, false, false]);
    press(&mut app, KeyCode::Down); // cursor -> 1
    press(&mut app, KeyCode::Down); // cursor -> 2
    press(&mut app, KeyCode::Down); // cursor -> 3 (multi-user)
    assert_eq!(app.advisor.scenario_cursor, 3);
    press(&mut app, KeyCode::Char(' ')); // check [3] multi-user too!
    assert_eq!(app.advisor.selected_scenarios, [true, false, false, true]);
    assert!(app.advisor.concurrency() >= 2);
    let scenario_screen = render_app(&app, 150, 40);
    assert!(
        scenario_screen.contains("▸ what-if scenarios"),
        "{scenario_screen}"
    );
    assert!(
        scenario_screen.contains("[✓] max quality"),
        "{scenario_screen}"
    );
    assert!(
        scenario_screen.contains("[✓] multi-user"),
        "{scenario_screen}"
    );
    assert!(
        scenario_screen.contains("★ COMBINED (2):"),
        "{scenario_screen}"
    );
    assert!(scenario_screen.contains("2 goals"), "{scenario_screen}");
    // Uncheck both returns cleanly to live defaults.
    press(&mut app, KeyCode::Char(' '));
    press(&mut app, KeyCode::Up);
    press(&mut app, KeyCode::Up);
    press(&mut app, KeyCode::Up);
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.advisor.selected_scenarios, [false, false, false, false]);

    // Right wraps across Engine and Quant as well.
    press(&mut app, KeyCode::Right);
    assert_eq!(app.advisor.focus, AdvisorFocus::Engine);
    press(&mut app, KeyCode::Down);
    assert_eq!(app.advisor.engine_override, Some(EngineKind::LlamaCpp));
    let llama_screen = render_app(&app, 150, 40);
    assert!(
        llama_screen.contains("llama.cpp parameters"),
        "{llama_screen}"
    );
    assert!(llama_screen.contains("-fa on -ctk q8_0"), "{llama_screen}");
    assert!(llama_screen.contains("RAM/SPEED"), "{llama_screen}");

    press(&mut app, KeyCode::Right);
    assert_eq!(app.advisor.focus, AdvisorFocus::Quant);
    press(&mut app, KeyCode::Down);
    assert_eq!(app.advisor.quant_choice, QuantChoice::Q4);
    press(&mut app, KeyCode::Up);
    assert_eq!(app.advisor.quant_choice, QuantChoice::Current);

    // Direct jump keys `[` / `]` / `e` / `s` / `w` / `c` / `C` / `k` / `n` / `0`.
    press(&mut app, KeyCode::Char('['));
    assert_eq!(app.advisor.engine_override, Some(EngineKind::Splash));
    press(&mut app, KeyCode::Char('e'));
    assert_eq!(app.advisor.engine_override, Some(EngineKind::LlamaCpp));
    press(&mut app, KeyCode::Char('s'));
    assert_eq!(app.advisor.focus, AdvisorFocus::Scenario);
    assert_eq!(app.advisor.selected_scenario_count(), 1);
    press(&mut app, KeyCode::Char('w'));
    assert_eq!(app.advisor.quant_choice, QuantChoice::Q4);
    assert_eq!(app.advisor.selected_scenario_count(), 0);
    press(&mut app, KeyCode::Char('c'));
    press(&mut app, KeyCode::Char('C'));
    press(&mut app, KeyCode::Char('k'));
    press(&mut app, KeyCode::Char('n'));
    press(&mut app, KeyCode::Char('0'));
    assert_eq!(app.advisor.engine_override, None);
    assert_eq!(app.advisor.quant_choice, QuantChoice::Current);
    assert_eq!(app.advisor.context_tokens(), 32_768);
    assert_eq!(app.advisor.concurrency(), 1);
    assert_eq!(app.advisor.selected_scenario_count(), 0);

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

    // Help modal documents multi-select what-if goals.
    press(&mut app, KeyCode::Char('?'));
    let help = render_app(&app, 120, 38);
    assert!(
        help.contains("move between engine, quant, ctx, kv, slots, what-if"),
        "{help}"
    );
    assert!(
        help.contains("toggle multiple what-if goals to combine them live"),
        "{help}"
    );
    press(&mut app, KeyCode::Esc);

    press(&mut app, KeyCode::Char('5'));
    assert_eq!(app.tab, 4);
}
