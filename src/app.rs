// SPDX-License-Identifier: MIT
//! Application state, input handling, selection and critical-alarm lifecycle.
use crate::analysis::signal_summary;
use crate::chart_navigation;
use crate::chart_navigation::Chart;
use crate::collector::CollectorView;
use crate::config::{config_history, config_interval, config_path, Config, Thresholds};
use crate::domain::{EventKind, LlmProcess, Sample, SignalEvent};
use crate::logging::{diagnostics_log, log_field};
use crate::sampler::{Sampler, SamplerCommand};
use crate::settings::Settings;
use crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use std::io::{stdout, Write};
use std::sync::mpsc::TryRecvError;
use std::time::{Duration, Instant};

/// Two left clicks on one chart within this time enlarge or restore it.
const DOUBLE_CLICK: Duration = Duration::from_millis(400);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum JournalFilter {
    All,
    Llm,
    Pressure,
    Paging,
    Gpu,
    Thermal,
    System,
    /// The rows about one conversation's requests: the `n`th conversation the
    /// Journal has seen ([`App::journal_conversations`]).
    Conversation(usize),
}

impl JournalFilter {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::All => "ALL",
            Self::Llm => "LLM",
            Self::Pressure => "PRESSURE",
            Self::Paging => "PAGING",
            Self::Gpu => "GPU",
            Self::Thermal => "THERMAL",
            Self::System => "SYSTEM",
            Self::Conversation(_) => "SESSION",
        }
    }

    pub(crate) fn next(self) -> Self {
        match self {
            Self::All => Self::Llm,
            Self::Llm => Self::Pressure,
            Self::Pressure => Self::Paging,
            Self::Paging => Self::Gpu,
            Self::Gpu => Self::Thermal,
            Self::Thermal => Self::System,
            Self::System | Self::Conversation(_) => Self::All,
        }
    }

    pub(crate) fn previous(self) -> Self {
        match self {
            Self::All | Self::Conversation(_) => Self::System,
            Self::Llm => Self::All,
            Self::Pressure => Self::Llm,
            Self::Paging => Self::Pressure,
            Self::Gpu => Self::Paging,
            Self::Thermal => Self::Gpu,
            Self::System => Self::Thermal,
        }
    }

    pub(crate) fn matches(self, kind: EventKind) -> bool {
        match self {
            Self::All => true,
            Self::Llm => matches!(kind, EventKind::Llm | EventKind::Queue),
            Self::Pressure => kind == EventKind::Pressure,
            Self::Paging => kind == EventKind::Paging,
            Self::Gpu => kind == EventKind::Gpu,
            Self::Thermal => kind == EventKind::Thermal,
            Self::System => kind == EventKind::System,
            // A conversation's rows are chosen by their conversation, not their kind.
            Self::Conversation(_) => false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TopSort {
    Rss,
    Cpu,
    Pid,
    Name,
    /// By compressed memory: offered after `Name` where the OS gives each
    /// process's (macOS, with `compressed_processes` on).
    Compressed,
}

impl TopSort {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Rss => "RSS",
            Self::Cpu => "CPU",
            Self::Pid => "PID",
            Self::Name => "NAME",
            Self::Compressed => "COMPRESSED",
        }
    }

    pub(crate) fn next(self) -> Self {
        match self {
            Self::Rss => Self::Cpu,
            Self::Cpu => Self::Pid,
            Self::Pid => Self::Name,
            Self::Name | Self::Compressed => Self::Rss,
        }
    }
}

/// A raised aggressive-paging alert. It survives until the user acknowledges
/// it or the paging episode ends, whichever comes first.
pub(crate) struct ActiveAlert {
    pub(crate) state: String,
    pub(crate) summary: String,
    pub(crate) time: String,
}

/// Critical host conditions, deliberately excluding GPU utilization.
pub(crate) fn is_critical_state(state: &str) -> bool {
    matches!(
        state,
        "MEMORY BOTTLENECK" | "SWAP THRASHING" | "HEAVY PAGING" | "PAGE-IN RECOVERY"
    )
}

pub(crate) fn critical_state(sample: &Sample) -> Option<&str> {
    // A reported critical memory condition is valid even if another counter
    // is unavailable and the overall classifier says DATA LIMITED.
    if sample.pressure == "RED" {
        Some("MEMORY BOTTLENECK")
    } else {
        is_critical_state(&sample.impact).then_some(sample.impact.as_str())
    }
}

/// Calm samples in a row that end a critical episode and re-arm the bell.
const CALM_SAMPLES_TO_REARM: u32 = 3;

pub(crate) fn critical_summary(sample: &Sample) -> String {
    if critical_state(sample) == Some("MEMORY BOTTLENECK") {
        format!("critical memory pressure · {}", sample.memory_use_label())
    } else {
        signal_summary(sample)
    }
}

/// BEL passes through the alternate screen to the terminal emulator, so the
/// user's audible/visual bell setting decides how the alert sounds. Called
/// between frames only: writing mid-draw could interleave with the buffer.
pub(crate) fn ring_terminal_bell() {
    write_terminal_bell(&mut stdout());
}

pub(crate) fn write_terminal_bell(out: &mut impl Write) {
    let _ = out.write_all(b"\x07");
    let _ = out.flush();
}

pub(crate) struct App {
    pub(crate) collector: CollectorView,
    pub(crate) sampler: Sampler,
    pub(crate) interval: Duration,
    pub(crate) paused: bool,
    pub(crate) tab: usize,
    pub(crate) top_sort: TopSort,
    pub(crate) top_filter: String,
    pub(crate) top_filtering: bool,
    pub(crate) top_selected: usize,
    pub(crate) journal_filter: JournalFilter,
    pub(crate) journal_scroll: usize,
    /// The furthest the Journal could scroll when last drawn (rows wrap).
    pub(crate) journal_max_scroll: std::cell::Cell<usize>,
    /// Whether this run has already opened Settings to ask for the
    /// inference engine's key.
    pub(crate) key_prompted: bool,
    /// The terminal was too small for the dashboard when last drawn.
    pub(crate) compact: std::cell::Cell<bool>,
    pub(crate) request_scroll: usize,
    pub(crate) charts: chart_navigation::Navigation,
    pub(crate) gpu_selected: usize,
    pub(crate) gpu_sensors: bool,
    pub(crate) help: bool,
    /// The session summary overlay.
    pub(crate) summary_open: bool,
    pub(crate) inspector: Option<crate::inspect::Inspector>,
    /// What limits this server (`b`): the run's findings, ranked.
    pub(crate) limits_open: bool,
    pub(crate) limits_scroll: u16,
    pub(crate) limits_max_scroll: std::cell::Cell<u16>,
    pub(crate) diagnostics_open: bool,
    pub(crate) diagnostics_scroll: u16,
    pub(crate) diagnostics_max_scroll: std::cell::Cell<u16>,
    pub(crate) quit: bool,
    /// Esc at the top level asks before quitting, because quitting discards the run's history.
    pub(crate) quit_prompt: bool,
    /// `r` asks before clearing the run, and offers to forget the usual
    /// speeds kept across runs too.
    pub(crate) reset_prompt: bool,
    /// Whether usual speeds are kept across runs (`baselines` in the config).
    pub(crate) baselines: bool,
    /// The colour scheme every frame is drawn in (`theme` in the config).
    pub(crate) theme: crate::theme::Theme,
    pub(crate) temperature_unit: crate::temperature::Unit,
    /// Detected terminal capabilities (local enhanced visuals vs standard/SSH).
    pub(crate) terminal_caps: crate::terminal_caps::TerminalCaps,
    pub(crate) sampler_disconnected: bool,
    /// When the last sample arrived from the sampler.
    pub(crate) last_view_at: Instant,
    pub(crate) alert: Option<ActiveAlert>,
    pub(crate) alert_bells: usize,
    /// Rings the terminal bell; replaced in tests so no BEL reaches stdout.
    pub(crate) bell: fn(),
    pub(crate) critical_episode: bool,
    /// Non-critical samples in a row since the last critical one: an episode
    /// ends after three, the count the slowdown rule uses to end.
    pub(crate) calm_samples: u32,
    /// Whether critical conditions ring the bell and raise the banner (`alarms` in the config).
    pub(crate) alarms: bool,
    pub(crate) thresholds: Thresholds,
    pub(crate) settings: Settings,
    pub(crate) advisor: crate::advisor::AdvisorState,
    /// Whether terminal mouse capture is enabled (`false` = terminal native
    /// text selection & copy; press `m` anywhere to toggle live).
    pub(crate) mouse_capture: bool,
    pub(crate) mouse_capture_sent: std::cell::Cell<bool>,
    /// The last left click on a chart, to recognise a double click.
    pub(crate) last_click: Option<(Instant, Chart)>,
}

