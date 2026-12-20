//! The Settings view: edit `~/.config/mlxtop/config.json` from the dashboard.
//!
//! The file is the source of truth. Settings reads it each time the view
//! opens, changes one key at a time, checks the result still parses as a
//! `Config`, and writes it back atomically, so keys it does not know survive
//! and a file it cannot parse is never overwritten.

use crate::app::App;
use crate::config::{
    Config, COMPRESSION_WARN_EXIT, COMPRESSION_WARN_RATE, GPU_CRITICAL_LOAD, GPU_WARN_EXIT,
    GPU_WARN_LOAD, HISTORY_DEFAULT, HISTORY_MAX, HISTORY_MIN, INTERVAL_DEFAULT, INTERVAL_MAX,
    INTERVAL_MIN, MEMORY_CRITICAL_LOAD, MEMORY_WARN_LOAD, SWAP_CRITICAL_RATE, SWAP_WARN_EXIT,
    SWAP_WARN_RATE,
};
use crate::domain::MIB;
use crate::temperature::Unit;
use crate::theme::{
    draw_canvas_panel, heading_span, render_scrollbar, CYAN, DIM, GREEN, MUTED, RED, SELECTED_ROW,
    YELLOW,
};
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Cell, Paragraph, Row, Table, TableState, Wrap};
use ratatui::Frame;
use serde_json::{Map, Value};
use std::fs;
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Kind {
    /// A whole number within a range, shown with a unit.
    Number {
        min: u64,
        max: u64,
        default: u64,
        unit: &'static str,
    },
    /// Stored in Celsius, edited in the selected display unit.
    Temperature {
        default: u64,
        unit: Unit,
    },
    /// Bytes per second in the file, MiB/s on screen.
    Rate {
        default: u64,
    },
    Toggle {
        default: bool,
    },
    /// One of a few names; Enter, Space, or Left/Right step through options.
    Choice {
        options: &'static [&'static str],
        default: &'static str,
    },
    /// A full `http://` or `https://` server root URL for any local or remote engine.
    Url,
    Host,
    Port,
    /// A credential: typed and shown as dots, never as its text.
    Secret,
}

#[derive(Clone, Copy)]
pub(crate) struct Field {
    /// The JSON key; `section.key` lives in the `section` object (e.g. `provider.url`).
    pub(crate) key: &'static str,
    pub(crate) section: &'static str,
    pub(crate) label: &'static str,
    pub(crate) help: &'static str,
    pub(crate) kind: Kind,
}

const fn percent(default: u64) -> Kind {
    Kind::Number {
        min: 0,
        max: 100,
        default,
        unit: "%",
    }
}

