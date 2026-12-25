// SPDX-License-Identifier: MIT
use super::*;
use crate::config::{config_interval, load_config_from, Thresholds};
use crate::sampler::{Sampler, SamplerCommand};
use crate::test_support::TempDir;
use crate::tests::{render_app, test_app};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

fn press(app: &mut App, codes: &[KeyCode]) {
    for code in codes {
        app.handle_key(KeyEvent::new(*code, KeyModifiers::NONE));
    }
}

fn type_text(app: &mut App, text: &str) {
    for c in text.chars() {
        press(app, &[KeyCode::Char(c)]);
    }
}

/// An app on the Settings tab, editing `config.json` in a scratch directory.
fn settings_app(dir: &TempDir) -> (App, Receiver<SamplerCommand>) {
    let (commands, command_receiver) = mpsc::channel();
    let (_views_sender, views) = mpsc::channel();
    let mut app = test_app(0);
    app.sampler = Sampler {
        commands,
        views,
        latest_view: Default::default(),
        handle: None,
        progress: Default::default(),
    };
    app.settings = Settings::new(dir.0.join("mlxtop/config.json"));
    press(&mut app, &[KeyCode::Char('5')]);
    assert_eq!(app.tab, 4);
    (app, command_receiver)
}

fn select(app: &mut App, key: &str) {
    app.settings.selected = FIELDS.iter().position(|f| f.key == key).unwrap();
}

fn file(dir: &TempDir) -> Value {
    serde_json::from_str(&fs::read_to_string(dir.0.join("mlxtop/config.json")).unwrap()).unwrap()
}

#[test]
fn every_config_key_has_a_field_and_every_field_round_trips() {
    // Each field's key must be one the config reads: a typo would save a key nothing uses.
    for field in FIELDS {
        let value = match field.kind {
            Kind::Temperature { default, .. }
            | Kind::Number { default, .. }
            | Kind::Rate { default } => Value::from(default),
            Kind::Toggle { default } => Value::from(!default),
            Kind::Url => Value::from("https://10.0.0.2:9000"),
            Kind::Host => Value::from("10.0.0.2"),
            Kind::Port => Value::from(9000),
            Kind::Secret => Value::from("test-key"),
            Kind::Choice { options, .. } => Value::from(options[1]),
        };
        let mut doc = Map::new();
        match field.key.split_once('.') {
            Some((object, key)) => doc.insert(object.into(), serde_json::json!({ key: value })),
            None => doc.insert(field.key.into(), value.clone()),
        };
        let config: Config = serde_json::from_value(Value::Object(doc)).unwrap();
        assert_ne!(config, Config::default(), "{} reaches Config", field.key);
        if field.kind == Kind::Secret {
            // A stored credential is never loaded back for editing or shown.
            assert_eq!(field.edit_text(&value), "");
            assert!(!field.display(&value).contains("test-key"));
            assert_eq!(field.parse(" test-key "), Ok(value));
            continue;
        }
        assert_eq!(
            field.parse(&field.edit_text(&value)),
            Ok(value),
            "{}",
            field.key
        );
    }
    // And every Config key is offered: adding a config field without a setting fails here.
    let every: Value = serde_json::from_str(crate::tests::CONFIG_WITH_EVERY_FIELD_SET).unwrap();
    for (key, value) in every.as_object().unwrap() {
        let keys: Vec<String> = match value {
            Value::Object(inner) => inner.keys().map(|k| format!("{key}.{k}")).collect(),
            _ => vec![key.clone()],
        };
        for key in keys {
            assert!(FIELDS.iter().any(|f| f.key == key), "{key} has no setting");
        }
    }
}