impl App {
    pub(crate) fn new(interval: u64, history: usize, config: Config) -> Self {
        let sampler = Sampler::spawn(Duration::from_secs(interval), history, config.clone());
        Self::with_sampler(interval, history, config, sampler)
    }

    pub(crate) fn with_sampler(
        interval: u64,
        _history: usize,
        config: Config,
        sampler: Sampler,
    ) -> Self {
        let interval = Duration::from_secs(interval);
        let thresholds = Thresholds::from_config(&config);
        Self {
            collector: CollectorView {
                platform: crate::simulation::PREVIEW
                    .get()
                    .map(|p| p.target)
                    .unwrap_or_default(),
                ..Default::default()
            },
            sampler,
            interval,
            paused: false,
            tab: 0,
            top_sort: TopSort::Rss,
            top_filter: String::new(),
            top_filtering: false,
            top_selected: 0,
            journal_filter: JournalFilter::All,
            journal_scroll: 0,
            journal_max_scroll: Default::default(),
            key_prompted: false,
            compact: Default::default(),
            request_scroll: 0,
            charts: {
                let charts = chart_navigation::Navigation::default();
                charts
                    .pointer_shapes
                    .set(config.pointer_shapes.unwrap_or(true));
                charts
            },
            gpu_selected: 0,
            gpu_sensors: false,
            help: false,
            summary_open: false,
            inspector: None,
            limits_open: false,
            limits_scroll: 0,
            limits_max_scroll: Default::default(),
            diagnostics_open: false,
            diagnostics_scroll: 0,
            diagnostics_max_scroll: Default::default(),
            quit: false,
            quit_prompt: false,
            reset_prompt: false,
            baselines: config.baselines.unwrap_or(true),
            theme: theme_of(&config),
            temperature_unit: crate::temperature::Unit::from_config(&config),
            terminal_caps: crate::terminal_caps::TerminalCaps::detect(),
            sampler_disconnected: false,
            last_view_at: Instant::now(),
            alert: None,
            alert_bells: 0,
            bell: ring_terminal_bell,
            critical_episode: false,
            calm_samples: 0,
            alarms: config.alarms.unwrap_or(true),
            thresholds,
            settings: Settings::new(config_path()),
            advisor: crate::advisor::AdvisorState::default(),
            mouse_capture: config.mouse_capture(),
            mouse_capture_sent: std::cell::Cell::new(config.mouse_capture()),
            last_click: None,
        }
    }

    /// The first time the inference engine asks for a key mlxtop does not
    /// have, or refuses the one in the config: open Settings on the key,
    /// ready to type. Once a run, and never over something the user has
    /// open; Esc carries on without it.
    pub(crate) fn prompt_for_key(&mut self) {
        use crate::runtime_diagnostics::KeyNeed;
        if self.key_prompted {
            return;
        }
        let runtime = &self.collector.current.runtime;
        let Some(need) = runtime.key_need() else {
            return;
        };
        let busy = self.overlay_open() || self.top_filtering || self.settings.editing.is_some();
        if busy {
            return;
        }
        self.key_prompted = true;
        // A refused key from the environment is not Settings' to replace.
        let from_environment = !cfg!(test)
            && std::env::var("MLXTOP_PROVIDER_API_KEY").is_ok_and(|key| !key.trim().is_empty());
        if need == KeyNeed::Rejected && from_environment {
            return;
        }
        let engine = runtime
            .provider
            .clone()
            .unwrap_or_else(|| "The inference engine".into());
        let asks = match need {
            KeyNeed::Missing => "asks for an API key",
            KeyNeed::Rejected => "refused the API key it was sent",
        };
        let notice = format!(
            "{engine} at {} {asks}. Type or paste it, then Enter. Esc skips it; live rates stay off.",
            runtime.endpoint
        );
        self.tab = 4;
        self.charts.expanded = false;
        self.settings.reload();
        self.settings.select("api_key");
        if self.settings.broken.is_none() {
            self.settings.start_editing();
        }
        self.settings.status = Some(crate::settings::Status::Notice(notice));
        diagnostics_log("INFO", "api_key_prompt", format!("need={need:?}"));
    }

    /// Apply a sampled view to both interactive and headless dashboards.
    pub(crate) fn receive_view(&mut self, view: CollectorView) {
        self.track_critical_alert(&view);
        self.gpu_selected = self
            .collector
            .current
            .gpus
            .get(self.gpu_selected)
            .and_then(|selected| {
                view.current
                    .gpus
                    .iter()
                    .position(|gpu| gpu.uuid == selected.uuid)
            })
            .unwrap_or_else(|| {
                self.gpu_selected
                    .min(view.current.gpus.len().saturating_sub(1))
            });
        self.collector = view;
        if crate::simulation::finished(self.collector.current.sequence) {
            self.paused = true;
        }
        if let Some(inspector) = &mut self.inspector {
            inspector.fill_if_empty(&self.collector.timeline);
        }
        if !self.collector.runtime_seen {
            self.focus_a_shown_chart();
        }
        self.collector.current.temperature_unit = self.temperature_unit;
        self.collector.current.chart_thresholds = self.thresholds;
        self.sampler_disconnected = false;
        self.last_view_at = Instant::now();
        self.prompt_for_key();
    }

    /// Drain new views and report whether the screen needs repainting.
    pub(crate) fn tick(&mut self) -> bool {
        if self.inspector.as_ref().is_some_and(|i| i.is_replay()) {
            return false;
        }
        let mut changed = false;
        loop {
            match self.sampler.try_recv_latest() {
                Ok(view) => {
                    self.receive_view(view);
                    changed = true;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    if !self.sampler_disconnected {
                        diagnostics_log(
                            "ERROR",
                            "sampler_disconnected",
                            "no_more_samples_received",
                        );
                        self.sampler_disconnected = true;
                        changed = true;
                    }
                    break;
                }
            }
        }
        changed
    }