pub(crate) const FIELDS: &[Field] = &[
    Field {
        key: "interval",
        section: "General",
        label: "Refresh interval",
        help: "Seconds between samples. `{` and `}` change it for this session only.",
        kind: Kind::Number {
            min: INTERVAL_MIN,
            max: INTERVAL_MAX,
            default: INTERVAL_DEFAULT,
            unit: "s",
        },
    },
    Field {
        key: "history",
        section: "General",
        label: "History",
        help: "Samples kept for charts and the Journal. A shorter history drops the oldest samples now.",
        kind: Kind::Number {
            min: HISTORY_MIN as u64,
            max: HISTORY_MAX as u64,
            default: HISTORY_DEFAULT as u64,
            unit: "samples",
        },
    },
    Field {
        key: "alarms",
        section: "General",
        label: "Critical alarms",
        help: "The bell and banner for critical memory pressure and heavy paging. Off still shows the condition in charts, the assessment and the Journal.",
        kind: Kind::Toggle { default: true },
    },
    Field {
        key: "baselines",
        section: "General",
        label: "Keep usual speeds",
        help: BASELINES_HELP,
        kind: Kind::Toggle { default: true },
    },
    Field {
        key: "theme",
        section: "General",
        label: "Theme",
        help: "Colours: auto (light or dark to match the terminal's background, asked when mlxtop starts; dark if the terminal does not say), dark, light, contrast (black panels, brighter text), colorblind (Okabe–Ito hues: no grade relies on red against green) or terminal (your terminal's own colours and background).",
        kind: Kind::Choice {
            options: &crate::theme::Theme::CHOICES,
            default: "auto",
        },
    },
    Field {
        key: "temperature_unit",
        section: "General",
        label: "Temperature unit",
        help: "Choose Celsius (°C) or Fahrenheit (°F) for the display and text reports. JSON and Prometheus always use Celsius.",
        kind: Kind::Choice {
            options: &["celsius", "fahrenheit"],
            default: "celsius",
        },
    },
    Field {
        key: "mouse",
        section: "General",
        label: "Mouse capture",
        help: "On by default for clicks, scrolling and dragging panel borders. Turn off to select and copy text in the terminal. Press m to switch for this session.",
        kind: Kind::Toggle { default: Config::MOUSE_DEFAULT },
    },
    Field {
        key: "pointer_shapes",
        section: "General",
        label: "Pointer shapes",
        help: "Over the Overview, ask the terminal to show a resize pointer on a border you can drag and a hand on a chart you can click (OSC 22: terminals that implement it, such as kitty, Ghostty and foot, change the pointer; others ignore the request). Turn off if your terminal prints stray characters. Hovered borders are highlighted either way.",
        kind: Kind::Toggle { default: true },
    },
    Field {
        key: "compressed_processes",
        section: "General",
        label: "Name memory spikes",
        help: "On macOS, read each process's compressed memory (top, every 5 seconds and while the compressor moves) so a compression or decompression spike is told with the processes whose memory it moved, and Processes shows who holds compressed memory. Off, a spike is told with its size alone. Names stay on screen and in the Journal.",
        kind: Kind::Toggle { default: true },
    },
    Field {
        key: "provider.engine",
        section: "Inference server",
        label: "Engine",
        help: "Which inference engine to monitor. auto detects any supported local server (17 engines). Pick an engine explicitly for a remote server or custom port. MLXTOP_PROVIDER overrides it.",
        kind: Kind::Choice {
            options: &crate::providers::PROVIDER_CHOICES,
            default: "auto",
        },
    },
    Field {
        key: "provider.url",
        section: "Inference server",
        label: "Endpoint URL",
        help: "Full local or remote server URL, such as http://192.168.1.20:8000 or https://llm.internal:8443. Works for any supported engine and overrides Host and Port. MLXTOP_PROVIDER_URL overrides it.",
        kind: Kind::Url,
    },
    Field {
        key: "provider.host",
        section: "Inference server",
        label: "Host",
        help: "Server host name or IP for any local or remote engine (e.g. 127.0.0.1 or 192.168.50.132). Used when Endpoint URL is auto; unset uses loopback or the engine's own config.",
        kind: Kind::Host,
    },
    Field {
        key: "provider.port",
        section: "Inference server",
        label: "Port",
        help: "Server port for any supported engine. Unset uses the engine's listening or default port (e.g. 8000, 11434, 8080, 1234). MLXTOP_PROVIDER_PORT overrides it.",
        kind: Kind::Port,
    },
    Field {
        key: "api_key",
        section: "Inference server",
        label: "API key",
        help: "Paste the token alone. Host and Port are optional. MLXTOP_PROVIDER_API_KEY overrides it.",
        kind: Kind::Secret,
    },
    Field {
        key: "provider.allow_remote_auth",
        section: "Inference server",
        label: "Send key to remote host",
        help: "Allow sending the API key to a non-loopback (remote) server. Off keeps credentials on loopback only. MLXTOP_ALLOW_REMOTE_AUTH=1 overrides it.",
        kind: Kind::Toggle { default: false },
    },
    Field {
        key: "journal.prompts",
        section: "Journal",
        label: "Requests",
        help: "A row for each finished request: its prompt, the share the cache held, what it wrote and where its time went. Off stops recording them; charts are unchanged.",
        kind: Kind::Toggle { default: true },
    },
    Field {
        key: "journal.llm",
        section: "Journal",
        label: "Serving changes",
        help: "Model, status, telemetry source and request start/finish rows. Off stops recording new rows; charts are unchanged.",
        kind: Kind::Toggle { default: true },
    },
    Field {
        key: "journal.queue",
        section: "Journal",
        label: "Queue",
        help: "Requests starting to wait, and the queue clearing. Off stops recording new rows; charts are unchanged.",
        kind: Kind::Toggle { default: true },
    },
    Field {
        key: "journal.memory",
        section: "Journal",
        label: "Memory pressure",
        help: "Pressure level changes. A move to critical pressure is always recorded. Off stops recording new rows; charts are unchanged.",
        kind: Kind::Toggle { default: true },
    },
    Field {
        key: "journal.paging",
        section: "Journal",
        label: "Paging",
        help: "Light paging starting and clearing. Paging findings such as HEAVY PAGING are always recorded. Off stops recording new rows; charts are unchanged.",
        kind: Kind::Toggle { default: true },
    },
    Field {
        key: "journal.gpu",
        section: "Journal",
        label: "GPU load",
        help: "GPU BUSY, saturated and eased rows. GPU findings such as GPU THROTTLED are always recorded. Off stops recording new rows; charts are unchanged.",
        kind: Kind::Toggle { default: true },
    },
    Field {
        key: "journal.thermal",
        section: "Journal",
        label: "Thermal",
        help: "Thermal warning changes. Off stops recording new rows; charts are unchanged.",
        kind: Kind::Toggle { default: true },
    },
    Field {
        key: "cpu_temp_warm_c",
        section: "Thresholds · temperature",
        label: "CPU warm",
        help: "CPU or host temperature that turns the header meter yellow.",
        kind: Kind::Temperature { default: crate::config::CPU_TEMP_WARM_C, unit: Unit::Celsius },
    },
    Field {
        key: "cpu_temp_hot_c",
        section: "Thresholds · temperature",
        label: "CPU hot",
        help: "CPU or host temperature that turns the header meter red. The OS reports throttling separately.",
        kind: Kind::Temperature { default: crate::config::CPU_TEMP_HOT_C, unit: Unit::Celsius },
    },
    Field {
        key: "gpu_temp_warm_c",
        section: "Thresholds · temperature",
        label: "GPU warm",
        help: "The GPU temperature marker turns yellow at this reading.",
        kind: Kind::Temperature { default: crate::config::GPU_TEMP_WARM_C, unit: Unit::Celsius },
    },
    Field {
        key: "gpu_temp_hot_c",
        section: "Thresholds · temperature",
        label: "GPU hot",
        help: "The GPU temperature marker turns red at this reading. Hardware limits are independent.",
        kind: Kind::Temperature { default: crate::config::GPU_TEMP_HOT_C, unit: Unit::Celsius },
    },
    Field {
        key: "cpu_warn_load",
        section: "Thresholds · load",
        label: "CPU busy",
        help: "Share of all logical CPUs used by the runtime that turns the CPU meter yellow.",
        kind: percent(crate::config::CPU_WARN_LOAD),
    },
    Field {
        key: "cpu_critical_load",
        section: "Thresholds · load",
        label: "CPU saturated",
        help: "Runtime share of total CPU capacity that turns the CPU meter red.",
        kind: percent(crate::config::CPU_CRITICAL_LOAD),
    },
    Field {
        key: "gpu_warn_load",
        section: "Thresholds · load",
        label: "GPU busy",
        help: "GPU load reported as busy.",
        kind: percent(GPU_WARN_LOAD),
    },
    Field {
        key: "gpu_critical_load",
        section: "Thresholds · load",
        label: "GPU saturated",
        help: "GPU load reported as saturated and shown in red. Never an alarm by itself.",
        kind: percent(GPU_CRITICAL_LOAD),
    },
    Field {
        key: "gpu_warn_exit",
        section: "Thresholds · load",
        label: "GPU busy clears below",
        help: "GPU load below which GPU BUSY clears.",
        kind: percent(GPU_WARN_EXIT),
    },
    Field {
        key: "gpu_memory_warn",
        section: "Thresholds · load",
        label: "GPU memory warning",
        help: "Share of the GPU memory limit that turns the memory reading yellow.",
        kind: percent(crate::config::GPU_MEMORY_WARN),
    },
    Field {
        key: "gpu_memory_critical",
        section: "Thresholds · load",
        label: "GPU memory critical",
        help: "Share of the GPU memory limit that turns the memory reading red.",
        kind: percent(crate::config::GPU_MEMORY_CRITICAL),
    },
    Field {
        key: "memory_warn_load",
        section: "Thresholds · load",
        label: "Memory warning",
        help: "Unavailable memory that turns Linux pressure to a warning. macOS uses its own pressure level.",
        kind: percent(MEMORY_WARN_LOAD),
    },
    Field {
        key: "memory_critical_load",
        section: "Thresholds · load",
        label: "Memory critical",
        help: "Unavailable memory that turns Linux pressure red. Never below the warning level.",
        kind: percent(MEMORY_CRITICAL_LOAD),
    },
    Field {
        key: "cache_low_percent",
        section: "Thresholds · cache",
        label: "Cache reuse low",
        help: "Reuse below this percentage is red. At or above it, reuse is yellow until it reaches the good level.",
        kind: percent(crate::config::CACHE_LOW_PERCENT),
    },
    Field {
        key: "cache_good_percent",
        section: "Thresholds · cache",
        label: "Cache reuse good",
        help: "Reuse at or above this percentage is green.",
        kind: percent(crate::config::CACHE_GOOD_PERCENT),
    },
    Field {
        key: "cache_graded_prompt",
        section: "Thresholds · cache",
        label: "Grade prompts from",
        help: "Shorter prompts and new conversations keep a neutral cache label in Requests.",
        kind: Kind::Number {
            min: 1,
            max: u64::MAX,
            default: crate::config::CACHE_GRADED_PROMPT,
            unit: "tokens",
        },
    },
    Field {
        key: "tight_free_percent",
        section: "Thresholds · paging",
        label: "Low memory available",
        help: "With normal pressure, file paging counts when space is this low and traffic is heavy, or when availability falls to half this level.",
        kind: percent(crate::config::TIGHT_FREE_PERCENT as u64),
    },
    Field {
        key: "swap_warn_rate",
        section: "Thresholds · paging",
        label: "Light paging",
        help: "Swap churn that counts as light paging.",
        kind: Kind::Rate {
            default: SWAP_WARN_RATE,
        },
    },
    Field {
        key: "paging_active_rate",
        section: "Thresholds · paging",
        label: "Paging active",
        help: "Swap traffic that enters active paging. Set it above the rate that clears paging.",
        kind: Kind::Rate { default: crate::config::PAGING_ACTIVE_ENTER_RATE },
    },
    Field {
        key: "swap_critical_rate",
        section: "Thresholds · paging",
        label: "Swap thrashing",
        help: "Swap rate, in and out, that counts as thrashing and turns the paging chart red.",
        kind: Kind::Rate {
            default: SWAP_CRITICAL_RATE,
        },
    },
    Field {
        key: "swap_warn_exit",
        section: "Thresholds · paging",
        label: "Paging clears below",
        help: "Swap churn below which PAGING ACTIVE clears.",
        kind: Kind::Rate {
            default: SWAP_WARN_EXIT,
        },
    },
    Field {
        key: "compression_warn_rate",
        section: "Thresholds · paging",
        label: "Compression active",
        help: "Compression churn that raises COMPRESSION ACTIVE.",
        kind: Kind::Rate {
            default: COMPRESSION_WARN_RATE,
        },
    },
    Field {
        key: "compression_warn_exit",
        section: "Thresholds · paging",
        label: "Compression clears below",
        help: "Compression churn below which COMPRESSION ACTIVE clears.",
        kind: Kind::Rate {
            default: COMPRESSION_WARN_EXIT,
        },
    },
    Field {
        key: "file_thrash_samples",
        section: "Thresholds · paging",
        label: "Heavy file paging after",
        help: "Consecutive samples of heavy file reads with tight memory before reporting heavy paging.",
        kind: Kind::Number {
            min: 1,
            max: 255,
            default: crate::config::FILE_THRASH_SAMPLES as u64,
            unit: "samples",
        },
    },
    Field {
        key: crate::panels::Dashboard::Memory.key(),
        section: "Overview",
        label: crate::panels::Dashboard::Memory.label(),
        help: crate::panels::Dashboard::Memory.help(),
        kind: Kind::Toggle { default: true },
    },
    Field {
        key: crate::panels::Dashboard::KvCache.key(),
        section: "Overview",
        label: crate::panels::Dashboard::KvCache.label(),
        help: crate::panels::Dashboard::KvCache.help(),
        kind: Kind::Toggle { default: true },
    },
    Field {
        key: crate::panels::Dashboard::Paging.key(),
        section: "Overview",
        label: crate::panels::Dashboard::Paging.label(),
        help: crate::panels::Dashboard::Paging.help(),
        kind: Kind::Toggle { default: true },
    },
    Field {
        key: crate::panels::Dashboard::PromptLoad.key(),
        section: "Overview",
        label: crate::panels::Dashboard::PromptLoad.label(),
        help: crate::panels::Dashboard::PromptLoad.help(),
        kind: Kind::Toggle { default: true },
    },
    Field {
        key: crate::panels::Dashboard::Sessions.key(),
        section: "Overview",
        label: crate::panels::Dashboard::Sessions.label(),
        help: crate::panels::Dashboard::Sessions.help(),
        kind: Kind::Toggle { default: true },
    },
    Field {
        key: crate::panels::Dashboard::Generation.key(),
        section: "Overview",
        label: crate::panels::Dashboard::Generation.label(),
        help: crate::panels::Dashboard::Generation.help(),
        kind: Kind::Toggle { default: true },
    },
    Field {
        key: crate::panels::Dashboard::Prefill.key(),
        section: "Overview",
        label: crate::panels::Dashboard::Prefill.label(),
        help: crate::panels::Dashboard::Prefill.help(),
        kind: Kind::Toggle { default: true },
    },
    Field {
        key: crate::panels::Dashboard::Gpu.key(),
        section: "Overview",
        label: crate::panels::Dashboard::Gpu.label(),
        help: crate::panels::Dashboard::Gpu.help(),
        kind: Kind::Toggle { default: true },
    },
    Field {
        key: crate::panels::Dashboard::Journal.key(),
        section: "Overview",
        label: crate::panels::Dashboard::Journal.label(),
        help: crate::panels::Dashboard::Journal.help(),
        kind: Kind::Toggle { default: true },
    },
];

