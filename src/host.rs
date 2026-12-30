// SPDX-License-Identifier: MIT
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime};
use std::{fs, thread};

use crate::logging::{diagnostics_log, log_field};
/// A sleeping Apple GPU can expose its sensor key without a valid reading.
#[derive(Clone, Copy, Default)]
pub(crate) struct AppleTemperatures {
    pub(crate) cpu: Option<u64>,
    pub(crate) gpu: Option<u64>,
    pub(crate) gpu_sensor: bool,
}

/// Apple Silicon's IOAccelerator PerformanceStatistics, in bytes and percent.
#[derive(Clone, Copy, Debug)]
pub(crate) struct AppleGpu {
    pub(crate) utilization: u8,
    pub(crate) allocated: u64,
    pub(crate) in_use: u64,
    pub(crate) renderer: Option<u8>,
    pub(crate) tiler: Option<u8>,
}

pub(crate) const COMMAND_TIMEOUT: Duration = Duration::from_secs(1);

/// Programs whose start has failed and been logged since they last ran.
static SPAWN_FAILED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// True the first time `program` fails to start (until it starts again).
pub(crate) fn first_spawn_failure(program: &str) -> bool {
    let Ok(mut failed) = SPAWN_FAILED.lock() else {
        return true;
    };
    if failed.iter().any(|name| name == program) {
        false
    } else {
        failed.push(program.to_owned());
        true
    }
}

fn spawned(program: &str) {
    if let Ok(mut failed) = SPAWN_FAILED.lock() {
        failed.retain(|name| name != program);
    }
}

pub(crate) fn command_text(program: &str, args: &[&str]) -> Option<String> {
    let command = || {
        format!(
            "program={} args={}",
            log_field(program),
            args.iter()
                .map(|arg| log_field(arg))
                .collect::<Vec<_>>()
                .join(",")
        )
    };
    let mut builder = Command::new(program);
    // Numbers are parsed with a dot whatever the user's locale: `ps` and
    // `sysctl` print `2,6` under a comma-decimal locale. Text stays UTF-8.
    builder.env_remove("LC_ALL").env("LC_NUMERIC", "C");
    if let Ok(all) = std::env::var("LC_ALL") {
        if !all.is_empty() {
            builder.env("LC_CTYPE", all);
        }
    }
    let mut child = match builder
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(child) => {
            spawned(program);
            child
        }
        Err(error) => {
            // A missing optional tool (nvidia-smi without NVIDIA drivers) is
            // said once, not on every sample.
            if first_spawn_failure(program) {
                diagnostics_log(
                    "WARN",
                    "command_spawn_failed",
                    format!("{} error={}", command(), log_field(&error.to_string())),
                );
            }
            return None;
        }
    };
    let Some(mut stdout) = child.stdout.take() else {
        diagnostics_log("WARN", "command_stdout_unavailable", command());
        let _ = child.kill();
        let _ = child.wait();
        return None;
    };
    let command_context = command();
    let reader = thread::spawn(move || {
        // One undecodable byte (a process argument in another encoding)
        // must not discard the whole reading.
        let mut output = Vec::new();
        match stdout.read_to_end(&mut output) {
            Ok(_) => Some(String::from_utf8_lossy(&output).into_owned()),
            Err(error) => {
                diagnostics_log(
                    "WARN",
                    "command_read_failed",
                    format!(
                        "{} error={}",
                        command_context,
                        log_field(&error.to_string())
                    ),
                );
                None
            }
        }
    });
    let deadline = Instant::now() + COMMAND_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let output = match reader.join() {
                    Ok(Some(output)) => output,
                    Ok(None) => return None,
                    Err(_) => {
                        diagnostics_log("WARN", "command_reader_panicked", command());
                        return None;
                    }
                };
                // lsof exits 1 when it finds nothing: a process that
                // listens on no port, not a failure.
                if program.ends_with("lsof") && status.code() == Some(1) {
                    return Some(output);
                }
                if !status.success() {
                    diagnostics_log(
                        "WARN",
                        "command_nonzero_exit",
                        format!("{} code={:?}", command(), status.code()),
                    );
                    return None;
                }
                return Some(output);
            }
            Err(error) => {
                diagnostics_log(
                    "WARN",
                    "command_wait_failed",
                    format!("{} error={}", command(), log_field(&error.to_string())),
                );
                let _ = child.kill();
                let _ = child.wait();
                let _ = reader.join();
                return None;
            }
            Ok(None) if Instant::now() >= deadline => {
                diagnostics_log("WARN", "command_timeout", command());
                let _ = child.kill();
                let _ = child.wait();
                let _ = reader.join();
                return None;
            }
            Ok(None) => thread::sleep(Duration::from_millis(5)),
        }
    }
}

/// Local wall-clock time and the local offset from UTC (`+HHMM`) in seconds.
pub(crate) fn now_clock(host: &dyn Host, platform: Platform) -> (String, Option<i32>) {
    if let Some(clock) = host.clock() {
        return clock;
    }
    if platform == Platform::Windows {
        return local_clock();
    }
    let Some(value) = host.command("/bin/date", &["+%H:%M:%S %z"]) else {
        return ("??:??:??".into(), None);
    };
    let mut fields = value.split_whitespace();
    let clock = fields.next().unwrap_or("??:??:??").to_string();
    (clock, fields.next().and_then(parse_utc_offset))
}

