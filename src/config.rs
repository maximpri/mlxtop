// SPDX-License-Identifier: MIT
//! Persistent configuration, precedence, bounds and severity thresholds.
use crate::domain::{Tone, MIB};
use crate::logging::diagnostics_log;
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::{env, fs};
pub(crate) const CPU_TEMP_WARM_C: u64 = 75;
pub(crate) const CPU_TEMP_HOT_C: u64 = 85;
pub(crate) const GPU_TEMP_WARM_C: u64 = 75;
pub(crate) const GPU_TEMP_HOT_C: u64 = 85;
pub(crate) const CPU_WARN_LOAD: u64 = 75;
pub(crate) const CPU_CRITICAL_LOAD: u64 = 90;
pub(crate) const GPU_MEMORY_WARN: u64 = 90;
pub(crate) const GPU_MEMORY_CRITICAL: u64 = 97;
pub(crate) const CACHE_LOW_PERCENT: u64 = 20;
pub(crate) const CACHE_GOOD_PERCENT: u64 = 50;
pub(crate) const CACHE_GRADED_PROMPT: u64 = 4096;
pub(crate) const MEMORY_WARN_LOAD: u64 = 70;
pub(crate) const MEMORY_CRITICAL_LOAD: u64 = 85;
pub(crate) const GPU_WARN_LOAD: u64 = 75;
pub(crate) const GPU_CRITICAL_LOAD: u64 = 90;
pub(crate) const SWAP_WARN_RATE: u64 = MIB;
pub(crate) const SWAP_CRITICAL_RATE: u64 = 16 * MIB;
pub(crate) const COMPRESSION_WARN_RATE: u64 = 64 * MIB;
pub(crate) const SWAP_WARN_EXIT: u64 = 2 * MIB;
/** Churn rate that turns "paging active" on; `swap_warn_exit` turns it off. */
pub(crate) const PAGING_ACTIVE_ENTER_RATE: u64 = 4 * MIB;
/// Free memory at or below this percentage counts as tight even while macOS
/// still reports normal pressure.
pub(crate) const TIGHT_FREE_PERCENT: u8 = 10;
/// File pages read back at twice the critical swap rate while memory is
/// tight are heavy paging only once it lasts this many samples: on a Mac
/// that keeps 5–10% free, one second of it is a burst (a process opening a
/// large file) that slows nothing. Measured on the owner's server
/// 2026-12-06: six of nine HEAVY PAGING alarms were single seconds at
/// 45–87 MiB/s, with generation steady at 149–172 tok/s through them.
pub(crate) const FILE_THRASH_SAMPLES: u8 = 3;
pub(crate) const COMPRESSION_WARN_EXIT: u64 = 32 * MIB;
pub(crate) const GPU_WARN_EXIT: u64 = 70;
pub(crate) const DEFAULT_OMLX_HOST: &str = "127.0.0.1";
pub(crate) const DEFAULT_OMLX_PORT: u16 = 8000;

/// A credential from the config file. It never prints: `Debug` shows only
/// that one is set, so a logged `Config` cannot carry it.
#[derive(Deserialize, Clone, Default, PartialEq, Eq)]
#[serde(transparent)]
pub(crate) struct Secret(String);

impl Secret {
    pub(crate) fn from_raw(value: String) -> Self {
        Self(value)
    }