/// Where usual speeds are kept, as each platform's help says it.
const BASELINES_HELP: &str = if cfg!(target_os = "macos") {
    "Each model's usual generation speed by context, kept across sessions in ~/Library/Application Support/mlxtop/baselines.json: numbers only, readable by you only. Slowdowns are then judged from the first request, and an update that slows a model is named. Off neither reads nor writes it."
} else if cfg!(windows) {
    r"Each model's usual generation speed by context, kept across sessions in %LOCALAPPDATA%\mlxtop\baselines.json: numbers only. Slowdowns are then judged from the first request, and an update that slows a model is named. Off neither reads nor writes it."
} else {
    "Each model's usual generation speed by context, kept across sessions in ~/.local/state/mlxtop/baselines.json ($XDG_STATE_HOME): numbers only, readable by you only. Slowdowns are then judged from the first request, and an update that slows a model is named. Off neither reads nor writes it."
};

/// What a stored credential shows as, whatever its length.
const SECRET_SHOWN: &str = "••••••••";

/// Never silently shorten credentials. Limit the visible mask separately.
const fn text_limit(kind: Kind) -> usize {
    match kind {
        Kind::Secret => usize::MAX,
        Kind::Url => 256,
        _ => 64,
    }
}

/// MiB/s without trailing zeros: 1, 0.5, 16.
fn mib(bytes: u64) -> String {
    let text = format!("{:.2}", bytes as f64 / MIB as f64);
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

fn valid_host(host: &str) -> bool {
    if host.contains(':') {
        let ip = host
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .unwrap_or(host);
        return ip.parse::<std::net::Ipv6Addr>().is_ok();
    }
    let name = host.strip_suffix('.').unwrap_or(host);
    if name.split('.').count() == 4 && name.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return name.parse::<std::net::Ipv4Addr>().is_ok();
    }
    name.len() <= 253
        && name.split('.').all(|label| {
            (1..=63).contains(&label.len())
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        })
}