#[test]
fn values_are_checked_before_saving() {
    let field = |key: &str| FIELDS.iter().find(|f| f.key == key).unwrap();
    assert!(field("interval").parse("0").is_err());
    assert!(field("interval").parse("61").is_err());
    assert_eq!(field("interval").parse(" 5 "), Ok(Value::from(5)));
    assert!(field("history").parse("10").is_err());
    assert!(field("gpu_warn_load").parse("101").is_err());
    assert!(field("provider.port").parse("0").is_err());
    assert!(field("provider.host").parse("my host").is_err());
    assert!(field("provider.url").parse("not a url").is_err());
    assert!(field("provider.url").parse("ftp://10.0.0.1:8000").is_err());
    assert_eq!(
        field("provider.url").parse("https://192.168.50.132:8000/"),
        Ok(Value::from("https://192.168.50.132:8000"))
    );
    // Every supported engine in PROVIDER_CHOICES parses cleanly.
    for engine in crate::providers::PROVIDER_CHOICES {
        assert_eq!(
            field("provider.engine").parse(engine),
            Ok(Value::from(engine))
        );
    }
    assert!(field("swap_warn_rate").parse("-1").is_err());
    assert_eq!(
        field("swap_warn_rate").parse("0.5"),
        Ok(Value::from(MIB / 2))
    );
    assert_eq!(
        field("swap_warn_rate").display(&Value::from(16 * MIB)),
        "16 MiB/s"
    );
}

#[test]
fn editing_saves_the_file_applies_now_and_keeps_unknown_keys() {
    let dir = TempDir::new("settings-edit");
    dir.write(
        "mlxtop/config.json",
        r#"{"history": 400, "custom": "kept"}"#,
    );
    let (mut app, commands) = settings_app(&dir);
    press(&mut app, &[KeyCode::Char('5')]);
    assert_eq!(
        app.settings.value(app.settings.field()),
        None,
        "interval is unset"
    );

    select(&mut app, "interval");
    press(&mut app, &[KeyCode::Enter]);
    type_text(&mut app, "5");
    press(&mut app, &[KeyCode::Enter]);
    assert_eq!(app.settings.editing, None);
    assert!(matches!(app.settings.status, Some(Status::Saved(_))));
    assert_eq!(
        app.interval,
        Duration::from_secs(5),
        "applied without a restart"
    );
    let saved = file(&dir);
    assert_eq!(saved["interval"], 5);
    assert_eq!(saved["history"], 400);
    assert_eq!(
        saved["custom"], "kept",
        "keys Settings does not know survive"
    );
    let config = load_config_from(&dir.0.join("mlxtop/config.json"));
    assert_eq!(
        config_interval(&config),
        (5, false),
        "the next start reads it too"
    );
    let sent: Vec<_> = commands.try_iter().collect();
    assert!(sent
        .iter()
        .any(|c| matches!(c, SamplerCommand::SetInterval(d) if *d == Duration::from_secs(5))));
    assert!(sent
        .iter()
        .any(|c| matches!(c, SamplerCommand::SetConfig(_))));

    // A rate is typed in MiB/s and stored in bytes; thresholds change at once.
    select(&mut app, "swap_warn_rate");
    press(&mut app, &[KeyCode::Enter]);
    type_text(&mut app, "2");
    press(&mut app, &[KeyCode::Enter]);
    assert_eq!(file(&dir)["swap_warn_rate"], 2 * MIB);
    assert_eq!(app.thresholds.swap_warn_rate, 2 * MIB);

    // A nested key goes into its object, and resetting the last one removes the object.
    select(&mut app, "provider.port");
    press(&mut app, &[KeyCode::Enter]);
    type_text(&mut app, "9000");
    press(&mut app, &[KeyCode::Enter]);
    assert_eq!(file(&dir)["provider"]["port"], 9000);
    press(&mut app, &[KeyCode::Char('x')]);
    assert!(file(&dir).get("provider").is_none());

    // Left/Right steps provider.engine across all 17 supported engines + auto.
    select(&mut app, "provider.engine");
    press(&mut app, &[KeyCode::Right]);
    assert_eq!(file(&dir)["provider"]["engine"], "omlx");
    press(&mut app, &[KeyCode::Right]);
    assert_eq!(file(&dir)["provider"]["engine"], "splash");
    press(&mut app, &[KeyCode::Left]);
    assert_eq!(file(&dir)["provider"]["engine"], "omlx");
    press(&mut app, &[KeyCode::Char('x')]);
    assert!(file(&dir).get("provider").is_none());

    // x resets to the default by removing the key.
    select(&mut app, "interval");
    press(&mut app, &[KeyCode::Char('x')]);
    assert!(file(&dir).get("interval").is_none());
    assert_eq!(app.interval, Duration::from_secs(1));
}