    /// The credential itself, trimmed; `None` when it is blank.
    pub(crate) fn expose(&self) -> Option<&str> {
        Some(self.0.trim()).filter(|key| !key.is_empty())
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("<set>")
    }
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
pub(crate) struct Config {
    /// The key sent to the monitored inference engine when it asks for one.
    pub(crate) api_key: Option<Secret>,
    pub(crate) interval: Option<u64>,
    pub(crate) history: Option<usize>,
    /// Monitored inference server (any of the 17 supported engines, local or remote).
    pub(crate) provider: Option<ProviderConfig>,
    /// Legacy oMLX-only endpoint section; still honoured as a fallback when `provider` is unset.
    pub(crate) omx: Option<OmxConfig>,
    pub(crate) memory_warn_load: Option<u64>,
    pub(crate) memory_critical_load: Option<u64>,
    pub(crate) gpu_warn_load: Option<u64>,
    pub(crate) gpu_critical_load: Option<u64>,
    pub(crate) swap_warn_rate: Option<u64>,
    pub(crate) swap_critical_rate: Option<u64>,
    pub(crate) compression_warn_rate: Option<u64>,
    pub(crate) swap_warn_exit: Option<u64>,
    pub(crate) compression_warn_exit: Option<u64>,
    pub(crate) gpu_warn_exit: Option<u64>,
    pub(crate) cpu_temp_warm_c: Option<f64>,
    pub(crate) cpu_temp_hot_c: Option<f64>,
    pub(crate) gpu_temp_warm_c: Option<f64>,
    pub(crate) gpu_temp_hot_c: Option<f64>,
    pub(crate) cpu_warn_load: Option<u64>,
    pub(crate) cpu_critical_load: Option<u64>,
    pub(crate) gpu_memory_warn: Option<u64>,
    pub(crate) gpu_memory_critical: Option<u64>,
    pub(crate) cache_low_percent: Option<u64>,
    pub(crate) cache_good_percent: Option<u64>,
    pub(crate) cache_graded_prompt: Option<u64>,
    pub(crate) paging_active_rate: Option<u64>,
    pub(crate) tight_free_percent: Option<u64>,
    pub(crate) file_thrash_samples: Option<u64>,
    /// `false` silences the critical-condition bell and banner.
    pub(crate) alarms: Option<bool>,
    /// `false` keeps no usual speeds across runs: the baseline file is
    /// neither read nor written. Unset keeps them.
    pub(crate) baselines: Option<bool>,
    /// The colour scheme: dark, light, contrast, colorblind or terminal.
    pub(crate) theme: Option<String>,
    pub(crate) temperature_unit: Option<String>,
    /// Capture clicks, scrolling and border drags by default. With `false`
    /// the terminal handles text selection until the user presses `m`.
    pub(crate) mouse: Option<bool>,
    /// `false` never asks the terminal to change the mouse pointer's shape
    /// (OSC 22) over the Overview's borders and charts. Unset changes it.
    pub(crate) pointer_shapes: Option<bool>,
    /// `false` never reads each process's compressed memory (`top`, every
    /// few seconds on macOS): a compressor spike is then told without the
    /// processes it moved, and Processes has no compressed column. Unset
    /// reads it.
    pub(crate) compressed_processes: Option<bool>,
    pub(crate) journal: Option<JournalConfig>,
    /// Which Overview dashboards are shown: one key per dashboard, `false`
    /// to hide it. Read by `panels::Selection`, which ignores a key that is
    /// not a dashboard's; kept here so the file's shape is known.
    pub(crate) panels: Option<serde_json::Map<String, serde_json::Value>>,
}

/// Which routine events the Journal records; unset means recorded. System
/// rows and critical states are always recorded.
#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
pub(crate) struct JournalConfig {
    pub(crate) prompts: Option<bool>,
    pub(crate) llm: Option<bool>,
    pub(crate) queue: Option<bool>,
    pub(crate) memory: Option<bool>,
    pub(crate) paging: Option<bool>,
    pub(crate) gpu: Option<bool>,
    pub(crate) thermal: Option<bool>,
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
pub(crate) struct ProviderConfig {
    pub(crate) engine: Option<String>,
    pub(crate) url: Option<String>,
    pub(crate) host: Option<String>,
    pub(crate) port: Option<u16>,
    pub(crate) allow_remote_auth: Option<bool>,
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
pub(crate) struct OmxConfig {
    pub(crate) host: Option<String>,
    pub(crate) port: Option<u16>,
}

impl Config {
    pub(crate) const MOUSE_DEFAULT: bool = true;

    pub(crate) fn mouse_capture(&self) -> bool {
        self.mouse.unwrap_or(Self::MOUSE_DEFAULT)
    }

    /// The configured inference-engine key, when one is set.
    pub(crate) fn api_key(&self) -> Option<String> {
        self.api_key
            .as_ref()
            .and_then(Secret::expose)
            .map(str::to_owned)
    }

    /// Selected inference engine from `provider.engine`, or `None` for auto-detect.
    pub(crate) fn provider_engine(&self) -> Option<&str> {
        self.provider
            .as_ref()?
            .engine
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty() && !name.eq_ignore_ascii_case("auto"))
    }