fn valid_url(text: &str) -> bool {
    let Some(base) = crate::runtime_diagnostics::safe_endpoint(text) else {
        return false;
    };
    let Ok(uri) = base.parse::<ureq::http::Uri>() else {
        return false;
    };
    let Some(authority) = uri.authority() else {
        return false;
    };
    let host = authority.host();
    let Some(suffix) = authority.as_str().strip_prefix(host) else {
        return false;
    };
    valid_host(host)
        && (suffix.is_empty()
            || suffix
                .strip_prefix(':')
                .and_then(|s| s.parse::<u16>().ok())
                .is_some_and(|port| port > 0))
}

// Check only the endpoint the key will use. An explicit URL takes
// precedence over Host and Port. None of the three is required.
fn check_key_endpoint(config: &Config) -> Result<(), String> {
    if let Some(url) = config.provider_url() {
        if !valid_url(url) {
            return Err("Check Endpoint URL or clear it for auto".into());
        }
    } else {
        if config.provider_host().is_some_and(|host| !valid_host(host)) {
            return Err("Check Host or clear it for auto".into());
        }
        if config.provider.as_ref().and_then(|p| p.port) == Some(0) {
            return Err("Port must be 1–65535 or blank for auto".into());
        }
    }
    Ok(())
}

impl Field {
    fn in_unit(mut self, display_unit: Unit) -> Self {
        if let Kind::Temperature { ref mut unit, .. } = self.kind {
            *unit = display_unit;
        }
        self
    }

    /// The value as the user types it, without a unit.
    fn edit_text(&self, value: &Value) -> String {
        match (self.kind, value) {
            // A stored credential is replaced, never loaded for editing.
            (Kind::Secret, _) => String::new(),
            (Kind::Temperature { unit, .. }, Value::Number(n)) => n
                .as_f64()
                .map(|c| unit.threshold_text(c))
                .unwrap_or_default(),
            (Kind::Rate { .. }, Value::Number(n)) => n.as_u64().map(mib).unwrap_or_default(),
            (_, Value::String(text)) => text.clone(),
            (_, other) => other.to_string(),
        }
    }

