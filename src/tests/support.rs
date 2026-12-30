#![allow(unused_imports)]
pub(crate) use crate::analysis::*;
pub(crate) use crate::app::*;
pub(crate) use crate::chart_navigation::Chart;
pub(crate) use crate::chart_render::*;
pub(crate) use crate::cli::*;
pub(crate) use crate::collector::*;
pub(crate) use crate::completion_log::*;
pub(crate) use crate::config::*;
pub(crate) use crate::domain::*;
pub(crate) use crate::formatting::*;
pub(crate) use crate::history::*;
pub(crate) use crate::host::*;
pub(crate) use crate::host::{Host, Platform};
pub(crate) use crate::http_client::*;
pub(crate) use crate::json::*;
pub(crate) use crate::logging::*;
pub(crate) use crate::omlx::*;
pub(crate) use crate::parsing::*;
pub(crate) use crate::platform::*;
pub(crate) use crate::processes::*;
pub(crate) use crate::prometheus::Metrics;
pub(crate) use crate::report::*;
pub(crate) use crate::sampler::*;
pub(crate) use crate::terminal::*;
pub(crate) use crate::theme::*;

pub(crate) fn metric_sum(text: &str, name: &str) -> Option<f64> {
    Metrics::parse(text).sum(name)
}

pub(crate) trait UsualTestExt {
    fn level(&self) -> Option<f64>;
    fn spread(&self) -> f64;
}

impl UsualTestExt for crate::anomaly::Usual {
    fn level(&self) -> Option<f64> {
        self.range(0.0, 0.0).map(|(level, _)| level)
    }

    fn spread(&self) -> f64 {
        self.range(0.0, 0.0)
            .map_or(0.0, |(_, margin)| margin / crate::anomaly::DEVIATIONS)
    }
}
pub(crate) use crate::{
    analysis, app, chart_navigation, chart_render, chart_scale, cli, collector, completion_log,
    config, diagnosis, domain, formatting, gpu, gpu_dashboard, history, host,
    http_client as transport, json, logging, model_dashboard, omlx, operator_charts,
    operator_history, parsing, platform, process_memory, processes, providers, report,
    request_dashboard, request_history, sampler, swap_usage, terminal, theme, ui,
};
pub(crate) use crossterm::event;
pub(crate) use crossterm::event::DisableMouseCapture;
pub(crate) use crossterm::event::EnableMouseCapture;
pub(crate) use crossterm::event::Event;
pub(crate) use crossterm::event::KeyCode;
pub(crate) use crossterm::event::KeyEvent;
pub(crate) use crossterm::event::KeyEventKind;
pub(crate) use crossterm::event::KeyModifiers;
pub(crate) use crossterm::event::MouseButton;
pub(crate) use crossterm::event::MouseEvent;
pub(crate) use crossterm::event::MouseEventKind;
pub(crate) use crossterm::execute;
pub(crate) use crossterm::terminal::disable_raw_mode;
pub(crate) use crossterm::terminal::enable_raw_mode;
pub(crate) use crossterm::terminal::EnterAlternateScreen;
pub(crate) use crossterm::terminal::LeaveAlternateScreen;
pub(crate) use ratatui::backend::Backend;
pub(crate) use ratatui::backend::CrosstermBackend;
pub(crate) use ratatui::layout::Alignment;
pub(crate) use ratatui::layout::Constraint;
pub(crate) use ratatui::layout::Direction;
pub(crate) use ratatui::layout::Layout;
pub(crate) use ratatui::layout::Rect;
pub(crate) use ratatui::style::Color;
pub(crate) use ratatui::style::Modifier;
pub(crate) use ratatui::style::Style;
pub(crate) use ratatui::text::Line;
pub(crate) use ratatui::text::Span;
pub(crate) use ratatui::text::Text;
pub(crate) use ratatui::widgets::Block;
pub(crate) use ratatui::widgets::Borders;
pub(crate) use ratatui::widgets::Cell;
pub(crate) use ratatui::widgets::Clear;
pub(crate) use ratatui::widgets::Gauge;
pub(crate) use ratatui::widgets::Paragraph;
pub(crate) use ratatui::widgets::Row;
pub(crate) use ratatui::widgets::Scrollbar;
pub(crate) use ratatui::widgets::ScrollbarOrientation;
pub(crate) use ratatui::widgets::ScrollbarState;
pub(crate) use ratatui::widgets::Table;
pub(crate) use ratatui::widgets::TableState;
pub(crate) use ratatui::widgets::Tabs;
pub(crate) use ratatui::widgets::Wrap;
pub(crate) use ratatui::Frame;
pub(crate) use ratatui::Terminal;
pub(crate) use serde::Deserialize;
pub(crate) use serde_json::json;
pub(crate) use serde_json::Value;
pub(crate) use std::any::Any;
pub(crate) use std::backtrace::Backtrace;
pub(crate) use std::collections::VecDeque;
pub(crate) use std::env;
pub(crate) use std::fs;
pub(crate) use std::fs::File;
pub(crate) use std::fs::OpenOptions;
pub(crate) use std::io;
pub(crate) use std::io::stdout;
pub(crate) use std::io::IsTerminal;
pub(crate) use std::io::Read;
pub(crate) use std::io::Seek;
pub(crate) use std::io::SeekFrom;
pub(crate) use std::io::Write;
pub(crate) use std::net::TcpStream;
pub(crate) use std::net::ToSocketAddrs;
pub(crate) use std::panic;
pub(crate) use std::panic::AssertUnwindSafe;
pub(crate) use std::path::Path;
pub(crate) use std::path::PathBuf;
pub(crate) use std::process::Command;
pub(crate) use std::process::Stdio;
pub(crate) use std::sync::mpsc;
pub(crate) use std::sync::mpsc::Receiver;
pub(crate) use std::sync::mpsc::Sender;
pub(crate) use std::sync::mpsc::TryRecvError;
pub(crate) use std::sync::Mutex;
pub(crate) use std::sync::OnceLock;
pub(crate) use std::thread;
pub(crate) use std::time::Duration;
pub(crate) use std::time::Instant;
pub(crate) use std::time::SystemTime;
// SPDX-License-Identifier: MIT
// Shared fixtures for tests: a scripted [`Host`], a scripted HTTP server and
// scratch directories. Nothing here is compiled outside `cargo test`.