    /// Configured endpoint URL from `provider.url`, when non-empty.
    pub(crate) fn provider_url(&self) -> Option<&str> {
        self.provider
            .as_ref()?
            .url
            .as_deref()
            .map(str::trim)
            .filter(|url| !url.is_empty())
    }

    /// Configured server host from `provider.host`, when non-empty.
    pub(crate) fn provider_host(&self) -> Option<&str> {
        self.provider
            .as_ref()?
            .host
            .as_deref()
            .map(str::trim)
            .filter(|host| !host.is_empty())
    }

    /// Configured server port from `provider.port`, when valid (`> 0`).
    pub(crate) fn provider_port(&self) -> Option<u16> {
        self.provider.as_ref()?.port.filter(|port| *port > 0)
    }

    /// Whether sending credentials to a remote (non-loopback) inference server is allowed.
    pub(crate) fn allow_remote_auth(&self) -> bool {
        self.provider
            .as_ref()
            .and_then(|p| p.allow_remote_auth)
            .unwrap_or(false)
    }
}

pub(crate) fn load_config() -> Config {
    load_config_from(&config_path())
}

/// Why the config file was ignored at start, so the screen can say so once.
static CONFIG_IGNORED: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

pub(crate) fn config_ignored() -> Option<String> {
    CONFIG_IGNORED.lock().ok().and_then(|reason| reason.clone())
}

pub(crate) fn load_config_from(config_path: &Path) -> Config {
    match fs::read_to_string(config_path) {
        Ok(text) => match serde_json::from_str::<Config>(&text) {
            Ok(config) => {
                diagnostics_log(
                    "INFO",
                    "config_loaded",
                    format!("path={}", config_path.display()),
                );
                config
            }
            Err(e) => {
                diagnostics_log(
                    "WARN",
                    "config_parse_error",
                    format!("path={} error={}", config_path.display(), e),
                );
                if let Ok(mut ignored) = CONFIG_IGNORED.lock() {
                    *ignored = Some(e.to_string());
                }
                Config::default()
            }
        },
        Err(_) => Config::default(),
    }
}

pub(crate) const INTERVAL_MIN: u64 = 1;
pub(crate) const INTERVAL_MAX: u64 = 60;
pub(crate) const INTERVAL_DEFAULT: u64 = 1;
pub(crate) const HISTORY_MIN: usize = 20;
pub(crate) const HISTORY_MAX: usize = 3600;
pub(crate) const HISTORY_DEFAULT: usize = 300;

/**
 * Resolve `interval` from the config file.
 *
 * An out-of-range entry falls back to the default and reports `true` so the
 * caller can log it: a typo in a file the user edits by hand should not stop
 * mlxtop from starting. An out-of-range CLI argument is still a hard error,
 * because the user typed it just now and can see the message.
 */
pub(crate) fn config_interval(config: &Config) -> (u64, bool) {
    match config.interval {
        Some(value) if (INTERVAL_MIN..=INTERVAL_MAX).contains(&value) => (value, false),
        Some(_) => (INTERVAL_DEFAULT, true),
        None => (INTERVAL_DEFAULT, false),
    }
}

/**
 * Resolve `history` from the config file, with the same fallback rule as
 * [`config_interval`].
 */
pub(crate) fn config_history(config: &Config) -> (usize, bool) {
    match config.history {
        Some(value) if (HISTORY_MIN..=HISTORY_MAX).contains(&value) => (value, false),
        Some(_) => (HISTORY_DEFAULT, true),
        None => (HISTORY_DEFAULT, false),
    }
}

pub(crate) fn config_path() -> PathBuf {
    config_path_in(home_dir())
}

/// `HOME`, or `USERPROFILE` on Windows where `HOME` is usually unset.
pub(crate) fn home_dir() -> Option<PathBuf> {
    env::var_os("HOME")
        .or_else(|| env::var_os("USERPROFILE"))
        .filter(|home| !home.is_empty())
        .map(PathBuf::from)
}

pub(crate) fn config_path_in(home: Option<PathBuf>) -> PathBuf {
    if let Some(home) = home {
        home.join(".config/mlxtop/config.json")
    } else {
        PathBuf::from("config.json")
    }
}

/**
 * Effective severity thresholds for one run.
 *
 * Defaults mirror the built-in constants; every field can be replaced by the
 * matching key in `~/.config/mlxtop/config.json`. Values are resolved once at
 * startup and then handed to the severity, alert and correlation code, so a
 * configured value changes what the user actually sees.
 */
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Thresholds {
    pub(crate) memory_warn_load: u64,
    pub(crate) memory_critical_load: u64,
    pub(crate) gpu_warn_load: u64,
    pub(crate) gpu_critical_load: u64,
    pub(crate) gpu_warn_exit: u64,
    pub(crate) cpu_temp_warm_c: f64,
    pub(crate) cpu_temp_hot_c: f64,
    pub(crate) gpu_temp_warm_c: f64,
    pub(crate) gpu_temp_hot_c: f64,
    pub(crate) cpu_warn_load: u64,
    pub(crate) cpu_critical_load: u64,
    pub(crate) gpu_memory_warn: u64,
    pub(crate) gpu_memory_critical: u64,
    pub(crate) cache_low_percent: u64,
    pub(crate) cache_good_percent: u64,
    pub(crate) cache_graded_prompt: u64,
    pub(crate) paging_active_rate: u64,
    pub(crate) tight_free_percent: u64,
    pub(crate) file_thrash_samples: u64,
    pub(crate) swap_warn_rate: u64,
    pub(crate) swap_critical_rate: u64,
    pub(crate) swap_warn_exit: u64,
    pub(crate) compression_warn_rate: u64,
    pub(crate) compression_warn_exit: u64,
}

impl Default for Thresholds {
    fn default() -> Self {
        Self {
            memory_warn_load: MEMORY_WARN_LOAD,
            memory_critical_load: MEMORY_CRITICAL_LOAD,
            gpu_warn_load: GPU_WARN_LOAD,
            gpu_critical_load: GPU_CRITICAL_LOAD,
            gpu_warn_exit: GPU_WARN_EXIT,
            cpu_temp_warm_c: CPU_TEMP_WARM_C as f64,
            cpu_temp_hot_c: CPU_TEMP_HOT_C as f64,
            gpu_temp_warm_c: GPU_TEMP_WARM_C as f64,
            gpu_temp_hot_c: GPU_TEMP_HOT_C as f64,
            cpu_warn_load: CPU_WARN_LOAD,
            cpu_critical_load: CPU_CRITICAL_LOAD,
            gpu_memory_warn: GPU_MEMORY_WARN,
            gpu_memory_critical: GPU_MEMORY_CRITICAL,
            cache_low_percent: CACHE_LOW_PERCENT,
            cache_good_percent: CACHE_GOOD_PERCENT,
            cache_graded_prompt: CACHE_GRADED_PROMPT,
            paging_active_rate: PAGING_ACTIVE_ENTER_RATE,
            tight_free_percent: u64::from(TIGHT_FREE_PERCENT),
            file_thrash_samples: u64::from(FILE_THRASH_SAMPLES),
            swap_warn_rate: SWAP_WARN_RATE,
            swap_critical_rate: SWAP_CRITICAL_RATE,
            swap_warn_exit: SWAP_WARN_EXIT,
            compression_warn_rate: COMPRESSION_WARN_RATE,
            compression_warn_exit: COMPRESSION_WARN_EXIT,
        }
    }
}

impl Config {
    /// Reject conflicting edits before saving. Other keys can still be
    /// repaired independently if someone hand-edited the file.
    pub(crate) fn check_threshold_edit(&self, key: &str) -> Result<(), String> {
        let d = Thresholds::default();
        let issue = match key {
            "cpu_temp_warm_c" | "cpu_temp_hot_c"
                if self.cpu_temp_warm_c.unwrap_or(d.cpu_temp_warm_c) + 1.0
                    > self.cpu_temp_hot_c.unwrap_or(d.cpu_temp_hot_c) =>
            {
                Some("Keep CPU warm at least one sensor degree below CPU hot")
            }
            "gpu_temp_warm_c" | "gpu_temp_hot_c"
                if self.gpu_temp_warm_c.unwrap_or(d.gpu_temp_warm_c) + 1.0
                    > self.gpu_temp_hot_c.unwrap_or(d.gpu_temp_hot_c) =>
            {
                Some("Keep GPU warm at least one sensor degree below GPU hot")
            }
            "cpu_warn_load" | "cpu_critical_load"
                if self.cpu_warn_load.unwrap_or(d.cpu_warn_load)
                    >= self.cpu_critical_load.unwrap_or(d.cpu_critical_load) =>
            {
                Some("CPU busy must be below CPU saturated")
            }
            "gpu_memory_warn" | "gpu_memory_critical"
                if self.gpu_memory_warn.unwrap_or(d.gpu_memory_warn)
                    >= self.gpu_memory_critical.unwrap_or(d.gpu_memory_critical) =>
            {
                Some("GPU memory warning must be below critical")
            }
            "cache_low_percent" | "cache_good_percent"
                if self.cache_low_percent.unwrap_or(d.cache_low_percent)
                    >= self.cache_good_percent.unwrap_or(d.cache_good_percent) =>
            {
                Some("Low cache reuse must be below good cache reuse")
            }
            "paging_active_rate" | "swap_warn_exit"
                if self.paging_active_rate.unwrap_or(d.paging_active_rate)
                    <= self.swap_warn_exit.unwrap_or(d.swap_warn_exit) =>
            {
                Some("Paging active must be above the clearing rate")
            }
            _ => None,
        };
        issue.map_or(Ok(()), |msg| Err(msg.into()))
    }
}

impl Thresholds {
    pub(crate) fn cpu_tone(self, percent: f64) -> Tone {
        if percent >= self.cpu_critical_load as f64 {
            Tone::Red
        } else if percent >= self.cpu_warn_load as f64 {
            Tone::Yellow
        } else {
            Tone::Cyan
        }
    }