    /// The value as shown in the list, with its unit.
    pub(crate) fn display(&self, value: &Value) -> String {
        match (self.kind, value) {
            (Kind::Temperature { unit, .. }, _) => {
                format!("{}{}", self.edit_text(value), unit.suffix())
            }
            (Kind::Number { unit: "%", .. }, _) => format!("{}%", self.edit_text(value)),
            (Kind::Number { unit, .. }, _) => format!("{} {unit}", self.edit_text(value)),
            (Kind::Rate { .. }, _) => format!("{} MiB/s", self.edit_text(value)),
            (Kind::Toggle { .. }, Value::Bool(on)) => if *on { "on" } else { "off" }.into(),
            (Kind::Secret, _) => SECRET_SHOWN.into(),
            _ => self.edit_text(value),
        }
    }

    pub(crate) fn default_display(&self) -> String {
        match self.kind {
            Kind::Temperature { default, .. } | Kind::Number { default, .. } => {
                self.display(&Value::from(default))
            }
            Kind::Rate { default } => self.display(&Value::from(default)),
            Kind::Toggle { default } => self.display(&Value::from(default)),
            Kind::Choice { default, .. } => default.into(),
            Kind::Url | Kind::Host | Kind::Port | Kind::Secret => "auto".into(),
        }
    }

    /// Check typed text and turn it into the JSON value the file stores.
    pub(crate) fn parse(&self, text: &str) -> Result<Value, String> {
        let text = text.trim();
        match self.kind {
            Kind::Number { min, max, unit, .. } => match text.parse::<u64>() {
                Ok(n) if (min..=max).contains(&n) => Ok(Value::from(n)),
                _ if unit == "%" => Err(format!("Enter a whole number from {min} to {max}%")),
                _ => Err(format!("Enter a whole number from {min} to {max} {unit}")),
            },
            Kind::Temperature { unit, .. } => {
                let error = || {
                    format!(
                        "Enter {} to {} with at most one decimal place",
                        unit.threshold(0.0),
                        unit.threshold(125.0)
                    )
                };
                let n = text.parse::<f64>().map_err(|_| error())?;
                if !n.is_finite() || (n * 10.0).fract() != 0.0 {
                    return Err(error());
                }
                let c = match unit {
                    Unit::Celsius => n,
                    Unit::Fahrenheit => (n * 10.0 - 320.0) / 18.0,
                };
                if !(0.0..=125.0).contains(&c) {
                    return Err(error());
                }
                Ok(if c.fract() == 0.0 {
                    Value::from(c as u64)
                } else {
                    Value::from(c)
                })
            }
            Kind::Rate { .. } => match text.parse::<f64>() {
                Ok(n) if n.is_finite() && n >= 0.0 && n * (MIB as f64) < u64::MAX as f64 => {
                    Ok(Value::from((n * MIB as f64).round() as u64))
                }
                _ => Err("Enter a rate in MiB/s, such as 1 or 0.5".into()),
            },
            Kind::Port => match text.parse::<u16>() {
                Ok(port) if port > 0 => Ok(Value::from(port)),
                _ => Err("Enter a port from 1 to 65535".into()),
            },
            Kind::Url => {
                if !text.contains(char::is_whitespace) && valid_url(text) {
                    Ok(Value::from(text.trim_end_matches('/')))
                } else {
                    Err("Enter a full http:// or https:// URL without spaces".into())
                }
            }
            Kind::Host if valid_host(text) => Ok(Value::from(text)),
            Kind::Host => Err("Enter a host name or IP without a scheme or port".into()),
            Kind::Secret
                if !text.is_empty()
                    && !text.contains(|c: char| c.is_whitespace() || c.is_control()) =>
            {
                Ok(Value::from(text))
            }
            Kind::Secret => Err("Enter the key, without spaces".into()),
            Kind::Choice { options, .. } => {
                let text = text.to_ascii_lowercase();
                if options.contains(&text.as_str()) {
                    Ok(Value::from(text))
                } else {
                    Err(format!("Enter one of: {}", options.join(", ")))
                }
            }
            Kind::Toggle { .. } => match text {
                "on" | "true" | "yes" => Ok(Value::Bool(true)),
                "off" | "false" | "no" => Ok(Value::Bool(false)),
                _ => Err("Enter on or off".into()),
            },
        }
    }
}

/// What the view shows below the list after an action.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Status {
    Saved(String),
    Error(String),
    /// Something the view is asking for.
    Notice(String),
}

pub(crate) struct Settings {
    pub(crate) path: PathBuf,
    /// The file's top-level object as last read or written.
    pub(crate) doc: Map<String, Value>,
    /// Why the file cannot be edited here, when it exists but does not parse.
    pub(crate) broken: Option<String>,
    pub(crate) selected: usize,
    /// The text being typed into the selected field.
    pub(crate) editing: Option<String>,
    pub(crate) status: Option<Status>,
}

impl Settings {
    pub(crate) fn new(path: PathBuf) -> Self {
        Self {
            path,
            doc: Map::new(),
            broken: None,
            selected: 0,
            editing: None,
            status: None,
        }
    }

    /// Re-read the file, so edits made by hand since the last visit show up.
    pub(crate) fn reload(&mut self) {
        self.editing = None;
        self.status = None;
        self.broken = None;
        self.doc = Map::new();
        let text = match fs::read_to_string(&self.path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
            Err(error) => {
                self.broken = Some(format!("Can't read the file: {error}"));
                return;
            }
        };
        if text.trim().is_empty() {
            return;
        }
        match serde_json::from_str::<Value>(&text) {
            Ok(Value::Object(doc)) => {
                if let Err(error) = serde_json::from_value::<Config>(Value::Object(doc.clone())) {
                    self.broken = Some(format!("The file has a value of the wrong type: {error}"));
                } else {
                    self.doc = doc;
                }
            }
            Ok(_) => self.broken = Some("The file is not a JSON object".into()),
            Err(error) => self.broken = Some(format!("The file is not valid JSON: {error}")),
        }
    }