#[test]
fn bad_input_is_refused_and_esc_cancels_without_quitting() {
    let dir = TempDir::new("settings-invalid");
    let (mut app, _commands) = settings_app(&dir);
    select(&mut app, "gpu_warn_load");
    press(&mut app, &[KeyCode::Enter]);
    type_text(&mut app, "150");
    press(&mut app, &[KeyCode::Enter]);
    assert!(matches!(app.settings.status, Some(Status::Error(_))));
    assert!(
        app.settings.editing.is_some(),
        "the edit stays open to correct"
    );
    assert!(
        !dir.0.join("mlxtop/config.json").exists(),
        "nothing written"
    );
    // Digits and q are text while editing, not view switches or quit.
    type_text(&mut app, "q2");
    assert_eq!(app.settings.editing.as_deref(), Some("150q2"));
    assert_eq!(app.tab, 4);
    press(&mut app, &[KeyCode::Esc]);
    assert!(app.settings.editing.is_none() && !app.quit_prompt && !app.quit);
    press(&mut app, &[KeyCode::Esc]);
    assert!(
        app.quit_prompt,
        "with no edit open, Esc asks to quit as elsewhere"
    );
}

#[test]
fn turning_alarms_off_clears_a_raised_alarm() {
    let dir = TempDir::new("settings-alarms");
    let (mut app, _commands) = settings_app(&dir);
    app.alert = Some(crate::app::ActiveAlert {
        state: "HEAVY PAGING".into(),
        summary: String::new(),
        time: String::new(),
    });
    select(&mut app, "alarms");
    press(&mut app, &[KeyCode::Enter]);
    assert_eq!(file(&dir)["alarms"], false);
    assert!(!app.alarms && app.alert.is_none());
    press(&mut app, &[KeyCode::Char(' ')]);
    assert_eq!(file(&dir)["alarms"], true);
    assert!(app.alarms);
}

#[test]
fn a_file_that_does_not_parse_is_never_overwritten() {
    let dir = TempDir::new("settings-broken");
    let broken = r#"{"interval": 2,,}"#;
    dir.write("mlxtop/config.json", broken);
    let (mut app, _commands) = settings_app(&dir);
    assert!(app.settings.broken.is_some());
    select(&mut app, "alarms");
    press(&mut app, &[KeyCode::Enter]);
    assert!(matches!(app.settings.status, Some(Status::Error(_))));
    assert_eq!(
        fs::read_to_string(dir.0.join("mlxtop/config.json")).unwrap(),
        broken
    );
    assert_eq!(app.thresholds, Thresholds::default());
}

#[test]
fn the_view_lists_every_setting_and_shows_the_file() {
    let dir = TempDir::new("settings-render");
    dir.write("mlxtop/config.json", r#"{"gpu_warn_load": 60}"#);
    let (mut app, _commands) = settings_app(&dir);
    let screen = render_app(&app, 120, 44);
    assert!(screen.contains("5 Settings"));
    let history = screen
        .lines()
        .find(|line| line.contains("History"))
        .unwrap();
    assert!(!history.contains("default"), "{history}");
    for heading in ["General", "Inference server", "Thresholds"] {
        assert!(screen.contains(heading), "{heading}");
    }
    select(&mut app, "gpu_warn_load");
    let screen = render_app(&app, 120, 44);
    assert!(screen.contains("60%"), "a set value");
    assert!(
        screen.contains("default 75%"),
        "and the default it replaces"
    );
    assert!(screen.contains("config.json"));
    // A long parent directory should never push the file name off screen.
    app.settings = Settings::new(dir.0.join("long".repeat(35)).join("mlxtop/config.json"));
    assert!(render_app(&app, 100, 32).contains("config.json"));
    // A short terminal scrolls the list to keep the selection visible.
    app.settings.selected = FIELDS.len() - 1;
    let screen = render_app(&app, 80, 24);
    assert!(screen.contains("Overview"));
}

#[cfg(unix)]
#[test]
fn saving_keeps_a_symlinked_config_linked_and_its_mode() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new("settings-symlink");
    let target = dir.write("dotfiles/mlxtop.json", "{\"interval\": 2}\n");
    fs::set_permissions(&target, fs::Permissions::from_mode(0o600)).unwrap();
    let link = dir.0.join("config.json");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    let settings = Settings::new(link.clone());
    let mut doc = serde_json::Map::new();
    doc.insert("interval".into(), serde_json::json!(3));
    settings.write(&doc).unwrap();
    assert!(fs::symlink_metadata(&link)
        .unwrap()
        .file_type()
        .is_symlink());
    assert!(fs::read_to_string(&target)
        .unwrap()
        .contains("\"interval\": 3"));
    let mode = fs::metadata(&target).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
}