    /// How long sampling has been silent, when it is: the sampler has
    /// stopped, or (not paused) no sample has come for three intervals.
    pub(crate) fn sampling_silent(&self) -> Option<Duration> {
        let age = self.last_view_at.elapsed();
        let limit = (self.interval * 3).max(Duration::from_secs(5));
        (self.sampler_disconnected || (!self.paused && age > limit)).then_some(age)
    }

    /// Ring once per critical episode. Acknowledgment silences the episode;
    /// recovery re-arms it. Escalation refreshes the banner without repeating.
    pub(crate) fn track_critical_alert(&mut self, view: &CollectorView) {
        if !self.alarms {
            return;
        }
        let state = critical_state(&view.current);
        if state.is_none() && matches!(view.current.impact.as_str(), "SAMPLING" | "DATA LIMITED") {
            return;
        }
        let newly_critical = state.is_some() && !self.critical_episode;
        if state.is_some() {
            self.critical_episode = true;
            self.calm_samples = 0;
        } else {
            self.calm_samples += 1;
            // One calm sample between bursts is not a recovery.
            if self.calm_samples < CALM_SAMPLES_TO_REARM {
                return;
            }
            self.critical_episode = false;
        }
        if let Some(alert) = &mut self.alert {
            if let Some(state) = state {
                if alert.state != state {
                    alert.time = view.current.updated.clone();
                }
                alert.state = state.into();
                alert.summary = critical_summary(&view.current);
            } else {
                diagnostics_log(
                    "INFO",
                    "critical_alert_cleared",
                    format!("state={}", log_field(&alert.state)),
                );
                self.alert = None;
            }
            return;
        }
        if let Some(state) = state.filter(|_| newly_critical) {
            let summary = critical_summary(&view.current);
            diagnostics_log(
                "WARN",
                "critical_alert_raised",
                format!("state={} summary={}", log_field(state), log_field(&summary)),
            );
            (self.bell)();
            self.alert_bells += 1;
            self.alert = Some(ActiveAlert {
                state: state.into(),
                summary,
                time: view.current.updated.clone(),
            });
        }
    }

    fn select_gpu(&mut self, key: char) {
        self.gpu_selected = if key == '[' {
            self.gpu_selected.saturating_sub(1)
        } else {
            self.gpu_selected
                .saturating_add(1)
                .min(self.collector.current.gpus.len().saturating_sub(1))
        };
    }