use std::collections::HashMap;
use std::net::TcpListener;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

/// Commands and files served from memory. A key with several queued outputs
/// returns them in order and then keeps returning the last one, so a test can
/// script counters that advance between samples.
#[derive(Clone, Default)]
pub(crate) struct FakeHost {
    pub(crate) temperatures: crate::host::AppleTemperatures,
    pub(crate) gpu_stats: Option<crate::host::AppleGpu>,
    pub(crate) gpu_times: Option<HashMap<u32, u64>>,
    pub(crate) power_mw: Option<u64>,
    pub(crate) ane_active: Option<bool>,
    state: Arc<Mutex<FakeState>>,
}

#[derive(Default)]
struct FakeState {
    commands: HashMap<String, VecDeque<String>>,
    files: HashMap<PathBuf, VecDeque<String>>,
    /// Binary files (a safetensors header), served by `read_prefix`.
    blobs: HashMap<PathBuf, Vec<u8>>,
    /// When files last changed; a file without one reads as the epoch.
    modified: HashMap<PathBuf, SystemTime>,
    dirs: HashMap<PathBuf, Vec<PathBuf>>,
    calls: Vec<String>,
    panic_on: Option<String>,
    windows: VecDeque<crate::host::WindowsReading>,
    /// Apple chip counters, one a poll; the last repeats.
    soc: VecDeque<crate::ioreport::Snapshot>,
    /// Footprints the OS gives exactly, by pid.
    footprints: HashMap<u32, u64>,
    /// File sizes, by path.
    sizes: HashMap<PathBuf, u64>,
}

fn next(queue: &mut VecDeque<String>) -> Option<String> {
    if queue.len() > 1 {
        queue.pop_front()
    } else {
        queue.front().cloned()
    }
}

pub(crate) fn command_key(program: &str, args: &[&str]) -> String {
    std::iter::once(program)
        .chain(args.iter().copied())
        .collect::<Vec<_>>()
        .join(" ")
}

impl FakeHost {
    pub(crate) fn command(self, key: &str, output: &str) -> Self {
        self.state
            .lock()
            .unwrap()
            .commands
            .entry(key.into())
            .or_default()
            .push_back(output.into());
        self
    }

    pub(crate) fn file(self, path: &str, text: &str) -> Self {
        self.state
            .lock()
            .unwrap()
            .files
            .entry(PathBuf::from(path))
            .or_default()
            .push_back(text.into());
        self
    }