    /// The file's path with the home directory shown as `~`.
    pub(crate) fn display_path(&self) -> String {
        crate::config::home_dir()
            .and_then(|home| {
                self.path
                    .strip_prefix(home)
                    .ok()
                    .map(|rest| rest.to_owned())
            })
            .map(|rest| format!("~/{}", rest.display()))
            .unwrap_or_else(|| self.path.display().to_string())
    }

    pub(crate) fn field(&self) -> &'static Field {
        &FIELDS[self.selected.min(FIELDS.len() - 1)]
    }

    /// The value the file sets for `field`, if any.
    pub(crate) fn value(&self, field: &Field) -> Option<&Value> {
        match field.key.split_once('.') {
            Some((object, key)) => self.doc.get(object)?.get(key),
            None => self.doc.get(field.key),
        }
        .filter(|value| !value.is_null())
    }

    /// Select the field stored under `key`.
    pub(crate) fn select(&mut self, key: &str) {
        if let Some(index) = FIELDS.iter().position(|field| field.key == key) {
            self.selected = index;
        }
    }

    pub(crate) fn move_selection(&mut self, down: bool) {
        self.selected = if down {
            (self.selected + 1).min(FIELDS.len() - 1)
        } else {
            self.selected.saturating_sub(1)
        };
    }

    fn unit(&self) -> Unit {
        Unit::from_name(self.doc.get("temperature_unit").and_then(Value::as_str))
    }

    pub(crate) fn start_editing(&mut self) {
        let field = self.field();
        self.editing = Some(
            self.value(field)
                .map(|value| field.in_unit(self.unit()).edit_text(value))
                .unwrap_or_default(),
        );
        self.status = None;
    }

    /// Set `field` to `value`, or remove it with `None`, and save the file.
    /// Returns the config the file now holds.
    pub(crate) fn store(&mut self, field: &Field, value: Option<Value>) -> Result<Config, String> {
        self.store_key(field.key, value)
    }

    /// `store` for a key no setting edits, such as the Overview's `layout`;
    /// `object.key` sets a key inside an object.
    pub(crate) fn store_key(&mut self, key: &str, value: Option<Value>) -> Result<Config, String> {
        if let Some(reason) = &self.broken {
            return Err(format!(
                "{reason}. Fix it by hand; Settings won't overwrite it"
            ));
        }
        let mut doc = self.doc.clone();
        match key.split_once('.') {
            Some((object, key)) => {
                let mut inner = match doc.remove(object) {
                    Some(Value::Object(inner)) => inner,
                    _ => Map::new(),
                };
                match value {
                    Some(value) => inner.insert(key.into(), value),
                    None => inner.remove(key),
                };
                if !inner.is_empty() {
                    doc.insert(object.into(), Value::Object(inner));
                }
            }
            None => {
                match value {
                    Some(value) => doc.insert(key.into(), value),
                    None => doc.remove(key),
                };
            }
        }
        let config = serde_json::from_value::<Config>(Value::Object(doc.clone()))
            .map_err(|error| format!("Not saved: {error}"))?;
        if key == "api_key" && config.api_key.is_some() {
            check_key_endpoint(&config)?;
        }
        config.check_threshold_edit(key)?;
        self.write(&doc)
            .map_err(|error| format!("Not saved: {error}"))?;
        self.doc = doc;
        Ok(config)
    }

    /// Write to a temporary file beside the config, then rename it over the
    /// config, so an interrupted save never leaves half a file.
    pub(crate) fn write(&self, doc: &Map<String, Value>) -> std::io::Result<()> {
        if let Some(parent) = self.path.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent)?;
        }
        // A config kept in a dotfiles repository is a symlink: write to its
        // target, so the link survives and later edits there still apply.
        let target = fs::canonicalize(&self.path).unwrap_or_else(|_| self.path.clone());
        let mut text = serde_json::to_string_pretty(doc)?;
        text.push('\n');
        let temporary = target.with_extension("json.tmp");
        fs::write(&temporary, text)?;
        // Keep the file's permissions: a private file stays private.
        if let Ok(metadata) = fs::metadata(&target) {
            fs::set_permissions(&temporary, metadata.permissions())?;
        }
        // A file holding a credential is readable by its owner only,
        // whatever it was before.
        #[cfg(unix)]
        if doc.contains_key("api_key") {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&temporary, fs::Permissions::from_mode(0o600))?;
        }
        fs::rename(&temporary, &target)
    }
}

impl App {
    /// Clipboard text is data. Never replay it as shortcuts or submit on a
    /// copied newline. The API key row accepts a paste directly into the mask.
    pub(crate) fn handle_paste(&mut self, input: &str) {
        if self.compact.get()
            || self.quit_prompt
            || self.reset_prompt
            || self.help
            || self.summary_open
            || self.limits_open
            || self.diagnostics_open
        {
            return;
        }
        if self.tab == 4 {
            if self.settings.field().kind == Kind::Secret {
                if input.trim().is_empty() {
                    return;
                }
                if self.settings.editing.is_none() {
                    self.settings.start_editing();
                }
                if let Some(text) = self.settings.editing.as_mut() {
                    text.push_str(input.trim());
                }
            } else if self.settings.editing.is_some() {
                for c in input.trim().chars().filter(|c| !c.is_control()) {
                    self.handle_settings_key(crossterm::event::KeyCode::Char(c));
                }
            }
        } else if self.top_filtering {
            self.top_filter
                .extend(input.chars().filter(|c| !c.is_control()));
        }
    }