    pub(crate) fn handle_key(&mut self, key: KeyEvent) {
        if key.kind != KeyEventKind::Press {
            return;
        }
        // Caps Lock or Shift: Q quits as q does, except where a key is
        // typed as text (the process filter, a Settings value). A Cyrillic
        // or Greek layout's letter acts as the Latin key it sits on.
        let typing =
            self.inspector.is_none() && (self.top_filtering || self.settings.editing.is_some());
        let key = match key.code {
            KeyCode::Char(typed) if !typing => match crate::key_layout::latin(typed) {
                Some(latin) => KeyEvent {
                    code: KeyCode::Char(latin),
                    ..key
                },
                None => key,
            },
            _ => key,
        };
        let key = if key.code == KeyCode::Char('Q') && !typing {
            KeyEvent {
                code: KeyCode::Char('q'),
                modifiers: key.modifiers - KeyModifiers::SHIFT,
                ..key
            }
        } else {
            key
        };
        let ctrl_c =
            key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL);
        if let Some(inspector) = &mut self.inspector {
            match key.code {
                _ if ctrl_c || key.code == KeyCode::Char('q') => self.quit = true,
                KeyCode::Char('t') if inspector.review.is_some() => {
                    if let Some((ctx, slots, kv)) = inspector.preview(&self.collector.timeline) {
                        self.advisor.context_index = ctx;
                        self.advisor.context_follows_live = false;
                        self.advisor.concurrency_index = slots;
                        self.advisor.kv_precision = kv;
                        self.advisor.kv_follows_live = false;
                        self.advisor.scroll = 0;
                        self.inspector = None;
                    }
                }
                KeyCode::Esc | KeyCode::Char('i' | 'f') if inspector.review.is_some() => {
                    if inspector.review.take().is_some_and(|r| r.from_advisor) {
                        self.inspector = None;
                    }
                }
                KeyCode::Esc | KeyCode::Char('i') if inspector.is_replay() => self.quit = true,
                KeyCode::Esc | KeyCode::Char('i') => self.inspector = None,
                KeyCode::Char('m') => self.set_mouse_capture(!self.mouse_capture),
                code => inspector.navigate(code),
            }
            return;
        }
        // Below the dashboard's size the digest is drawn, whatever the view,
        // and only what it shows acts: quitting, pausing (its verdict says
        // PAUSED), Inspect, GPU selection, acknowledging alarms and opening help. A
        // key whose effect cannot be seen must not act: r clears the
        // run's history, a digit changes a view nobody sees, and Space
        // would toggle a setting if the Settings view were the one hidden.
        if self.compact.get() && !self.quit_prompt && !self.reset_prompt {
            // No diagnostics, no session summary, no text being typed: a
            // key acts on the digest, not on something left open under it.
            self.diagnostics_open = false;
            self.summary_open = false;
            self.limits_open = false;
            let quit_key = ctrl_c || matches!(key.code, KeyCode::Char('q' | 'Q'));
            if self.help {
                if quit_key {
                    self.quit = true;
                } else if matches!(key.code, KeyCode::Char('?' | 'h') | KeyCode::Esc) {
                    self.help = false;
                }
                return;
            }
            match key.code {
                _ if quit_key => self.quit = true,
                KeyCode::Char(key @ ('[' | ']')) if self.multi_gpu() => self.select_gpu(key),
                KeyCode::Esc | KeyCode::Char('p' | ' ' | 'i' | 'a' | '?' | 'h') => {
                    self.handle_global_action(key)
                }
                _ => {}
            }
            return;
        }
        if self.quit_prompt {
            self.quit_prompt = false;
            if ctrl_c || matches!(key.code, KeyCode::Char('y' | 'Y' | 'q') | KeyCode::Enter) {
                self.quit = true;
            }
            return;
        }
        // Any key answers the reset prompt; only y (or Enter) and f act.
        if self.reset_prompt {
            self.reset_prompt = false;
            match key.code {
                _ if ctrl_c => self.quit = true,
                KeyCode::Char('y' | 'Y') | KeyCode::Enter => self.reset(false),
                KeyCode::Char('f' | 'F') if self.baselines => self.reset(true),
                _ => {}
            }
            return;
        }
        if self.diagnostics_open {
            let scroll = self
                .diagnostics_scroll
                .min(self.diagnostics_max_scroll.get());
            match key.code {
                KeyCode::Char('d') | KeyCode::Esc => self.diagnostics_open = false,
                KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    self.quit = true
                }
                KeyCode::Up => self.diagnostics_scroll = scroll.saturating_sub(1),
                KeyCode::Down => {
                    self.diagnostics_scroll = scroll
                        .saturating_add(1)
                        .min(self.diagnostics_max_scroll.get())
                }
                KeyCode::PageUp => self.diagnostics_scroll = scroll.saturating_sub(10),
                KeyCode::PageDown => {
                    self.diagnostics_scroll = scroll
                        .saturating_add(10)
                        .min(self.diagnostics_max_scroll.get())
                }
                KeyCode::Home => self.diagnostics_scroll = 0,
                KeyCode::End => self.diagnostics_scroll = self.diagnostics_max_scroll.get(),
                KeyCode::Tab | KeyCode::BackTab | KeyCode::Char('1'..='5') => {
                    self.diagnostics_open = false;
                    self.charts.expanded = false;
                    self.handle_global_key(key);
                }
                KeyCode::Char('?' | 'h') => {
                    self.diagnostics_open = false;
                    self.help = true;
                }
                KeyCode::Char('q' | 'a' | 'p' | ' ' | 'm') => self.handle_global_key(key),
                _ => {}
            }
            return;
        }
        if self.help {
            // Help lists `q / Ctrl-C quit`: both quit from it.
            if key.code == KeyCode::Char('q')
                || (key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL))
            {
                self.quit = true;
                return;
            }
            if key.code == KeyCode::Char('m') {
                self.set_mouse_capture(!self.mouse_capture);
                return;
            }
            if matches!(
                key.code,
                KeyCode::Char('?') | KeyCode::Esc | KeyCode::Char('h')
            ) {
                self.help = false;
            }
            return;
        }
        if self.summary_open {
            match key.code {
                KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    self.quit = true
                }
                KeyCode::Char('q') => self.quit = true,
                KeyCode::Char('m') => self.set_mouse_capture(!self.mouse_capture),
                _ => self.summary_open = false,
            }
            return;
        }
        // What limits this server: the arrows scroll a long list, any
        // other key closes it.
        if self.limits_open {
            let last = self.limits_max_scroll.get();
            let scroll = self.limits_scroll.min(last);
            match key.code {
                KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    self.quit = true
                }
                KeyCode::Char('q') => self.quit = true,
                KeyCode::Char('m') => self.set_mouse_capture(!self.mouse_capture),
                KeyCode::Up => self.limits_scroll = scroll.saturating_sub(1),
                KeyCode::Down => self.limits_scroll = scroll.saturating_add(1).min(last),
                KeyCode::PageUp => self.limits_scroll = scroll.saturating_sub(10),
                KeyCode::PageDown => self.limits_scroll = scroll.saturating_add(10).min(last),
                KeyCode::Home => self.limits_scroll = 0,
                KeyCode::End => self.limits_scroll = last,
                _ => self.limits_open = false,
            }
            return;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            self.quit = true;
            return;
        }
        // View navigation stays global, including while editing a process filter.
        if matches!(key.code, KeyCode::Tab | KeyCode::BackTab) {
            self.top_filtering = false;
            self.settings.editing = None;
            self.charts.expanded = false;
            self.handle_global_key(key);
            return;
        }
        if self.tab == 4 && self.handle_settings_key(key.code) {
            return;
        }
        if self.top_filtering {
            match key.code {
                KeyCode::Esc | KeyCode::Enter => self.top_filtering = false,
                KeyCode::Backspace => {
                    self.top_filter.pop();
                }
                KeyCode::Char(value)
                    if !key.modifiers.contains(KeyModifiers::CONTROL)
                        && !key.modifiers.contains(KeyModifiers::ALT) =>
                {
                    self.top_filter.push(value);
                }
                _ => {}
            }
            return;
        }
        if self.tab == 1 {
            match key.code {
                KeyCode::Up => {
                    self.top_selected = self.top_selected.saturating_sub(1);
                    return;
                }
                KeyCode::Down => {
                    // Bounded here, not only when drawn: Up then moves at once.
                    let last = self.filtered_llm_processes().len().saturating_sub(1);
                    self.top_selected = self.top_selected.saturating_add(1).min(last);
                    return;
                }
                KeyCode::PageUp => {
                    self.top_selected = self.top_selected.saturating_sub(10);
                    return;
                }
                KeyCode::PageDown => {
                    self.top_selected = self.top_selected.saturating_add(10);
                    return;
                }
                KeyCode::Home => {
                    self.top_selected = 0;
                    return;
                }
                KeyCode::End => {
                    self.top_selected = self.filtered_llm_processes().len().saturating_sub(1);
                    return;
                }
                KeyCode::Char('s') => {
                    // The compressed column sorts too, where there is one.
                    self.top_sort = match self.top_sort {
                        TopSort::Name if !self.collector.compressed.holders.is_empty() => {
                            TopSort::Compressed
                        }
                        sort => sort.next(),
                    };
                    self.top_selected = 0;
                    return;
                }
                KeyCode::Char('f') | KeyCode::Char('/') => {
                    self.top_filtering = true;
                    return;
                }
                KeyCode::Char('c') => {
                    self.top_filter.clear();
                    self.top_selected = 0;
                    return;
                }
                _ => {}
            }
        }
        if self.tab == 0 {
            let last = self.collector.request_history.len().saturating_sub(1);
            if !self.charts.expanded
                || matches!(
                    key.code,
                    KeyCode::Up
                        | KeyCode::Down
                        | KeyCode::Left
                        | KeyCode::Right
                        | KeyCode::Esc
                        | KeyCode::Enter
                )
            {
                self.charts.serving = false;
            }
            match key.code {
                KeyCode::Char(c @ (',' | '.')) if self.inference_cursor_enabled() => {
                    self.step_inference(c == ',');
                }
                KeyCode::Char('v')
                    if self.has_serving_metrics()
                        && self
                            .visible_panels()
                            .shown(crate::panels::Dashboard::PromptLoad) =>
                {
                    self.charts.expanded = !self.charts.expanded
                        || self.charts.focused != Chart::Prompt
                        || !(self.charts.serving || self.serving_stats());
                    self.charts.serving = self.charts.expanded;
                    self.charts.focused = Chart::Prompt;
                }
                KeyCode::Char('t')
                    if self.charts.expanded
                        && self.charts.focused == Chart::Gpu
                        && self.collector.current.has_gpu_details() =>
                {
                    self.gpu_sensors = !self.gpu_sensors;
                }
                KeyCode::Char('g')
                    if self.collector.current.has_gpu_details()
                        && self.visible_panels().shown(crate::panels::Dashboard::Gpu) =>
                {
                    self.charts.expanded =
                        !self.charts.expanded || self.charts.focused != Chart::Gpu;
                    self.charts.focused = Chart::Gpu;
                    self.charts.serving = false;
                }
                KeyCode::Char(key @ ('[' | ']')) => self.select_gpu(key),
                KeyCode::Up | KeyCode::Down if key.modifiers.contains(KeyModifiers::SHIFT) => {
                    if !self
                        .visible_panels()
                        .shown(crate::panels::Dashboard::PromptLoad)
                    {
                        return;
                    }
                    self.charts.focused = Chart::Prompt;
                    self.request_scroll = if key.code == KeyCode::Up {
                        self.request_scroll.saturating_sub(1)
                    } else {
                        self.request_scroll.saturating_add(1).min(last)
                    };
                }
                direction @ (KeyCode::Up | KeyCode::Down | KeyCode::Left | KeyCode::Right)
                    if !self.charts.expanded
                        && key
                            .modifiers
                            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
                {
                    self.nudge_focused(direction);
                }
                // Either case: the layout back to the built-in one — the
                // borders where they were dragged, and every dashboard on.
                KeyCode::Char('L') | KeyCode::Char('l') => {
                    self.set_arrangement(Default::default());
                    self.show_every_dashboard();
                    self.focus_a_shown_chart();
                }
                direction @ (KeyCode::Up | KeyCode::Down | KeyCode::Left | KeyCode::Right) => {
                    if self.charts.expanded {
                        self.charts
                            .cycle(matches!(direction, KeyCode::Up | KeyCode::Left));
                    } else {
                        self.charts.move_focus(direction);
                    }
                }
                // Hide the dashboard the selected chart is in; X shows
                // every dashboard again.
                KeyCode::Char('x') => self.toggle_dashboard(false),
                KeyCode::Char('X') => self.toggle_dashboard(true),
                KeyCode::Char('+') | KeyCode::Char('=') => self.charts.change_zoom(true),
                KeyCode::Char('-') => self.charts.change_zoom(false),
                KeyCode::Char('0') => self.charts.reset_zoom(),
                KeyCode::Enter => self.charts.expanded = !self.charts.expanded,
                KeyCode::Esc if self.charts.expanded => self.charts.expanded = false,
                KeyCode::PageUp => self.request_scroll = self.request_scroll.saturating_sub(10),
                KeyCode::PageDown => {
                    self.request_scroll = self.request_scroll.saturating_add(10).min(last)
                }
                KeyCode::Home => self.request_scroll = 0,
                KeyCode::End => self.request_scroll = last,
                _ => {
                    self.handle_global_key(key);
                    return;
                }
            }
            return;
        }
        if self.tab == 2 {
            match key.code {
                // The journal is newest-first: Up returns toward the live edge,
                // Down moves toward older records.
                KeyCode::Up => {
                    self.journal_scroll = self.journal_scroll.saturating_sub(1);
                    return;
                }
                KeyCode::Down => {
                    let last = self.journal_last_scroll();
                    self.journal_scroll = self.journal_scroll.saturating_add(1).min(last);
                    return;
                }
                KeyCode::PageUp => {
                    self.journal_scroll = self.journal_scroll.saturating_sub(10);
                    return;
                }
                KeyCode::PageDown => {
                    let last = self.journal_last_scroll();
                    self.journal_scroll = self.journal_scroll.saturating_add(10).min(last);
                    return;
                }
                KeyCode::Home => {
                    self.journal_scroll = 0;
                    return;
                }
                KeyCode::End => {
                    self.journal_scroll = self.journal_last_scroll();
                    return;
                }
                KeyCode::Char('f') | KeyCode::Char(']') => {
                    self.journal_filter = self.next_journal_filter(true);
                    self.journal_scroll = 0;
                    return;
                }
                KeyCode::Char('[') => {
                    self.journal_filter = self.next_journal_filter(false);
                    self.journal_scroll = 0;
                    return;
                }
                _ => {}
            }
        }
        if self.tab == 3 {
            match key.code {
                KeyCode::Char('f') => {
                    let mut inspector =
                        crate::inspect::Inspector::new(self.collector.timeline.clone(), None);
                    inspector.fit(Some(&self.advisor.report_for(&self.collector)));
                    self.inspector = Some(inspector);
                    return;
                }
                KeyCode::Up => {
                    self.advisor.step_focus(false);
                    return;
                }
                KeyCode::Down => {
                    self.advisor.step_focus(true);
                    return;
                }
                KeyCode::Left => {
                    self.advisor.step_focused(&self.collector.current, false);
                    return;
                }
                KeyCode::Right => {
                    self.advisor.step_focused(&self.collector.current, true);
                    return;
                }
                KeyCode::Enter => {
                    self.advisor.activate_focused(&self.collector.current);
                    return;
                }
                KeyCode::Char('[') => {
                    self.advisor.focus = crate::advisor::AdvisorFocus::Engine;
                    self.advisor.step_engine(&self.collector.current, false);
                    return;
                }
                KeyCode::Char(']') | KeyCode::Char('e') => {
                    self.advisor.focus = crate::advisor::AdvisorFocus::Engine;
                    self.advisor.step_engine(&self.collector.current, true);
                    return;
                }
                KeyCode::Char('w') => {
                    self.advisor.focus = crate::advisor::AdvisorFocus::Quant;
                    self.advisor.cycle_quant();
                    return;
                }
                KeyCode::Char('c') => {
                    self.advisor.focus = crate::advisor::AdvisorFocus::Context;
                    self.advisor.cycle_context(&self.collector.current, true);
                    return;
                }
                KeyCode::Char('C') => {
                    self.advisor.focus = crate::advisor::AdvisorFocus::Context;
                    self.advisor.cycle_context(&self.collector.current, false);
                    return;
                }
                KeyCode::Char('k') => {
                    self.advisor.focus = crate::advisor::AdvisorFocus::Kv;
                    self.advisor.cycle_kv(&self.collector.current);
                    return;
                }
                KeyCode::Char('n') => {
                    self.advisor.focus = crate::advisor::AdvisorFocus::Users;
                    self.advisor.cycle_concurrency();
                    return;
                }
                KeyCode::Char('0') => {
                    self.advisor.reset_defaults();
                    return;
                }
                KeyCode::Char('a') if self.alert.is_none() => {
                    self.advisor.reset_defaults();
                    return;
                }
                KeyCode::PageUp => {
                    self.advisor.scroll = self.advisor.scroll.saturating_sub(6);
                    return;
                }
                KeyCode::PageDown => {
                    let max = self.advisor.max_scroll.get();
                    self.advisor.scroll = self.advisor.scroll.saturating_add(6).min(max);
                    return;
                }
                KeyCode::Home => {
                    self.advisor.scroll = 0;
                    return;
                }
                KeyCode::End => {
                    self.advisor.scroll = self.advisor.max_scroll.get();
                    return;
                }
                _ => {}
            }
        }
        self.handle_global_key(key);
    }

    fn set_mouse_capture(&mut self, enabled: bool) {
        self.mouse_capture = enabled;
        if !enabled {
            // The terminal will take the button release and any further moves.
            self.end_drag();
            self.charts.border_click.set(None);
            self.last_click = None;
            self.charts.pointer.set(None);
            self.charts
                .hover
                .set(crate::overview_layout::Target::Elsewhere);
        }
    }

    pub(crate) fn handle_mouse(&mut self, mouse: MouseEvent) {
        if !self.mouse_capture {
            return;
        }
        if let Some(inspector) = &mut self.inspector {
            inspector.mouse(mouse);
            return;
        }
        // The digest has no charts to select, zoom or resize.
        if self.compact.get() {
            self.charts
                .hover
                .set(crate::overview_layout::Target::Elsewhere);
            return;
        }
        if self.diagnostics_open {
            self.charts
                .hover
                .set(crate::overview_layout::Target::Elsewhere);
            let key = match mouse.kind {
                MouseEventKind::ScrollUp => Some(KeyCode::Up),
                MouseEventKind::ScrollDown => Some(KeyCode::Down),
                _ => None,
            };
            if let Some(key) = key {
                self.handle_key(KeyEvent::new(key, KeyModifiers::NONE));
            }
            return;
        }
        // The charts under an overlay are not what the pointer is on.
        if self.help
            || self.summary_open
            || self.limits_open
            || self.quit_prompt
            || self.reset_prompt
            || self.tab != 0
        {
            self.charts
                .hover
                .set(crate::overview_layout::Target::Elsewhere);
            self.charts.pointer.set(None);
            if self.tab == 3
                && !self.help
                && !self.summary_open
                && !self.limits_open
                && !self.quit_prompt
                && !self.reset_prompt
            {
                let key = match mouse.kind {
                    MouseEventKind::ScrollUp => Some(KeyCode::Up),
                    MouseEventKind::ScrollDown => Some(KeyCode::Down),
                    _ => None,
                };
                if let Some(key) = key {
                    self.handle_key(KeyEvent::new(key, KeyModifiers::NONE));
                }
            }
            return;
        }
        // What the pointer is over: its shape, and the border highlighted.
        self.charts
            .hover
            .set(self.target_at(mouse.column, mouse.row));
        self.charts.pointer.set(Some((mouse.column, mouse.row)));
        // Borders between panels: a press arms a drag, moving resizes,
        // release saves; a double click on a border resets it.
        match mouse.kind {
            MouseEventKind::Moved => return,
            MouseEventKind::Drag(MouseButton::Left) => {
                self.drag_border(mouse.column, mouse.row);
                return;
            }
            MouseEventKind::Up(MouseButton::Left) => {
                self.end_drag();
                return;
            }
            // A dashboard's close mark hides it, before the press selects
            // the chart under it.
            MouseEventKind::Down(MouseButton::Left)
                if self.press_close(mouse.column, mouse.row) =>
            {
                return;
            }
            MouseEventKind::Down(MouseButton::Left)
                if self.press_border(mouse.column, mouse.row) =>
            {
                return;
            }
            _ => {}
        }
        let Some(chart) = self.charts.at(mouse.column, mouse.row) else {
            return;
        };
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                let now = Instant::now();
                let double = self.last_click.is_some_and(|(at, clicked)| {
                    clicked == chart && now.saturating_duration_since(at) <= DOUBLE_CLICK
                });
                self.charts.focused = chart;
                if double {
                    self.charts.expanded = !self.charts.expanded;
                    self.last_click = None;
                } else {
                    self.last_click = Some((now, chart));
                }
            }
            MouseEventKind::Down(MouseButton::Right) => {
                self.charts.focused = chart;
                self.charts.expanded = !self.charts.expanded;
            }
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                self.charts.focused = chart;
                self.charts
                    .change_zoom(mouse.kind == MouseEventKind::ScrollUp);
            }
            _ => {}
        }
    }

    /// A press on a movable border (or a corner, where a row border meets a
    /// column border) arms a drag and selects the chart under it, as any
    /// click does; a second press there within the double-click time resets
    /// it instead of enlarging the chart. Returns whether the press was on
    /// a border.
    fn press_border(&mut self, x: u16, y: u16) -> bool {
        use crate::overview_layout::Drag;
        if self.charts.expanded {
            return false;
        }
        let geometry = self.charts.geometry.get();
        let Some(target) = geometry.grab_at(x, y) else {
            return false;
        };
        let now = Instant::now();
        let double = self.charts.border_click.get().is_some_and(|(at, clicked)| {
            clicked == target && now.saturating_duration_since(at) <= DOUBLE_CLICK
        });
        if double {
            self.charts.border_click.set(None);
            self.charts.drag.replace(None);
            let arranged = target
                .splits()
                .into_iter()
                .fold(self.charts.arrangement.get(), |arranged, split| {
                    arranged.reset(split)
                });
            self.set_arrangement(arranged);
            self.last_click = None;
            return true;
        }
        self.charts.border_click.set(Some((now, target)));
        self.charts
            .drag
            .replace(Drag::start(&geometry, target, x, y));
        if let Some(chart) = self.charts.at(x, y) {
            self.charts.focused = chart;
        }
        self.last_click = None;
        true
    }

    /// The dragged border follows the pointer, each panel kept at its
    /// minimum; measured from the press, so the panels never drift.
    fn drag_border(&mut self, x: u16, y: u16) {
        let arranged = {
            let mut drag = self.charts.drag.borrow_mut();
            let Some(drag) = drag.as_mut() else {
                return;
            };
            let (arranged, away) = drag.apply(self.charts.arrangement.get(), x, y);
            if !away && !drag.moved {
                return;
            }
            drag.moved = true;
            arranged
        };
        self.charts.arrangement.set(arranged);
    }

    /// Releasing a moved border saves the arrangement.
    fn end_drag(&mut self) {
        if let Some(drag) = self.charts.drag.take() {
            if drag.moved {
                // A press that dragged is not half of a double click.
                self.charts.border_click.set(None);
                self.save_layout();
            }
        }
    }

    /// What the pointer at (`x`, `y`) is over: a border or corner to drag,
    /// a chart to click, or nothing, on the Overview without an overlay.
    pub(crate) fn target_at(&self, x: u16, y: u16) -> crate::overview_layout::Target {
        use crate::overview_layout::Target;
        if self.tab != 0 || self.overlay_open() {
            return Target::Elsewhere;
        }
        if !self.charts.expanded {
            if let Some(target) = self.charts.geometry.get().grab_at(x, y) {
                return target;
            }
        }
        if self.charts.at(x, y).is_some() {
            Target::Chart
        } else {
            Target::Elsewhere
        }
    }

    /// Whether something covers the Overview's charts.
    pub(crate) fn overlay_open(&self) -> bool {
        self.inspector.is_some()
            || self.help
            || self.summary_open
            || self.limits_open
            || self.quit_prompt
            || self.reset_prompt
            || self.diagnostics_open
    }

    /// Returns `Some(enabled)` whenever live mouse capture changed (`m` key or
    /// Settings) and needs to be synced with the terminal.
    pub(crate) fn mouse_capture_update(&self) -> Option<bool> {
        (self.mouse_capture != self.mouse_capture_sent.get()).then(|| {
            self.mouse_capture_sent.set(self.mouse_capture);
            self.mouse_capture
        })
    }

    /// The OSC 22 request that sets the mouse pointer's shape for what it
    /// is over (a drag keeps its resize shape), when that differs from the
    /// last one asked; `None` when nothing changes. With `pointer_shapes`
    /// off, at most one request back to the default.
    pub(crate) fn pointer_update(&self) -> Option<String> {
        use crate::overview_layout::Target;
        let wanted = if !self.mouse_capture || !self.charts.pointer_shapes.get() {
            "default"
        } else if let Some(drag) = self.charts.drag.borrow().as_ref() {
            match drag.splits().as_slice() {
                [row, column] => Target::Corner(*row, *column).shape(),
                [split] => Target::Border(*split).shape(),
                _ => "default",
            }
        } else if self.tab != 0 || self.overlay_open() {
            "default"
        } else {
            self.charts.hover.get().shape()
        };
        self.pointer_to(wanted)
    }

    /// The request that puts the pointer back to the terminal's own, if it
    /// was changed: on leaving.
    pub(crate) fn pointer_reset(&self) -> Option<String> {
        self.pointer_to("default")
    }

    fn pointer_to(&self, shape: &'static str) -> Option<String> {
        (self.charts.pointer_shown.get() != shape).then(|| {
            self.charts.pointer_shown.set(shape);
            crate::overview_layout::pointer_shape_request(shape)
        })
    }

    /// Ctrl/Alt with an arrow: the selected chart grows (→ wider, ↓ taller)
    /// or shrinks (← narrower, ↑ shorter) by one cell, its neighbour giving
    /// or taking it.
    pub(crate) fn nudge_focused(&mut self, direction: KeyCode) {
        let Some(region) = self
            .charts
            .regions
            .borrow()
            .iter()
            .find(|(chart, _)| *chart == self.charts.focused)
            .map(|(_, area)| *area)
        else {
            return;
        };
        let horizontal = matches!(direction, KeyCode::Left | KeyCode::Right);
        let grow = matches!(direction, KeyCode::Right | KeyCode::Down);
        let geometry = self.charts.geometry.get();
        let Some((split, delta)) = geometry.nudge(region, horizontal, grow) else {
            return;
        };
        let Some(sizes) = geometry.sizes(split) else {
            return;
        };
        let arranged = self.charts.arrangement.get().moved(split, &sizes, delta);
        self.set_arrangement(arranged);
    }

    /// Use `arranged` from the next frame on, and save it.
    pub(crate) fn set_arrangement(&mut self, arranged: crate::overview_layout::Arrangement) {
        if arranged != self.charts.arrangement.get() {
            self.charts.arrangement.set(arranged);
            self.save_layout();
        }
    }

    /// The arrangement the config file keeps (`layout`), read at start.
    pub(crate) fn load_layout(&mut self) {
        self.settings.reload();
        let arranged =
            crate::overview_layout::Arrangement::from_value(self.settings.doc.get("layout"));
        self.charts.arrangement.set(arranged);
        self.focus_a_shown_chart();
    }

    /// `x` hides the dashboard the selected chart belongs to; `X` shows
    /// every dashboard again. The choice is kept in the config file's
    /// `panels` and applies at once: the row lays out without it, and a row
    /// with none left takes no rows. The last dashboard stays, since an
    /// empty Overview tells nothing.
    pub(crate) fn toggle_dashboard(&mut self, show: bool) {
        use crate::panels::Dashboard;
        if show {
            self.show_every_dashboard();
        } else {
            self.hide_dashboard(Dashboard::of(self.charts.focused));
        }
    }

    /// Hide `dashboard`, as its close mark or `x` does. Whether it hid: the
    /// last dashboard stays, since an empty Overview tells nothing.
    fn hide_dashboard(&mut self, dashboard: crate::panels::Dashboard) -> bool {
        use crate::panels::ALL;
        let mut selection = self.panels();
        if !selection.shown(dashboard) {
            return false;
        }
        selection.toggle(dashboard.id());
        if ALL.iter().filter(|shown| selection.shown(**shown)).count() < 2 {
            return false;
        }
        // Enlarged, the chart being hidden is the one on screen: back to the
        // Overview, which has somewhere else to look.
        self.charts.expanded = false;
        self.save_panels(selection)
    }

    /// Show every dashboard again, as `X` does. Whether anything changed.
    fn show_every_dashboard(&mut self) -> bool {
        use crate::panels::Selection;
        if self.panels().is_default() {
            return false;
        }
        self.save_panels(Selection::default())
    }

    /// Keep `selection` in the config file's `panels`, as Settings writes
    /// it: the file is re-read first, so nothing else in it is lost. With
    /// every dashboard on the key is removed, and no file written for it.
    fn save_panels(&mut self, selection: crate::panels::Selection) -> bool {
        self.settings.reload();
        let value = selection.to_value();
        if value.is_none() && !self.settings.doc.contains_key("panels") {
            return false;
        }
        if let Err(message) = self.settings.store_key("panels", value) {
            diagnostics_log("WARN", "panels_not_saved", log_field(&message));
            return false;
        }
        let off: Vec<&str> = selection
            .hidden()
            .iter()
            .map(|dashboard| dashboard.id())
            .collect();
        diagnostics_log("INFO", "panels_changed", format!("off={}", off.join(",")));
        self.focus_a_shown_chart();
        true
    }

    /// The dashboard whose close mark is at (`x`, `y`): the top-right cell
    /// of one of the dashboards drawn on the last frame.
    fn close_at(&self, x: u16, y: u16) -> Option<crate::panels::Dashboard> {
        self.charts
            .close
            .borrow()
            .iter()
            .find_map(|(dashboard, area)| {
                (crate::ui::close_cell(*area) == Some((x, y))).then_some(*dashboard)
            })
    }

    /// A press on a dashboard's close mark hides it, instead of selecting
    /// the chart under it. Returns whether the press was on one.
    fn press_close(&mut self, x: u16, y: u16) -> bool {
        if self.charts.expanded {
            return false;
        }
        match self.close_at(x, y) {
            Some(dashboard) => self.hide_dashboard(dashboard),
            None => false,
        }
    }

    /// The selection off a chart whose dashboard is turned off, so the
    /// footer names a panel that is drawn and not one that is not.
    pub(crate) fn focus_a_shown_chart(&mut self) {
        use crate::panels::Dashboard;
        let panels = self.visible_panels();
        if !panels.shown(Dashboard::of(self.charts.focused)) {
            if let Some(chart) = panels.shown_chart() {
                self.charts.focused = chart;
            }
        }
    }

    /// Write the arrangement to the config file, as Settings writes it: the
    /// file is re-read first, so nothing else in it is lost. With nothing
    /// arranged, the key is removed (and no file is created for it).
    pub(crate) fn save_layout(&mut self) {
        self.settings.reload();
        let value = self.charts.arrangement.get().to_value();
        if value.is_none() && !self.settings.doc.contains_key("layout") {
            return;
        }
        if let Err(message) = self.settings.store_key("layout", value) {
            diagnostics_log("WARN", "layout_not_saved", log_field(&message));
        }
    }

    pub(crate) fn handle_global_key(&mut self, key: KeyEvent) {
        let previous_tab = self.tab;
        self.handle_global_action(key);
        if self.tab == 4 && previous_tab != 4 {
            self.settings.reload();
        }
    }

    /// A config saved from Settings takes effect now. Interval and history
    /// change only when they are the edited key, so a value given on the
    /// command line stays until that setting itself is changed.
    pub(crate) fn apply_setting(&mut self, key: &str, config: &Config) {
        self.temperature_unit = crate::temperature::Unit::from_config(config);
        self.collector.current.temperature_unit = self.temperature_unit;
        match key {
            "interval" => {
                self.interval = Duration::from_secs(config_interval(config).0);
                self.sampler
                    .send(SamplerCommand::SetInterval(self.interval));
            }
            "history" => self
                .sampler
                .send(SamplerCommand::SetHistory(config_history(config).0)),
            "mouse" => self.set_mouse_capture(config.mouse_capture()),
            "pointer_shapes" => self
                .charts
                .pointer_shapes
                .set(config.pointer_shapes.unwrap_or(true)),
            "alarms" => {
                self.alarms = config.alarms.unwrap_or(true);
                if !self.alarms {
                    self.alert = None;
                    self.critical_episode = false;
                }
            }
            "baselines" => self.baselines = config.baselines.unwrap_or(true),
            "theme" => self.theme = theme_of(config),
            // A dashboard turned off here is not drawn either.
            key if key.starts_with("panels") => self.focus_a_shown_chart(),
            _ => {}
        }
        self.thresholds = Thresholds::from_config(config);
        self.collector.current.chart_thresholds = self.thresholds;
        self.sampler
            .send(SamplerCommand::SetConfig(Box::new(config.clone())));
    }

    fn handle_global_action(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Char('d') => {
                self.diagnostics_open = true;
                self.diagnostics_scroll = 0;
            }
            KeyCode::Char('i') => {
                self.inspector = Some(crate::inspect::Inspector::new(
                    self.collector.timeline.clone(),
                    None,
                ));
            }
            KeyCode::Char('u') => self.summary_open = true,
            KeyCode::Char('b') => {
                self.limits_open = true;
                self.limits_scroll = 0;
            }
            KeyCode::Char('q') => self.quit = true,
            // Esc backs out of whatever is open; with nothing open it asks first.
            KeyCode::Esc => self.quit_prompt = true,
            KeyCode::Char('a') => {
                if let Some(alert) = self.alert.take() {
                    diagnostics_log(
                        "INFO",
                        "critical_alert_acknowledged",
                        format!("state={}", log_field(&alert.state)),
                    );
                }
            }
            KeyCode::Char('p') | KeyCode::Char(' ') => {
                self.charts.cursor.set(0);
                self.paused = !self.paused;
                self.sampler.send(SamplerCommand::SetPaused(self.paused));
            }
            KeyCode::Char('m') => self.set_mouse_capture(!self.mouse_capture),
            // Clearing the run cannot be undone: it asks first (F-069).
            KeyCode::Char('r') => self.reset_prompt = true,
            KeyCode::Char('t') | KeyCode::Char('2') => {
                self.tab = 1;
                self.top_selected = 0;
            }
            KeyCode::Char('j') | KeyCode::Char('3') => {
                self.tab = 2;
                self.journal_scroll = 0;
            }
            KeyCode::Char('o') | KeyCode::Char('1') => self.tab = 0,
            KeyCode::Char('4') => {
                self.tab = 3;
                self.advisor.scroll = 0;
            }
            KeyCode::Char('5') => self.tab = 4,
            KeyCode::Tab | KeyCode::Right => self.tab = (self.tab + 1) % 5,
            KeyCode::BackTab | KeyCode::Left => self.tab = (self.tab + 4) % 5,
            KeyCode::Char('?') | KeyCode::Char('h') => self.help = true,
            KeyCode::Char('}') => {
                let seconds = self.interval.as_secs().saturating_add(1).min(60);
                self.interval = Duration::from_secs(seconds);
                self.sampler
                    .send(SamplerCommand::SetInterval(self.interval));
            }
            KeyCode::Char('{') => {
                let seconds = self.interval.as_secs().saturating_sub(1).max(1);
                self.interval = Duration::from_secs(seconds);
                self.sampler
                    .send(SamplerCommand::SetInterval(self.interval));
            }
            _ => {}
        }
    }

    /// Start the run over, as the reset prompt was answered: charts,
    /// Journal, run totals and alarm go, and with `forget` the usual
    /// speeds kept across runs for this machine too.
    fn reset(&mut self, forget: bool) {
        self.sampler.send(if forget {
            SamplerCommand::Forget
        } else {
            SamplerCommand::Reset
        });
        self.journal_scroll = 0;
        self.request_scroll = 0;
        self.charts = chart_navigation::Navigation::default();
        self.gpu_selected = 0;
        self.gpu_sensors = false;
        self.journal_filter = JournalFilter::All;
        self.alert = None;
        self.critical_episode = false;
    }

    pub(crate) fn filtered_llm_processes(&self) -> Vec<LlmProcess> {
        let query = self.top_filter.to_ascii_lowercase();
        let mut rows = self
            .collector
            .current
            .llm_processes
            .iter()
            .filter(|process| {
                query.is_empty()
                    || process.name.to_ascii_lowercase().contains(&query)
                    || process.command.to_ascii_lowercase().contains(&query)
            })
            .cloned()
            .collect::<Vec<_>>();
        match self.top_sort {
            TopSort::Rss => rows.sort_by(|left, right| {
                right
                    .rss
                    .cmp(&left.rss)
                    .then_with(|| left.pid.cmp(&right.pid))
            }),
            TopSort::Cpu => rows.sort_by(|left, right| {
                right
                    .cpu
                    .partial_cmp(&left.cpu)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| left.pid.cmp(&right.pid))
            }),
            TopSort::Pid => rows.sort_by_key(|process| process.pid),
            TopSort::Compressed => {
                let compressed = &self.collector.compressed;
                rows.sort_by_key(|process| {
                    (
                        std::cmp::Reverse(compressed.of(process.pid).unwrap_or(0)),
                        process.pid,
                    )
                });
            }
            TopSort::Name => rows.sort_by(|left, right| {
                left.name
                    .to_ascii_lowercase()
                    .cmp(&right.name.to_ascii_lowercase())
                    .then_with(|| left.pid.cmp(&right.pid))
            }),
        }
        rows
    }

    /// The furthest the Journal scrolls: as drawn, or (before the first
    /// draw) the oldest event.
    fn journal_last_scroll(&self) -> usize {
        let drawn = self.journal_max_scroll.get();
        if drawn > 0 {
            drawn
        } else {
            self.filtered_journal_events().len().saturating_sub(1)
        }
    }

    pub(crate) fn filtered_journal_events(&self) -> Vec<&SignalEvent> {
        let conversation = match self.journal_filter {
            JournalFilter::Conversation(index) => {
                Some(self.journal_conversations().get(index).cloned())
            }
            _ => None,
        };
        self.collector
            .signals
            .iter()
            .filter(|event| match &conversation {
                Some(letter) => letter.is_some() && event.conversation == *letter,
                None => self.journal_filter.matches(event.kind),
            })
            .collect()
    }

    /// The conversations the Journal has rows about, in the order it first
    /// wrote one: each gets a filter after the kinds.
    pub(crate) fn journal_conversations(&self) -> Vec<String> {
        let mut letters: Vec<String> = Vec::new();
        for letter in self
            .collector
            .signals
            .iter()
            .filter_map(|e| e.conversation.as_ref())
        {
            if !letters.contains(letter) {
                letters.push(letter.clone());
            }
        }
        letters
    }

    /// The filter after (or before) the current one: the kinds, then one per
    /// conversation the Journal has seen, then all again.
    pub(crate) fn next_journal_filter(&self, forward: bool) -> JournalFilter {
        let conversations = self.journal_conversations().len();
        match (self.journal_filter, forward) {
            (JournalFilter::System, true) if conversations > 0 => JournalFilter::Conversation(0),
            (JournalFilter::Conversation(index), true) if index + 1 < conversations => {
                JournalFilter::Conversation(index + 1)
            }
            (JournalFilter::All, false) if conversations > 0 => {
                JournalFilter::Conversation(conversations - 1)
            }
            (JournalFilter::Conversation(0), false) => JournalFilter::System,
            (JournalFilter::Conversation(index), false) if index <= conversations => {
                JournalFilter::Conversation(index - 1)
            }
            (filter, true) => filter.next(),
            (filter, false) => filter.previous(),
        }
    }

    /// The current filter's name: a kind, or `session A`.
    pub(crate) fn journal_filter_label(&self) -> String {
        match self.journal_filter {
            JournalFilter::Conversation(index) => self
                .journal_conversations()
                .get(index)
                .map_or_else(|| "SESSION".into(), |letter| format!("session {letter}")),
            filter => filter.label().into(),
        }
    }
}

/// The configured theme; `auto`, none or a name mlxtop does not know follow
/// the terminal's background.
pub(crate) fn theme_of(config: &Config) -> crate::theme::Theme {
    crate::theme::Theme::chosen(config.theme.as_deref(), crate::terminal_background::light())
}

/// Whether starting with `config` needs the terminal's background asked.
pub(crate) fn follows_terminal(config: &Config) -> bool {
    config
        .theme
        .as_deref()
        .and_then(crate::theme::Theme::parse)
        .is_none()
}