#[test]
fn the_api_key_is_typed_as_dots_saved_privately_and_applied() {
    let dir = TempDir::new("settings-api-key");
    let (mut app, commands) = settings_app(&dir);
    select(&mut app, "api_key");
    let unset = render_app(&app, 120, 40);
    assert!(
        unset.contains("Inference server") && unset.contains("API key"),
        "{unset}"
    );
    press(&mut app, &[KeyCode::Enter]);
    type_text(&mut app, "sk-test-0123456789");
    // What was typed shows as dots, on the screen and nowhere else.
    let typing = render_app(&app, 120, 40);
    assert!(typing.contains("••••••••••••••••••▏"), "{typing}");
    assert!(!typing.contains("sk-test"), "{typing}");
    press(&mut app, &[KeyCode::Enter]);
    assert_eq!(file(&dir)["api_key"], "sk-test-0123456789");
    let saved = render_app(&app, 120, 40);
    assert!(saved.contains("API key set to ••••••••"), "{saved}");
    assert!(!saved.contains("sk-test"), "{saved}");
    // The sampler gets the key now, without a restart.
    let applied = std::iter::from_fn(|| commands.try_recv().ok())
        .filter_map(|command| match command {
            SamplerCommand::SetConfig(config) => Some(config),
            _ => None,
        })
        .last()
        .expect("a new config reaches the sampler");
    assert_eq!(applied.api_key().as_deref(), Some("sk-test-0123456789"));
    assert!(
        !format!("{applied:?}").contains("sk-test"),
        "Debug never prints it"
    );
    // A file holding a key is readable by its owner only.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.0.join("mlxtop/config.json");
        assert_eq!(
            fs::metadata(path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    // A refusal from the engine shows with the confirmation, not instead
    // of it.
    {
        use crate::runtime_diagnostics::ProbeIssue;
        let runtime = &mut app.collector.current.runtime;
        runtime.provider = Some("oMLX".into());
        runtime.credentials_present = true;
        runtime.record::<()>("/admin/api/login", Err(ProbeIssue::Http(401)));
    }
    let refused = render_app(&app, 120, 40);
    assert!(
        refused.contains("oMLX refused the key it was sent")
            && refused.contains("saved and applied"),
        "{refused}"
    );
    app.collector.current.runtime.probes.clear();
    // Editing again starts empty: the stored key is replaced, not shown.
    press(&mut app, &[KeyCode::Enter]);
    assert_eq!(app.settings.editing.as_deref(), Some(""));
    type_text(&mut app, "has space");
    press(&mut app, &[KeyCode::Enter]);
    assert!(matches!(app.settings.status, Some(Status::Error(_))));
    assert_eq!(file(&dir)["api_key"], "sk-test-0123456789");
    press(&mut app, &[KeyCode::Esc, KeyCode::Char('x')]);
    assert!(file(&dir).get("api_key").is_none(), "x removes the key");
}

#[test]
fn a_runtime_that_wants_a_key_opens_settings_once_to_ask_for_it() {
    use crate::runtime_diagnostics::{KeyNeed, ProbeIssue};
    let dir = TempDir::new("settings-key-prompt");
    let (mut app, _commands) = settings_app(&dir);
    press(&mut app, &[KeyCode::Char('1')]);
    assert_eq!(app.tab, 0);
    // Nothing asked for: no prompt.
    app.prompt_for_key();
    assert_eq!(app.tab, 0);
    assert!(!app.key_prompted);
    // oMLX answered, and its statistics want a key nobody gave.
    {
        let runtime = &mut app.collector.current.runtime;
        runtime.provider = Some("oMLX".into());
        runtime.endpoint = "http://127.0.0.1:8000".into();
        runtime.record::<()>("/admin/api/login", Err(ProbeIssue::CredentialsMissing));
        assert_eq!(runtime.key_need(), Some(KeyNeed::Missing));
    }
    // Not over something the user has open.
    app.help = true;
    app.prompt_for_key();
    assert_eq!(app.tab, 0);
    app.help = false;
    app.prompt_for_key();
    assert_eq!(app.tab, 4, "Settings opens");
    assert_eq!(app.settings.field().key, "api_key");
    assert_eq!(app.settings.editing.as_deref(), Some(""), "ready to type");
    let screen = render_app(&app, 120, 40);
    assert!(
        screen.contains("oMLX at http://127.0.0.1:8000 asks for an API key"),
        "{screen}"
    );
    // On a small terminal the request still leads the box.
    let small = render_app(&app, 80, 24);
    assert!(small.contains("asks for an API key"), "{small}");
    // Typing and Enter saves it; the prompt is not repeated this session.
    type_text(&mut app, "sk-test-key");
    press(&mut app, &[KeyCode::Enter]);
    assert_eq!(file(&dir)["api_key"], "sk-test-key");
    press(&mut app, &[KeyCode::Char('1')]);
    app.prompt_for_key();
    assert_eq!(app.tab, 0, "asked once");

    // A refused key asks too, and says so; Esc carries on without it.
    let (mut app, _commands) = settings_app(&dir);
    press(&mut app, &[KeyCode::Char('1')]);
    {
        let runtime = &mut app.collector.current.runtime;
        runtime.provider = Some("llama.cpp".into());
        runtime.endpoint = "http://127.0.0.1:8080".into();
        runtime.credentials_present = true;
        runtime.record::<()>("/metrics", Err(ProbeIssue::Http(401)));
        assert_eq!(runtime.key_need(), Some(KeyNeed::Rejected));
        // Without a key sent, the same answer means one is wanted.
        runtime.credentials_present = false;
        assert_eq!(runtime.key_need(), Some(KeyNeed::Missing));
        runtime.credentials_present = true;
    }
    app.prompt_for_key();
    assert_eq!(app.tab, 4);
    let screen = render_app(&app, 120, 40);
    assert!(screen.contains("refused the API key"), "{screen}");
    press(&mut app, &[KeyCode::Esc]);
    assert_eq!(app.settings.editing, None);
    assert!(!app.quit_prompt, "Esc leaves the field, not the app");
    // A runtime that is merely down asks for nothing.
    let mut down = crate::runtime_diagnostics::RuntimeReport::default();
    down.record::<()>("/health", Err(ProbeIssue::Transport));
    assert_eq!(down.key_need(), None);
}

#[test]
fn temperature_unit_changes_the_current_reading_and_persists() {
    let dir = TempDir::new("temperature-unit");
    let (mut app, _receiver) = settings_app(&dir);
    app.collector.current.thermal = "71°C measured".into();
    select(&mut app, "temperature_unit");
    press(&mut app, &[KeyCode::Enter]);
    assert_eq!(file(&dir)["temperature_unit"], "fahrenheit");
    assert_eq!(app.collector.current.thermal_display(), "160°F measured");
    assert_eq!(app.collector.current.hottest_celsius(), Some(71));
    press(&mut app, &[KeyCode::Backspace]);
    assert_eq!(app.collector.current.thermal_display(), "71°C measured");
}

#[test]
fn temperature_edits_use_the_visible_unit_and_keep_the_two_sensors_independent() {
    let dir = TempDir::new("thermal-thresholds");
    let (mut app, _commands) = settings_app(&dir);
    select(&mut app, "temperature_unit");
    press(&mut app, &[KeyCode::Enter]);
    select(&mut app, "gpu_temp_warm_c");
    let screen = render_app(&app, 100, 30);
    assert!(
        screen.contains("GPU warm") && screen.contains("167°F"),
        "{screen}"
    );
    press(&mut app, &[KeyCode::Enter]);
    type_text(&mut app, "155");
    press(&mut app, &[KeyCode::Enter]);
    let c = file(&dir)["gpu_temp_warm_c"].as_f64().unwrap();
    assert!((c - 68.3333333333).abs() < 0.000001);
    let t = app.collector.current.chart_thresholds;
    assert_eq!(t.gpu_temp_tone(68), crate::domain::Tone::Green);
    assert_eq!(t.gpu_temp_tone(69), crate::domain::Tone::Yellow);
    assert_eq!(t.cpu_grade(69).1, crate::domain::Tone::Green);
    press(&mut app, &[KeyCode::Enter]);
    assert_eq!(app.settings.editing.as_deref(), Some("155"));
    press(&mut app, &[KeyCode::Esc]);
    select(&mut app, "gpu_temp_hot_c");
    press(&mut app, &[KeyCode::Enter]);
    type_text(&mut app, "150");
    press(&mut app, &[KeyCode::Enter]);
    assert!(matches!(app.settings.status, Some(Status::Error(_))));
    assert!(file(&dir).get("gpu_temp_hot_c").is_none());
    press(&mut app, &[KeyCode::Esc]);
    select(&mut app, "temperature_unit");
    press(&mut app, &[KeyCode::Enter]);
    select(&mut app, "gpu_temp_warm_c");
    let screen = render_app(&app, 100, 30);
    assert!(
        screen.contains("68.3°C") && screen.contains("default 75°C"),
        "{screen}"
    );
    press(&mut app, &[KeyCode::Char('x')]);
    assert_eq!(app.thresholds.gpu_temp_warm_c, 75.0);
    assert!(file(&dir).get("gpu_temp_warm_c").is_none());
}

#[test]
fn threshold_edits_check_ranges_and_order_before_writing() {
    let dir = TempDir::new("threshold-order");
    let (mut app, _commands) = settings_app(&dir);
    for (key, text) in [
        ("cpu_temp_warm_c", "85"),
        ("gpu_temp_hot_c", "72"),
        ("cpu_temp_hot_c", "500"),
        ("gpu_temp_warm_c", "NaN"),
        ("cpu_warn_load", "92"),
        ("gpu_memory_critical", "85"),
        ("cache_good_percent", "10"),
        ("cache_graded_prompt", "0"),
        ("paging_active_rate", "1"),
        ("file_thrash_samples", "256"),
    ] {
        select(&mut app, key);
        press(&mut app, &[KeyCode::Enter]);
        type_text(&mut app, text);
        press(&mut app, &[KeyCode::Enter]);
        assert!(
            matches!(app.settings.status, Some(Status::Error(_))),
            "{key}"
        );
        press(&mut app, &[KeyCode::Esc]);
    }
    assert!(!dir.0.join("mlxtop/config.json").exists());
}

#[test]
fn page_keys_reach_threshold_groups_with_the_whole_group_in_view() {
    let dir = TempDir::new("threshold-navigation");
    let (mut app, _commands) = settings_app(&dir);
    select(&mut app, "journal.thermal");
    for (key, label) in [
        ("cpu_temp_warm_c", "GPU hot"),
        ("cpu_warn_load", "Memory critical"),
        ("cache_low_percent", "Grade prompts from"),
        ("tight_free_percent", "Heavy file paging after"),
    ] {
        press(&mut app, &[KeyCode::PageDown]);
        assert_eq!(app.settings.field().key, key);
        let screen = render_app(&app, 100, 26);
        assert!(
            screen.contains(app.settings.field().section) && screen.contains(label),
            "{screen}"
        );
    }
    press(&mut app, &[KeyCode::PageUp]);
    assert_eq!(app.settings.field().key, "cache_low_percent");
    assert!(!dir.0.join("mlxtop/config.json").exists());
}

#[test]
fn a_long_access_token_alone_is_saved_intact() {
    let dir = TempDir::new("settings-token");
    let (mut app, _commands) = settings_app(&dir);
    select(&mut app, "api_key");
    let token = format!("test.{}.end", "abcd".repeat(300));
    press(&mut app, &[KeyCode::Enter]);
    type_text(&mut app, &token);
    press(&mut app, &[KeyCode::Enter]);
    assert_eq!(file(&dir)["api_key"].as_str().unwrap().len(), token.len());
    assert_eq!(file(&dir)["api_key"], token);
}

#[test]
fn pasting_on_api_key_waits_for_enter_and_never_executes_shortcuts() {
    use crossterm::event::Event;
    let dir = TempDir::new("token-paste");
    let (mut app, _commands) = settings_app(&dir);
    select(&mut app, "api_key");
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 30)).unwrap();
    let key = |code| Event::Key(KeyEvent::new(code, KeyModifiers::NONE));
    let mut events = [
        Event::Paste("q5x.secret-token\r\n".into()),
        key(KeyCode::Enter),
        key(KeyCode::Char('q')),
    ]
    .into_iter();
    crate::terminal::run_app(&mut terminal, &mut app, &mut |_| {
        let event = events.next().expect("missing quit");
        if matches!(event, Event::Key(k) if k.code == KeyCode::Enter) {
            assert!(!dir.0.join("mlxtop/config.json").exists());
        }
        Ok(Some(event))
    })
    .unwrap();
    assert_eq!(file(&dir)["api_key"], "q5x.secret-token");
    assert!(!render_app(&app, 100, 30).contains("secret-token"));
}