    pub(crate) fn gpu_memory_tone(self, percent: f64) -> Option<Tone> {
        if percent >= self.gpu_memory_critical as f64 {
            Some(Tone::Red)
        } else if percent >= self.gpu_memory_warn as f64 {
            Some(Tone::Yellow)
        } else {
            None
        }
    }

    pub(crate) fn from_config(config: &Config) -> Self {
        let defaults = Self::default();
        Self {
            memory_warn_load: config.memory_warn_load.unwrap_or(defaults.memory_warn_load),
            memory_critical_load: config
                .memory_critical_load
                .unwrap_or(defaults.memory_critical_load),
            gpu_warn_load: config.gpu_warn_load.unwrap_or(defaults.gpu_warn_load),
            gpu_critical_load: config
                .gpu_critical_load
                .unwrap_or(defaults.gpu_critical_load),
            gpu_warn_exit: config.gpu_warn_exit.unwrap_or(defaults.gpu_warn_exit),
            cpu_temp_warm_c: config.cpu_temp_warm_c.unwrap_or(defaults.cpu_temp_warm_c),
            cpu_temp_hot_c: config.cpu_temp_hot_c.unwrap_or(defaults.cpu_temp_hot_c),
            gpu_temp_warm_c: config.gpu_temp_warm_c.unwrap_or(defaults.gpu_temp_warm_c),
            gpu_temp_hot_c: config.gpu_temp_hot_c.unwrap_or(defaults.gpu_temp_hot_c),
            cpu_warn_load: config.cpu_warn_load.unwrap_or(defaults.cpu_warn_load),
            cpu_critical_load: config
                .cpu_critical_load
                .unwrap_or(defaults.cpu_critical_load),
            gpu_memory_warn: config.gpu_memory_warn.unwrap_or(defaults.gpu_memory_warn),
            gpu_memory_critical: config
                .gpu_memory_critical
                .unwrap_or(defaults.gpu_memory_critical),
            cache_low_percent: config
                .cache_low_percent
                .unwrap_or(defaults.cache_low_percent),
            cache_good_percent: config
                .cache_good_percent
                .unwrap_or(defaults.cache_good_percent),
            cache_graded_prompt: config
                .cache_graded_prompt
                .unwrap_or(defaults.cache_graded_prompt),
            paging_active_rate: config
                .paging_active_rate
                .unwrap_or(defaults.paging_active_rate),
            tight_free_percent: config
                .tight_free_percent
                .unwrap_or(defaults.tight_free_percent),
            file_thrash_samples: config
                .file_thrash_samples
                .unwrap_or(defaults.file_thrash_samples),
            swap_warn_rate: config.swap_warn_rate.unwrap_or(defaults.swap_warn_rate),
            swap_critical_rate: config
                .swap_critical_rate
                .unwrap_or(defaults.swap_critical_rate),
            swap_warn_exit: config.swap_warn_exit.unwrap_or(defaults.swap_warn_exit),
            compression_warn_rate: config
                .compression_warn_rate
                .unwrap_or(defaults.compression_warn_rate),
            compression_warn_exit: config
                .compression_warn_exit
                .unwrap_or(defaults.compression_warn_exit),
        }
        .normalized()
    }