    /// Keys while the Settings view is open. Returns whether the key was used.
    pub(crate) fn handle_settings_key(&mut self, code: crossterm::event::KeyCode) -> bool {
        use crossterm::event::KeyCode;
        let limit = text_limit(self.settings.field().kind);
        if let Some(text) = self.settings.editing.as_mut() {
            match code {
                KeyCode::Esc => self.settings.editing = None,
                KeyCode::Enter => {
                    let text = text.clone();
                    let field = self.settings.field();
                    if text.trim().is_empty()
                        && matches!(field.kind, Kind::Host | Kind::Port | Kind::Url)
                    {
                        self.save_setting(field, None);
                        return true;
                    }
                    match field.in_unit(self.settings.unit()).parse(&text) {
                        Ok(value) => self.save_setting(field, Some(value)),
                        Err(message) => self.settings.status = Some(Status::Error(message)),
                    }
                }
                KeyCode::Backspace => {
                    text.pop();
                }
                KeyCode::Char(c) if limit == usize::MAX || text.chars().count() < limit => {
                    text.push(c)
                }
                _ => {}
            }
            return true;
        }
        let field = self.settings.field();
        match code {
            KeyCode::PageDown => {
                if let Some(next) = FIELDS
                    .iter()
                    .enumerate()
                    .skip(self.settings.selected + 1)
                    .find(|(_, f)| f.section != field.section)
                {
                    self.settings.selected = next.0;
                }
            }
            KeyCode::PageUp => {
                let previous = FIELDS[..self.settings.selected]
                    .iter()
                    .rev()
                    .find(|f| f.section != field.section);
                self.settings.selected = previous
                    .and_then(|prev| FIELDS.iter().position(|f| f.section == prev.section))
                    .unwrap_or(0);
            }
            KeyCode::Up => self.settings.move_selection(false),
            KeyCode::Down => self.settings.move_selection(true),
            KeyCode::Home => self.settings.selected = 0,
            KeyCode::End => self.settings.selected = FIELDS.len() - 1,
            KeyCode::Left | KeyCode::Right => match field.kind {
                Kind::Choice { options, default } => {
                    let current = self
                        .settings
                        .value(field)
                        .and_then(Value::as_str)
                        .unwrap_or(default)
                        .to_owned();
                    let at = options
                        .iter()
                        .position(|name| *name == current)
                        .unwrap_or(0);
                    let len = options.len();
                    let next = if code == KeyCode::Right {
                        options[(at + 1) % len]
                    } else {
                        options[(at + len - 1) % len]
                    };
                    self.save_setting(field, Some(Value::from(next)));
                }
                Kind::Toggle { default } => {
                    let on = self
                        .settings
                        .value(field)
                        .and_then(Value::as_bool)
                        .unwrap_or(default);
                    self.save_setting(field, Some(Value::Bool(!on)));
                }
                _ => return false,
            },
            KeyCode::Enter | KeyCode::Char(' ') => match field.kind {
                Kind::Toggle { default } => {
                    let on = self
                        .settings
                        .value(field)
                        .and_then(Value::as_bool)
                        .unwrap_or(default);
                    self.save_setting(field, Some(Value::Bool(!on)));
                }
                Kind::Choice { options, default } => {
                    let current = self
                        .settings
                        .value(field)
                        .and_then(Value::as_str)
                        .unwrap_or(default)
                        .to_owned();
                    let at = options
                        .iter()
                        .position(|name| *name == current)
                        .unwrap_or(0);
                    let next = options[(at + 1) % options.len()];
                    self.save_setting(field, Some(Value::from(next)));
                }
                _ if code == KeyCode::Enter => self.settings.start_editing(),
                _ => return false,
            },
            KeyCode::Char('x') | KeyCode::Delete | KeyCode::Backspace => {
                self.save_setting(field, None)
            }
            _ => return false,
        }
        true
    }

    fn save_setting(&mut self, field: &'static Field, value: Option<Value>) {
        let display = field.in_unit(self.settings.unit());
        let shown = value
            .as_ref()
            .map(|value| display.display(value))
            .unwrap_or_else(|| format!("default ({})", display.default_display()));
        match self.settings.store(field, value) {
            Ok(config) => {
                self.settings.editing = None;
                self.apply_setting(field.key, &config);
                self.settings.status = Some(Status::Saved(format!(
                    "{} set to {shown}, saved and applied",
                    field.label
                )));
            }
            Err(message) => self.settings.status = Some(Status::Error(message)),
        }
    }