fn local_clock() -> (String, Option<i32>) {
    let now = jiff::ZonedDateTime::now();
    (
        now.strftime("%H:%M:%S").to_string(),
        Some(now.offset().seconds()),
    )
}

fn parse_utc_offset(text: &str) -> Option<i32> {
    let (sign, digits) = match text.as_bytes().first()? {
        b'+' => (1, &text[1..]),
        b'-' => (-1, &text[1..]),
        _ => return None,
    };
    if digits.len() != 4 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let hours: i32 = digits[..2].parse().ok()?;
    let minutes: i32 = digits[2..].parse().ok()?;
    (hours <= 23 && minutes <= 59).then_some(sign * (hours * 3_600 + minutes * 60))
}
// Operating-system inputs read by the collectors.
//
// Collectors reach commands and files only through [`Host`], so the parsing
// and classification paths for both platforms can be driven by recorded
// fixtures in tests. [`System`] is the production implementation; it adds no
// behavior beyond the bounded command runner and plain file reads.

pub(crate) trait Host: Send {
    /// Local wall-clock `HH:MM:SS` and UTC offset in seconds without spawning
    /// a subprocess. `None` falls back to `/bin/date` for recorded test hosts.
    fn clock(&self) -> Option<(String, Option<i32>)> {
        None
    }
    /// Standard output of a successful command, or `None`.
    fn command(&self, program: &str, args: &[&str]) -> Option<String>;
    /// Whole text file, or `None` when it cannot be read.
    fn read_file(&self, path: &Path) -> Option<String>;
    /// At most the first `max_bytes` of a regular file, so a large one is
    /// never read whole (a safetensors shard's header, not its weights);
    /// `None` when it cannot be read, as on a host with no files.
    fn read_prefix(&self, _path: &Path, _max_bytes: u64) -> Option<Vec<u8>> {
        None
    }
    /// When a file last changed, or `None` when it cannot be read.
    fn modified(&self, _path: &Path) -> Option<SystemTime> {
        None
    }
    /// A file's size in bytes, following a link to what it names; `None`
    /// when it cannot be read, as on a host with no files.
    fn file_size(&self, _path: &Path) -> Option<u64> {
        None
    }
    /// Entries of a directory; empty when it cannot be listed.
    fn read_dir(&self, path: &Path) -> Vec<PathBuf>;
    /// Memory and processes from the Windows APIs; `None` on other systems,
    /// where the same readings come from commands and files.
    fn windows(&self) -> Option<WindowsReading> {
        None
    }
    fn apple_gpu_times(&self) -> Option<std::collections::HashMap<u32, u64>> {
        None
    }
    fn apple_gpu(&self) -> Option<AppleGpu> {
        None
    }
    fn apple_system_power_mw(&self) -> Option<u64> {
        None
    }
    fn apple_ane_active(&self) -> Option<bool> {
        None
    }
    fn apple_temperatures(&self) -> AppleTemperatures {
        AppleTemperatures::default()
    }
    /// The Apple chip's GPU energy and performance-state counters, from
    /// IOReport; `None` off Apple silicon or where they cannot be read.
    fn apple_soc(&self) -> Option<crate::ioreport::Snapshot> {
        None
    }
    /// What the OS charges process `pid` for, in bytes, where this user may
    /// read it exactly; `None` elsewhere, and for another user's process.
    fn footprint(&self, _pid: u32) -> Option<u64> {
        None
    }

    fn command_u64(&self, program: &str, args: &[&str]) -> Option<u64> {
        self.command(program, args)?.trim().parse().ok()
    }
}

/// One Windows sample. Windows has no `ps` or `/proc`, so the host returns
/// structured values and the collectors stay free of platform APIs.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct WindowsReading {
    pub total: u64,
    pub available: u64,
    /// Commit charge above physical memory, which the page file backs.
    pub swap_total: u64,
    pub swap_used: u64,
    pub processes: Vec<crate::processes::ProcessRow>,
    pub starts: std::collections::HashMap<u32, u64>,
}

/// The production host for this build target.
pub(crate) fn system() -> Box<dyn Host> {
    #[cfg(windows)]
    {
        Box::new(windows::WindowsSystem::default())
    }
    #[cfg(not(windows))]
    {
        Box::new(System)
    }
}

pub(crate) struct System;

impl Host for System {
    fn clock(&self) -> Option<(String, Option<i32>)> {
        Some(local_clock())
    }

    fn command(&self, program: &str, args: &[&str]) -> Option<String> {
        command_text(program, args)
    }

    fn read_file(&self, path: &Path) -> Option<String> {
        fs::read_to_string(path).ok()
    }

    fn read_prefix(&self, path: &Path, max_bytes: u64) -> Option<Vec<u8>> {
        // A pipe or device would block or never end; only files are read.
        if !fs::metadata(path).ok()?.is_file() {
            return None;
        }
        let mut bytes = Vec::new();
        let mut reader = fs::File::open(path).ok()?.take(max_bytes);
        reader.read_to_end(&mut bytes).ok()?;
        Some(bytes)
    }