    /**
     * Keep the bands usable no matter what the file says: percentages stay
     * within 0..=100, a critical level never sits below its warning level,
     * and a hysteresis exit never sits above the level that turns the state
     * on. Bad input is clamped rather than rejected so a single stray value
     * cannot silently remove a severity band.
     */
    pub(crate) fn normalized(mut self) -> Self {
        self.memory_warn_load = self.memory_warn_load.min(100);
        self.memory_critical_load = self.memory_critical_load.clamp(self.memory_warn_load, 100);
        self.cpu_temp_warm_c = self.cpu_temp_warm_c.clamp(0.0, 124.0);
        self.cpu_temp_hot_c = self.cpu_temp_hot_c.clamp(self.cpu_temp_warm_c + 1.0, 125.0);
        self.gpu_temp_warm_c = self.gpu_temp_warm_c.clamp(0.0, 124.0);
        self.gpu_temp_hot_c = self.gpu_temp_hot_c.clamp(self.gpu_temp_warm_c + 1.0, 125.0);
        self.cpu_warn_load = self.cpu_warn_load.min(99);
        self.cpu_critical_load = self.cpu_critical_load.clamp(self.cpu_warn_load + 1, 100);
        self.gpu_memory_warn = self.gpu_memory_warn.min(99);
        self.gpu_memory_critical = self
            .gpu_memory_critical
            .clamp(self.gpu_memory_warn + 1, 100);
        self.cache_low_percent = self.cache_low_percent.min(99);
        self.cache_good_percent = self
            .cache_good_percent
            .clamp(self.cache_low_percent + 1, 100);
        self.cache_graded_prompt = self.cache_graded_prompt.max(1);
        self.tight_free_percent = self.tight_free_percent.min(100);
        self.file_thrash_samples = self.file_thrash_samples.clamp(1, 255);
        self.paging_active_rate = self.paging_active_rate.max(1);
        self.gpu_warn_load = self.gpu_warn_load.min(100);
        self.gpu_critical_load = self.gpu_critical_load.clamp(self.gpu_warn_load, 100);
        self.gpu_warn_exit = self.gpu_warn_exit.min(self.gpu_warn_load);
        self.swap_critical_rate = self.swap_critical_rate.max(self.swap_warn_rate);
        self.compression_warn_exit = self.compression_warn_exit.min(self.compression_warn_rate);
        self
    }
}

/** Shared warn/critical banding used by every load-style indicator. */
pub(crate) fn load_tone(value: u64, warn: u64, critical: u64) -> Tone {
    if value >= critical {
        Tone::Red
    } else if value >= warn {
        Tone::Yellow
    } else {
        Tone::Green
    }
}

pub(crate) fn load_doctor_config(path: &Path) -> Result<Config, &'static str> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Config::default()),
        Err(_) => return Err("cannot read mlxtop configuration file"),
    };
    let config: Config = serde_json::from_str(&text)
        .map_err(|_| "invalid mlxtop configuration JSON or field type")?;
    if config_interval(&config).1 || config_history(&config).1 {
        return Err("configuration interval/history is out of range");
    }
    if config.omx.as_ref().and_then(|omx| omx.port) == Some(0) {
        return Err("oMLX port must be between 1 and 65535");
    }
    if config.provider.as_ref().and_then(|p| p.port) == Some(0) {
        return Err("provider port must be between 1 and 65535");
    }
    if let Some(url) = config.provider_url() {
        if crate::runtime_diagnostics::safe_endpoint(url).is_none() {
            return Err("provider URL must be a valid http:// or https:// address");
        }
    }
    if let Some(engine) = config.provider_engine() {
        if crate::providers::canonical_provider(engine).is_none() {
            return Err("unsupported provider engine in configuration");
        }
    }
    Ok(config)
}