    pub(crate) fn draw_settings(&self, frame: &mut Frame, area: Rect) {
        let [list_area, detail_area] = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Min(5), Constraint::Length(7)])
            .areas(area);
        let settings = &self.settings;
        let label_width = FIELDS.iter().map(|f| f.label.len()).max().unwrap_or(0) + 4;
        let mut rows = Vec::new();
        let mut selected_row = 0;
        let mut section = "";
        let unit = settings.unit();
        for (index, field) in FIELDS.iter().enumerate() {
            let field = &field.in_unit(unit);
            if field.section != section {
                if !section.is_empty() {
                    rows.push(Row::new(vec![
                        Cell::from(""),
                        Cell::from(""),
                        Cell::from(""),
                    ]));
                }
                section = field.section;
                rows.push(Row::new(vec![
                    Cell::from(Line::from(vec![
                        Span::styled("◆ ", Style::default().fg(DIM)),
                        heading_span(section),
                    ])),
                    Cell::from(""),
                    Cell::from(""),
                ]));
            }
            let selected = index == settings.selected;
            if selected {
                selected_row = rows.len();
            }
            let label_cell = Cell::from(Line::from(vec![
                Span::styled(
                    if selected { "▸ " } else { "  " },
                    Style::default().fg(CYAN),
                ),
                Span::styled(field.label, Style::default().fg(Color::White)),
            ]));
            let value_cell = match (selected, &settings.editing) {
                (true, Some(text)) => {
                    // A credential shows how much was typed, not what.
                    let shown = match field.kind {
                        Kind::Secret => "•".repeat(text.chars().take(40).count()),
                        _ => text.clone(),
                    };
                    let mut spans = vec![Span::styled(
                        format!("{shown}▏"),
                        Style::default().fg(YELLOW).add_modifier(Modifier::BOLD),
                    )];
                    let suffix = match field.kind {
                        Kind::Rate { .. } => " MiB/s",
                        Kind::Temperature { unit, .. } => unit.suffix(),
                        Kind::Number { unit: "%", .. } => "%",
                        Kind::Number {
                            unit: "samples", ..
                        } => " samples",
                        Kind::Number { unit: "tokens", .. } => " tokens",
                        _ => "",
                    };
                    spans.push(Span::styled(suffix, Style::default().fg(MUTED)));
                    Cell::from(Line::from(spans))
                }
                _ => match settings.value(field) {
                    Some(value) => Cell::from(field.display(value)).style(
                        Style::default()
                            .fg(Color::White)
                            .add_modifier(Modifier::BOLD),
                    ),
                    None => Cell::from(field.default_display()).style(Style::default().fg(MUTED)),
                },
            };
            let default_cell =
                if settings.value(field).is_some() && (settings.editing.is_none() || !selected) {
                    Cell::from(format!("default {}", field.default_display()))
                        .style(Style::default().fg(DIM))
                } else {
                    Cell::from("")
                };
            rows.push(Row::new(vec![label_cell, value_cell, default_cell]));
        }
        let list_inner = draw_canvas_panel(
            frame,
            list_area,
            Line::from(heading_span("settings")),
            None,
            None,
        );
        let total_rows = rows.len();
        let visible = usize::from(list_inner.height);
        let table_area = if total_rows > visible && list_inner.width > 2 {
            Rect::new(
                list_inner.x,
                list_inner.y,
                list_inner.width - 1,
                list_inner.height,
            )
        } else {
            list_inner
        };
        // Keep the selected group together. Landing on the first setting
        // should leave the following settings in view even on a short screen.
        let group_left = FIELDS
            .iter()
            .skip(settings.selected)
            .take_while(|f| f.section == settings.field().section)
            .count();
        let offset = (selected_row + group_left)
            .saturating_sub(visible)
            .min(selected_row.saturating_sub(1));
        let table = Table::new(
            rows.into_iter().skip(offset),
            [
                Constraint::Length(label_width as u16),
                Constraint::Min(24),
                Constraint::Length(18),
            ],
        )
        .column_spacing(1)
        .row_highlight_style(Style::default().bg(SELECTED_ROW));
        let mut table_state = TableState::default().with_selected(Some(selected_row - offset));
        frame.render_stateful_widget(table, table_area, &mut table_state);
        render_scrollbar(
            frame,
            list_inner,
            total_rows,
            visible,
            offset + table_state.offset(),
        );

        let field = settings.field();
        let mut detail = vec![Line::from(Span::styled(
            field.help,
            Style::default().fg(Color::White),
        ))];
        // What the engine says about its key, while that field is selected
        // and the view is not already asking for it.
        let asking = matches!(settings.status, Some(Status::Notice(_)));
        if field.kind == Kind::Secret && !asking {
            let runtime = &self.collector.current.runtime;
            let engine = runtime
                .provider
                .as_deref()
                .unwrap_or("The inference engine");
            match runtime.key_need() {
                Some(crate::runtime_diagnostics::KeyNeed::Missing) => {
                    detail.push(Line::from(Span::styled(
                        format!("{engine} asks for an API key."),
                        Style::default().fg(YELLOW),
                    )))
                }
                Some(crate::runtime_diagnostics::KeyNeed::Rejected) => {
                    detail.push(Line::from(Span::styled(
                        format!("✖ {engine} refused the key it was sent."),
                        Style::default().fg(RED),
                    )))
                }
                None => {}
            }
        }
        if let Some(reason) = &settings.broken {
            detail.push(Line::from(Span::styled(
                format!("{reason}. Fix it by hand; Settings won't overwrite it."),
                Style::default().fg(RED),
            )));
        } else if let Some(status) = &settings.status {
            detail.push(match status {
                Status::Saved(text) => Line::from(Span::styled(
                    format!("✓ {text}"),
                    Style::default().fg(GREEN),
                )),
                Status::Error(text) => {
                    Line::from(Span::styled(format!("✖ {text}"), Style::default().fg(RED)))
                }
                Status::Notice(text) => {
                    Line::from(Span::styled(text.clone(), Style::default().fg(YELLOW)))
                }
            });
        }
        detail.push(Line::from(Span::styled(
            if settings.editing.is_some() && field.kind == Kind::Secret {
                "Paste the token alone · Enter saves · Esc cancels"
            } else if settings.editing.is_some() {
                "Editing value"
            } else if matches!(field.kind, Kind::Toggle { .. }) {
                "Space toggles this setting. Changes apply immediately and are saved."
            } else if matches!(field.kind, Kind::Choice { .. }) {
                "←→ cycles through values. Changes apply immediately and are saved."
            } else {
                "Changes apply immediately and are saved."
            },
            Style::default().fg(MUTED),
        )));
        // What the view asks for comes first: it must not wrap out of sight.
        if asking {
            let last = detail.len() - 1;
            detail[..last].rotate_right(1);
        }
        let mut path = settings.display_path();
        if Line::from(path.as_str()).width() > usize::from(detail_area.width.saturating_sub(4)) {
            if let Some(name) = settings.path.file_name() {
                path = format!("…{}{}", std::path::MAIN_SEPARATOR, name.to_string_lossy());
            }
        }
        let detail_inner = draw_canvas_panel(
            frame,
            detail_area,
            Line::from(Span::styled(path, Style::default().fg(MUTED))),
            None,
            None,
        );
        frame.render_widget(
            Paragraph::new(detail).wrap(Wrap { trim: true }),
            detail_inner,
        );
    }
}

#[cfg(test)]
#[path = "tests/settings.rs"]
mod tests;