    /// A file's size, as `file_size` gives it.
    pub(crate) fn size(self, path: &str, bytes: u64) -> Self {
        self.state
            .lock()
            .unwrap()
            .sizes
            .insert(PathBuf::from(path), bytes);
        self
    }

    pub(crate) fn dir(self, path: &str, entries: &[&str]) -> Self {
        self.state.lock().unwrap().dirs.insert(
            PathBuf::from(path),
            entries.iter().map(PathBuf::from).collect(),
        );
        self
    }

    /// A binary file, served by `read_prefix`.
    pub(crate) fn blob(self, path: &str, data: &[u8]) -> Self {
        self.state
            .lock()
            .unwrap()
            .blobs
            .insert(PathBuf::from(path), data.to_vec());
        self
    }

    /// Say a file changed at `at`; a clone the code under test holds sees it.
    pub(crate) fn modified_at(&self, path: &str, at: SystemTime) {
        self.state
            .lock()
            .unwrap()
            .modified
            .insert(PathBuf::from(path), at);
    }

    /// Queue a Windows API reading; the last one repeats like commands do.
    pub(crate) fn windows(self, reading: crate::host::WindowsReading) -> Self {
        self.state.lock().unwrap().windows.push_back(reading);
        self
    }

    /// Queue the Apple chip's counters for a poll.
    pub(crate) fn soc(self, snapshot: crate::ioreport::Snapshot) -> Self {
        self.state.lock().unwrap().soc.push_back(snapshot);
        self
    }

    /// Say what the OS charges process `pid` for, exactly.
    pub(crate) fn footprint(self, pid: u32, bytes: u64) -> Self {
        self.state.lock().unwrap().footprints.insert(pid, bytes);
        self
    }

    /// Panic when this command runs, to exercise the sampler's isolation.
    pub(crate) fn panic_on(self, key: &str) -> Self {
        self.state.lock().unwrap().panic_on = Some(key.into());
        self
    }

    pub(crate) fn calls(&self) -> Vec<String> {
        self.state.lock().unwrap().calls.clone()
    }
}

impl Host for FakeHost {
    fn command(&self, program: &str, args: &[&str]) -> Option<String> {
        let key = command_key(program, args);
        let mut state = self.state.lock().unwrap();
        state.calls.push(key.clone());
        if state.panic_on.as_deref() == Some(key.as_str()) {
            drop(state);
            panic!("scripted host failure");
        }
        state.commands.get_mut(&key).and_then(next)
    }

    fn read_file(&self, path: &Path) -> Option<String> {
        let mut state = self.state.lock().unwrap();
        state.calls.push(format!("read {}", path.display()));
        state.files.get_mut(path).and_then(next)
    }

    fn read_prefix(&self, path: &Path, max_bytes: u64) -> Option<Vec<u8>> {
        let mut state = self.state.lock().unwrap();
        state
            .calls
            .push(format!("prefix {} {max_bytes}", path.display()));
        let bytes = match state.blobs.get(path) {
            Some(bytes) => bytes.clone(),
            None => state.files.get_mut(path).and_then(next)?.into_bytes(),
        };
        Some(bytes.into_iter().take(max_bytes as usize).collect())
    }

    fn modified(&self, path: &Path) -> Option<SystemTime> {
        let state = self.state.lock().unwrap();
        state.modified.get(path).copied().or_else(|| {
            (state.blobs.contains_key(path) || state.files.contains_key(path))
                .then_some(SystemTime::UNIX_EPOCH)
        })
    }

    fn read_dir(&self, path: &Path) -> Vec<PathBuf> {
        let state = self.state.lock().unwrap();
        state.dirs.get(path).cloned().unwrap_or_default()
    }

    fn file_size(&self, path: &Path) -> Option<u64> {
        self.state.lock().unwrap().sizes.get(path).copied()
    }

    fn windows(&self) -> Option<crate::host::WindowsReading> {
        let mut state = self.state.lock().unwrap();
        state.calls.push("windows".into());
        let queue = &mut state.windows;
        if queue.len() > 1 {
            queue.pop_front()
        } else {
            queue.front().cloned()
        }
    }

    fn apple_gpu(&self) -> Option<crate::host::AppleGpu> {
        self.gpu_stats
    }

