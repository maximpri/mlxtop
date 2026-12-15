// SPDX-License-Identifier: MIT
use crate::advisor::{EngineKind, KvPrecision};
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
    app.collector.current.model.parameters = Some(35_000_000_000);
    app.collector.current.model.active_parameters = Some(3_000_000_000);
    app.collector.current.model.quantization = Some("Q6_K".into());
    app.collector.current.model.kv_bytes_per_token_reported = Some(48 * 1024);
    app.collector.current.model.kv_bytes_per_element = Some(1.015625);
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
fn advisor_renders_cleanly_at_wide_medium_and_compact_sizes_without_unusual_yellow() {
    let app = advisor_app();
    for (w, h) in [(80, 24), (120, 36), (170, 42), (240, 60)] {
        let rendered = render_app(&app, w, h);
        assert!(rendered.contains("4 Advisor"), "{w}x{h}:\n{rendered}");
        assert!(
            rendered.contains("model & quant fit"),
            "{w}x{h}:\n{rendered}"
        );
        assert!(
            rendered.contains("Splash parameters"),
            "{w}x{h}:\n{rendered}"
        );
        assert!(rendered.contains("q quit"), "{w}x{h}:\n{rendered}");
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
fn advisor_renders_across_all_five_themes() {
    let mut app = advisor_app();
    for theme in [
        Theme::Dark,
        Theme::Light,
        Theme::Contrast,
        Theme::Colorblind,
        Theme::Terminal,
    ] {
        app.theme = theme;
        let rendered = render_app(&app, 140, 38);
        assert!(
            rendered.contains("model & quant fit"),
            "{theme:?}:\n{rendered}"
        );
        assert!(
            rendered.contains("quantization tradeoffs"),
            "{theme:?}:\n{rendered}"
        );
    }
}

#[test]
fn advisor_keys_and_mouse_scroll_switch_engines_knobs_and_help() {
    let mut app = advisor_app();
    app.tab = 0;
    press(&mut app, KeyCode::Char('4'));
    assert_eq!(app.tab, 3);

    // Cycle engine forward and back across supported engines.
    press(&mut app, KeyCode::Right);
    assert_eq!(app.advisor.engine_override, Some(EngineKind::LlamaCpp));
    let llama_screen = render_app(&app, 150, 40);
    assert!(
        llama_screen.contains("llama.cpp parameters"),
        "{llama_screen}"
    );
    assert!(llama_screen.contains("-fa on -ctk q8_0"), "{llama_screen}");

    press(&mut app, KeyCode::Char('['));
    assert_eq!(app.advisor.engine_override, Some(EngineKind::Splash));

    // Context, KV quant, concurrency, and reset to auto.
    press(&mut app, KeyCode::Char('c'));
    assert_eq!(app.advisor.context_tokens(), 65_536);
    press(&mut app, KeyCode::Char('C'));
    assert_eq!(app.advisor.context_tokens(), 32_768);
    press(&mut app, KeyCode::Char('k'));
    assert_eq!(app.advisor.kv_precision, KvPrecision::Int4);
    press(&mut app, KeyCode::Char('n'));
    assert_eq!(app.advisor.concurrency(), 2);
    press(&mut app, KeyCode::Char('0'));
    assert_eq!(app.advisor.engine_override, None);

    // Scroll parameter advice on a compact screen via keys and mouse wheel.
    render_app(&app, 80, 24);
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::PageDown);
    press(&mut app, KeyCode::End);
    let end_scroll = app.advisor.scroll;
    press(&mut app, KeyCode::Up);
    assert!(app.advisor.scroll <= end_scroll);
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::ScrollDown,
        column: 10,
        row: 10,
        modifiers: KeyModifiers::NONE,
    });
    press(&mut app, KeyCode::Home);
    assert_eq!(app.advisor.scroll, 0);

    // Help modal documents Advisor keys.
    press(&mut app, KeyCode::Char('?'));
    let help = render_app(&app, 120, 38);
    assert!(
        help.contains("switch inference engine (17 supported)"),
        "{help}"
    );
    press(&mut app, KeyCode::Esc);

    // `5` opens Settings.
    press(&mut app, KeyCode::Char('5'));
    assert_eq!(app.tab, 4);
}