    fn modified(&self, path: &Path) -> Option<SystemTime> {
        fs::metadata(path).ok()?.modified().ok()
    }

    fn file_size(&self, path: &Path) -> Option<u64> {
        fs::metadata(path).ok().map(|file| file.len())
    }

    fn read_dir(&self, path: &Path) -> Vec<PathBuf> {
        fs::read_dir(path)
            .map(|entries| entries.flatten().map(|entry| entry.path()).collect())
            .unwrap_or_default()
    }

    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    fn apple_gpu_times(&self) -> Option<std::collections::HashMap<u32, u64>> {
        crate::ioreport::gpu_times()
    }

    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    fn apple_gpu(&self) -> Option<AppleGpu> {
        crate::ioreport::gpu_stats()
    }

    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    fn apple_system_power_mw(&self) -> Option<u64> {
        crate::ioreport::system_power_mw()
    }

    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    fn apple_ane_active(&self) -> Option<bool> {
        crate::ioreport::ane_active()
    }

    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    fn apple_temperatures(&self) -> AppleTemperatures {
        crate::ioreport::temperatures()
    }

    #[cfg(target_os = "macos")]
    fn apple_soc(&self) -> Option<crate::ioreport::Snapshot> {
        crate::ioreport::snapshot()
    }

    fn footprint(&self, pid: u32) -> Option<u64> {
        crate::process_memory::read(pid).map(|reading| reading.footprint)
    }
}

#[cfg(windows)]
mod windows {
    use super::*;
    use crate::processes::ProcessRow;
    use std::sync::Mutex;
    use sysinfo::{MemoryRefreshKind, ProcessRefreshKind, ProcessesToUpdate, UpdateKind};

    /// Keeps one `sysinfo::System` so CPU use is measured between samples.
    #[derive(Default)]
    pub(crate) struct WindowsSystem(Mutex<sysinfo::System>);

    impl Host for WindowsSystem {
        fn clock(&self) -> Option<(String, Option<i32>)> {
            Some(local_clock())
        }

        fn command(&self, program: &str, args: &[&str]) -> Option<String> {
            command_text(program, args)
        }

        fn read_file(&self, path: &Path) -> Option<String> {
            System.read_file(path)
        }

        fn read_prefix(&self, path: &Path, max_bytes: u64) -> Option<Vec<u8>> {
            System.read_prefix(path, max_bytes)
        }

        fn modified(&self, path: &Path) -> Option<SystemTime> {
            System.modified(path)
        }

        fn file_size(&self, path: &Path) -> Option<u64> {
            System.file_size(path)
        }

        fn read_dir(&self, path: &Path) -> Vec<PathBuf> {
            System.read_dir(path)
        }

        fn windows(&self) -> Option<WindowsReading> {
            let mut system = self.0.lock().ok()?;
            system.refresh_memory_specifics(MemoryRefreshKind::nothing().with_ram().with_swap());
            system.refresh_processes_specifics(
                ProcessesToUpdate::All,
                true,
                ProcessRefreshKind::nothing()
                    .with_memory()
                    .with_cpu()
                    .with_exe(UpdateKind::OnlyIfNotSet)
                    .with_cmd(UpdateKind::OnlyIfNotSet),
            );
            let total = system.total_memory();
            let mut starts = std::collections::HashMap::new();
            let processes = system
                .processes()
                .iter()
                .map(|(pid, process)| {
                    let started = process.start_time();
                    if started > 0 {
                        starts.insert(pid.as_u32(), started);
                    }
                    let name = process.name().to_string_lossy().into_owned();
                    let command = process
                        .cmd()
                        .iter()
                        .map(|part| part.to_string_lossy())
                        .collect::<Vec<_>>()
                        .join(" ");
                    ProcessRow {
                        pid: pid.as_u32(),
                        rss: process.memory(),
                        cpu: f64::from(process.cpu_usage()),
                        memory_percent: (total > 0)
                            .then(|| process.memory() as f64 * 100.0 / total as f64),
                        state: "?".into(),
                        pageins: None,
                        command: if command.is_empty() {
                            process
                                .exe()
                                .map(|path| path.display().to_string())
                                .unwrap_or_else(|| name.clone())
                        } else {
                            command
                        },
                        name,
                    }
                })
                .collect();
            Some(WindowsReading {
                total,
                available: system.available_memory(),
                swap_total: system.total_swap(),
                swap_used: system.used_swap(),
                starts,
                processes,
            })
        }
    }
}

/// Which collector family samples the host. Chosen once from the build target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Platform {
    MacOs,
    Linux,
    Windows,
}

impl Platform {
    pub(crate) fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::MacOs
        } else if cfg!(windows) {
            Self::Windows
        } else {
            Self::Linux
        }
    }
}

/// The platform this build samples.
impl Default for Platform {
    fn default() -> Self {
        Self::current()
    }
}

#[cfg(test)]
#[path = "tests/host.rs"]
mod tests;