    fn apple_gpu_times(&self) -> Option<HashMap<u32, u64>> {
        self.gpu_times.clone()
    }

    fn apple_system_power_mw(&self) -> Option<u64> {
        self.power_mw
    }

    fn apple_ane_active(&self) -> Option<bool> {
        self.ane_active
    }

    fn apple_temperatures(&self) -> crate::host::AppleTemperatures {
        self.temperatures
    }

    fn apple_soc(&self) -> Option<crate::ioreport::Snapshot> {
        let mut state = self.state.lock().unwrap();
        let queue = &mut state.soc;
        if queue.len() > 1 {
            queue.pop_front()
        } else {
            queue.front().cloned()
        }
    }

    fn footprint(&self, pid: u32) -> Option<u64> {
        self.state.lock().unwrap().footprints.get(&pid).copied()
    }
}

/// A unique, empty scratch directory removed when dropped.
pub(crate) struct TempDir(pub(crate) PathBuf);

impl TempDir {
    pub(crate) fn new(label: &str) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = env::temp_dir().join(format!(
            "mlxtop-test-{}-{}-{label}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    pub(crate) fn write(&self, relative: &str, text: &str) -> PathBuf {
        let path = self.0.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// One scripted exchange: the expected request line prefix and the reply.
pub(crate) struct Exchange {
    pub(crate) request: &'static str,
    pub(crate) status: u16,
    pub(crate) headers: &'static str,
    pub(crate) body: String,
}

pub(crate) fn reply(request: &'static str, status: u16, body: &str) -> Exchange {
    Exchange {
        request,
        status,
        headers: "",
        body: body.into(),
    }
}

/// Serve `script` in order on a loopback port and return every raw request.
pub(crate) fn serve(script: Vec<Exchange>) -> (u16, thread::JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let handle = thread::spawn(move || {
        let mut requests = Vec::new();
        for exchange in script {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut raw = Vec::new();
            let mut chunk = [0; 8192];
            loop {
                let n = stream.read(&mut chunk).unwrap_or(0);
                if n == 0 {
                    break;
                }
                raw.extend_from_slice(&chunk[..n]);
                if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&raw[..pos]).to_ascii_lowercase();
                    let content_len = head
                        .lines()
                        .filter_map(|line| line.split_once(':'))
                        .find(|(k, _)| k.trim() == "content-length")
                        .and_then(|(_, v)| v.trim().parse::<usize>().ok())
                        .unwrap_or(0);
                    if raw.len() >= pos + 4 + content_len {
                        break;
                    }
                }
            }
            let request = String::from_utf8_lossy(&raw).into_owned();
            assert!(
                request.starts_with(exchange.request),
                "expected {:?}, got {request:?}",
                exchange.request
            );
            requests.push(request);
            write!(
                stream,
                "HTTP/1.1 {} Test\r\nContent-Length: {}\r\n{}Connection: close\r\n\r\n{}",
                exchange.status,
                exchange.body.len(),
                exchange.headers,
                exchange.body
            )
            .unwrap();
        }
        requests
    });
    (port, handle)
}

pub(crate) const MACOS_VM_STAT_1: &str =
    "Mach Virtual Memory Statistics: (page size of 16384 bytes)\n\
Pages free:                               10000.\n\
Pages speculative:                         2000.\n\
Pages wired down:                         50000.\n\
Pages occupied by compressor:             10000.\n\
Pages stored in compressor:               40000.\n\
Anonymous pages:                         300000.\n\
File-backed pages:                       100000.\n\
Pages reactivated:                          100.\n\
Compressions:                              1000.\n\
Decompressions:                             500.\n\
Swapins:                                      0.\n\
Swapouts:                                     0.\n";

pub(crate) const MACOS_VM_STAT_2: &str =
    "Mach Virtual Memory Statistics: (page size of 16384 bytes)\n\
Pages free:                                9000.\n\
Pages speculative:                         2000.\n\
Pages wired down:                         50000.\n\
Pages occupied by compressor:             10000.\n\
Pages stored in compressor:               40000.\n\
Anonymous pages:                         300000.\n\
File-backed pages:                       100000.\n\
Pages reactivated:                          200.\n\
Compressions:                              5000.\n\
Decompressions:                             900.\n\
Swapins:                                   2000.\n\
Swapouts:                                  4000.\n";

pub(crate) const IOREG_GPU: &str = r#"+-o AGXAcceleratorG14X  <class AGXAcceleratorG14X>
    "model" = "Apple M3 Max"
    "gpu-core-count" = 40
    "PerformanceStatistics" = {"In use system memory"=2147483648,"Alloc system memory"=4294967296,"Device Utilization %"=93,"Renderer Utilization %"=91,"Tiler Utilization %"=12}
"#;

pub(crate) const MACOS_PS: &str = "\
  101 15728640 85.5 40.0 R 120 /opt/omlx/bin/omlx-server --port 8080\n\
  202 204800 1.0 0.5 S 3 /Applications/Safari.app/Contents/MacOS/Safari\n";

/// What an Apple Silicon Mac (an M4 and an M4 Max, macOS 27.0.1) printed:
/// the thermal pressure level, and a `pmset` that reports no CPU limit.
pub(crate) const NOTIFYUTIL_THERMAL: &str = "com.apple.system.thermalpressurelevel 0\n";
pub(crate) const PMSET_APPLE_SILICON: &str = "\
Note: No thermal warning level has been recorded\n\
Note: No performance warning level has been recorded\n\
Note: No CPU power status has been recorded\n";

/// A macOS host with a healthy oMLX process and paging counters that move
/// between the first and second sample.
pub(crate) fn macos_host() -> FakeHost {
    FakeHost::default()
        .command("/usr/sbin/sysctl -n hw.memsize", "38654705664\n")
        .command("/usr/sbin/sysctl -n hw.machine", "arm64\n")
        .command("/usr/sbin/sysctl -n iogpu.wired_limit_mb", "28000\n")
        .command("/usr/sbin/sysctl -n hw.pagesize", "16384\n")
        .command("/usr/sbin/ioreg -r -d 1 -w 0 -c IOAccelerator", IOREG_GPU)
        .command(
            "/usr/sbin/sysctl -n kern.memorystatus_vm_pressure_level",
            "1\n",
        )
        .command(
            "/usr/sbin/sysctl -n kern.memorystatus_vm_pressure_level",
            "2\n",
        )
        .command(
            "/usr/bin/memory_pressure -Q",
            "The system has 38654705664 (2359296 pages with a page size of 16384).\n\
             System-wide memory free percentage: 63%\n",
        )
        // One vm_stat per poll serves both memory and paging rates.
        .command("/usr/bin/vm_stat", MACOS_VM_STAT_1)
        .command("/usr/bin/vm_stat", MACOS_VM_STAT_2)
        .command(
            "/usr/sbin/sysctl -n vm.swapusage",
            "total = 2048.00M  used = 512.00M  free = 1536.00M  (encrypted)\n",
        )
        .command(
            "/usr/bin/notifyutil -g com.apple.system.thermalpressurelevel",
            NOTIFYUTIL_THERMAL,
        )
        .command("/usr/bin/pmset -g therm", PMSET_APPLE_SILICON)
        .command(
            "/bin/ps -axo pid=,rss=,%cpu=,%mem=,state=,pagein=,args=",
            MACOS_PS,
        )
        .command("/bin/date +%H:%M:%S %z", "12:00:01 -0500\n")
        .command("/bin/date +%H:%M:%S %z", "12:00:02\n")
}

pub(crate) const LINUX_MEMINFO: &str = "MemTotal:       16000000 kB\n\
MemFree:         2000000 kB\n\
MemAvailable:    4000000 kB\n\
Buffers:          100000 kB\n\
Cached:          3000000 kB\n\
Active(anon):    6000000 kB\n\
Inactive(anon):  1000000 kB\n\
Active(file):    1500000 kB\n\
Inactive(file):  1000000 kB\n\
SwapTotal:       4000000 kB\n\
SwapFree:        3000000 kB\n";

/// A Linux host with one NVIDIA card, an Ollama server and swap traffic
/// between the first and second sample.
pub(crate) fn linux_host() -> FakeHost {
    FakeHost::default()
        .file("/proc/meminfo", LINUX_MEMINFO)
        .command("getconf PAGESIZE", "4096\n")
        .command("uname -m", "x86_64\n")
        .file("/proc/vmstat", "pswpin 100\npswpout 200\n")
        .file("/proc/vmstat", "pswpin 1100\npswpout 2200\n")
        .file(
            "/proc/pressure/memory",
            "some avg10=0.00 avg60=0.00 avg300=0.00 total=1\n\
             full avg10=0.50 avg60=0.00 avg300=0.00 total=1\n",
        )
        .command(
            "nvidia-smi --query-gpu=index,uuid,name,utilization.gpu,memory.used,memory.total,temperature.gpu --format=csv,noheader,nounits",
            "0, GPU-aaaa, NVIDIA RTX 4090, 64, 12000, 24564, 61\n",
        )
        .dir(
            "/sys/class/thermal",
            &["/sys/class/thermal/thermal_zone0", "/sys/class/thermal/cooling_device0"],
        )
        .file("/sys/class/thermal/thermal_zone0/temp", "72000\n")
        .command(
            "ps -axo pid=,rss=,%cpu=,%mem=,stat=,maj_flt=,comm=,args=",
            "  77 8388608 150.0 50.0 Sl 9 ollama /usr/local/bin/ollama serve\n",
        )
        .command("/bin/date +%H:%M:%S %z", "08:00:00\n")
        .command("/bin/date +%H:%M:%S %z", "08:00:01\n")
}

pub(crate) fn windows_row(pid: u32, gib: u64, name: &str, command: &str) -> ProcessRow {
    ProcessRow {
        pid,
        rss: gib * 1024 * MIB,
        cpu: 12.5,
        memory_percent: Some(gib as f64 * 100.0 / 32.0),
        state: "?".into(),
        pageins: None,
        name: name.into(),
        command: command.into(),
    }
}

/// A Windows workstation: 32 GiB RAM with 8 available, Ollama serving.
pub(crate) fn windows_host() -> FakeHost {
    FakeHost::default()
        .windows(crate::host::WindowsReading {
            total: 32 * 1024 * MIB,
            available: 8 * 1024 * MIB,
            swap_total: 16 * 1024 * MIB,
            swap_used: 2 * 1024 * MIB,
            starts: [(4012, 123)].into(),
            processes: vec![
                windows_row(
                    4012,
                    9,
                    "ollama.exe",
                    r"C:\Users\me\AppData\Local\Programs\Ollama\ollama.exe serve",
                ),
                windows_row(5120, 3, "chrome.exe", r"C:\Program Files\Google\Chrome\chrome.exe"),
                windows_row(77, 1, "mlxtop.exe", "mlxtop.exe"),
            ],
        })
        .command(
            "nvidia-smi --query-gpu=index,uuid,name,utilization.gpu,memory.used,memory.total,temperature.gpu --format=csv,noheader,nounits",
            "0, GPU-win0, NVIDIA GeForce RTX 4080, 91, 15900, 16376, 83\n",
        )
        .command(
            "nvidia-smi --query-gpu=uuid,clocks_throttle_reasons.active --format=csv,noheader",
            "GPU-win0, 0x0000000000000020\n",
        )
}

/// A config that points the oMLX client at a port nothing listens on.
pub(crate) fn offline_config() -> Config {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    Config {
        omx: Some(OmxConfig {
            host: Some("127.0.0.1".into()),
            port: Some(port),
        }),
        // A test that starts the real sampler must not keep usual speeds
        // in the user's own state folder.
        baselines: Some(false),
        ..Config::default()
    }
}

pub(crate) fn empty_view() -> CollectorView {
    CollectorView {
        platform: Platform::MacOs,
        ..CollectorView::default()
    }
}

/// Where `owner_models` puts the owner's model and its draft: where oMLX
/// served them on his Mac, on drive `C:` on Windows (see `on_this_host`).
pub(crate) const OWNER_MODEL: &str = if cfg!(windows) {
    "C:/omlx/models/Qwen3.8-27B-oQ4e-mtp"
} else {
    "/omlx/models/Qwen3.8-27B-oQ4e-mtp"
};
pub(crate) const OWNER_DRAFT: &str = if cfg!(windows) {
    "C:/omlx/models/Qwen3.8-27B-DFlash2-incoai"
} else {
    "/omlx/models/Qwen3.8-27B-DFlash2-incoai"
};

/// `recorded`, an oMLX answer or file from the owner's Mac or one path in
/// it, with its models under `/omlx/models` where `owner_models` puts
/// them. oMLX serves only on macOS, and mlxtop reads a model's files only
/// at an absolute path: on Windows a path from `/` names no drive, so
/// there the models are on `C:`.
pub(crate) fn on_this_host(recorded: &str) -> String {
    if cfg!(windows) {
        recorded.replace("/omlx/models/", "C:/omlx/models/")
    } else {
        recorded.to_owned()
    }
}

/// The owner's Qwen3.8-27B-oQ4e-mtp and its DFlash2 draft as served on his
/// Mac Studio, as header-only fixtures: each `config.json` and the JSON
/// header of each safetensors shard, no weights. The draft's header is
/// whole. The model's keeps every tensor of layers 0–3 (three
/// linear-attention layers and a full-attention one), the embedding, the
/// output head, the final norm, the MTP head and the vision tower's own
/// tensors and first block; in each shard the other layers are one packed
/// 4-bit placeholder module and the other vision blocks one placeholder
/// tensor, each carrying exactly the bytes and parameters it replaces, so
/// every total is the full model's. Its config keeps the quantization
/// overrides of layers 0–3 only.
pub(crate) fn owner_models(mut host: FakeHost) -> FakeHost {
    let model: [(&str, &[u8]); 5] = [
        (
            "config.json",
            include_bytes!("fixtures/model_facts/Qwen3.8-27B-oQ4e-mtp/config.json"),
        ),
        (
            "model-00001-of-00004.safetensors",
            include_bytes!(
                "fixtures/model_facts/Qwen3.8-27B-oQ4e-mtp/model-00001-of-00004.safetensors"
            ),
        ),
        (
            "model-00002-of-00004.safetensors",
            include_bytes!(
                "fixtures/model_facts/Qwen3.8-27B-oQ4e-mtp/model-00002-of-00004.safetensors"
            ),
        ),
        (
            "model-00003-of-00004.safetensors",
            include_bytes!(
                "fixtures/model_facts/Qwen3.8-27B-oQ4e-mtp/model-00003-of-00004.safetensors"
            ),
        ),
        (
            "model-00004-of-00004.safetensors",
            include_bytes!(
                "fixtures/model_facts/Qwen3.8-27B-oQ4e-mtp/model-00004-of-00004.safetensors"
            ),
        ),
    ];
    let draft: [(&str, &[u8]); 2] = [
        (
            "config.json",
            include_bytes!("fixtures/model_facts/Qwen3.8-27B-DFlash2-incoai/config.json"),
        ),
        (
            "model.safetensors",
            include_bytes!("fixtures/model_facts/Qwen3.8-27B-DFlash2-incoai/model.safetensors"),
        ),
    ];
    for (dir, files) in [(OWNER_MODEL, &model[..]), (OWNER_DRAFT, &draft[..])] {
        let paths: Vec<String> = files
            .iter()
            .map(|(name, _)| format!("{dir}/{name}"))
            .collect();
        for (path, (_, bytes)) in paths.iter().zip(files) {
            host = host.blob(path, bytes);
        }
        let mut entries: Vec<&str> = paths.iter().map(String::as_str).collect();
        // Beside the weights: what mlx-lm does not load.
        let tokenizer = format!("{dir}/tokenizer.json");
        entries.push(&tokenizer);
        host = host.dir(dir, &entries);
    }
    host
}

/// An address one of this machine's interfaces holds that is not loopback:
/// the source the system picks for a route off the machine. A UDP connect
/// sends nothing. `None` on a machine with no such route.
pub(crate) fn held_interface_address() -> Option<std::net::IpAddr> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("192.0.2.1:9").ok()?;
    let ip = socket.local_addr().ok()?.ip();
    (!ip.is_loopback() && !ip.is_unspecified()).then_some(ip)
}

/// The share of prompt tokens the cache held in the interval since the
/// last poll, from the runtime's running totals.
pub(crate) fn cache_interval_efficiency(
    previous: &mut Option<crate::collector::CacheCounters>,
    telemetry: Option<&crate::domain::LlmTelemetry>,
    stale: bool,
) -> Option<f64> {
    crate::collector::cache_interval_tokens(previous, telemetry, stale)
        .map(|(prompt, cached)| cached as f64 / prompt as f64 * 100.0)
}

/// The session summary as lines of words, most useful first: what the
/// exit summary prints (through `App::summary_lines`).
pub(crate) fn run_lines(
    run: &crate::run::Run,
    requests: &crate::request_history::History,
    sample: &Sample,
    saved: Option<f64>,
) -> Vec<String> {
    crate::run::rows(run, requests, sample, saved)
        .into_iter()
        .map(|row| row.text)
        .collect()
}