#[test]
fn blank_endpoint_fields_restore_auto_for_token_only_setup() {
    let dir = TempDir::new("token-auto");
    let (mut app, _commands) = settings_app(&dir);
    for (key, value) in [
        ("provider.host", "localhost"),
        ("provider.port", "8000"),
        ("provider.url", "http://localhost"),
    ] {
        select(&mut app, key);
        press(&mut app, &[KeyCode::Enter]);
        type_text(&mut app, value);
        press(&mut app, &[KeyCode::Enter, KeyCode::Enter]);
        for _ in value.chars() {
            press(&mut app, &[KeyCode::Backspace]);
        }
        press(&mut app, &[KeyCode::Enter]);
        assert!(app.settings.editing.is_none(), "{key}");
        assert!(file(&dir).get("provider").is_none());
    }
    select(&mut app, "api_key");
    app.handle_paste("standalone");
    press(&mut app, &[KeyCode::Enter]);
    assert_eq!(file(&dir), serde_json::json!({"api_key":"standalone"}));
}

#[test]
fn token_save_checks_supplied_endpoint_fields_before_writing() {
    let field = |key: &str| FIELDS.iter().find(|f| f.key == key).unwrap();
    for (provider, label) in [
        (serde_json::json!({"host":"http://example.org"}), "Host"),
        (serde_json::json!({"port":0}), "Port"),
        (
            serde_json::json!({"url":"http://localhost:99999"}),
            "Endpoint URL",
        ),
    ] {
        let dir = TempDir::new("token-validation");
        let (mut app, _commands) = settings_app(&dir);
        app.settings.doc.insert("provider".into(), provider);
        select(&mut app, "api_key");
        app.handle_paste("fake-test-token");
        press(&mut app, &[KeyCode::Enter]);
        assert!(!app.settings.path.exists());
        assert!(
            matches!(&app.settings.status,Some(Status::Error(reason)) if reason.contains(label))
        );
        let screen = render_app(&app, 80, 24);
        assert!(
            screen.contains(label) && !screen.contains("fake-test-token"),
            "{screen}"
        );
    }
    for valid in ["127.0.0.1", "::1", "[::1]", "server.local", "my_host"] {
        assert!(field("provider.host").parse(valid).is_ok());
    }
    for invalid in [
        "999.0.0.1",
        "localhost:8000",
        "name/path",
        "name@host",
        "http://host",
    ] {
        assert!(field("provider.host").parse(invalid).is_err());
    }
}

#[test]
fn each_endpoint_override_is_optional_when_saving_a_key() {
    for provider in [
        serde_json::json!({"host":"localhost"}),
        serde_json::json!({"port":8000}),
        serde_json::json!({"host":"", "url":""}),
        serde_json::json!({"url":"http://[::1]:8000", "host":"ignored:8000"}),
    ] {
        let dir = TempDir::new("key-overrides");
        let (mut app, _commands) = settings_app(&dir);
        app.settings.doc.insert("provider".into(), provider.clone());
        select(&mut app, "api_key");
        app.handle_paste("example");
        press(&mut app, &[KeyCode::Enter]);
        assert_eq!(
            file(&dir),
            serde_json::json!({"api_key":"example","provider":provider})
        );
    }
}
