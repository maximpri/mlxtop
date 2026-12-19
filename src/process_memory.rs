// SPDX-License-Identifier: MIT
//! OS accounting for one process, independent of provider/allocator telemetry.
use crate::domain::Sample;
use crate::formatting::{bytes, signed_rate};
use crate::history::signed_rate_bytes;
use std::time::Instant;

#[derive(Clone)]
pub(super) struct Reading {
    pub pid: u32,
    pub started: u64,
    pub resident: u64,
    pub footprint: u64,
    pub peak: u64,
    /// Bytes the process has read from and written to storage since it
    /// started, through the file system (not paging or memory maps).
    /// `None` when the OS refused `/proc/<pid>/io` so unreadable counters never
    /// masquerade as `0 B/s`.
    pub disk_read: Option<u64>,
    pub disk_written: Option<u64>,
    pub at: Instant,
}

#[cfg(target_os = "macos")]
pub(super) fn read(pid: u32) -> Option<Reading> {
    use libproc::pid_rusage::{pidrusage, RUsageInfoV4};
    let pid_i32 = i32::try_from(pid).ok().filter(|pid| *pid > 0)?;
    let usage = pidrusage::<RUsageInfoV4>(pid_i32).ok()?;
    Some(Reading {
        pid,
        started: usage.ri_proc_start_abstime,
        resident: usage.ri_resident_size,
        footprint: usage.ri_phys_footprint,
        peak: usage.ri_lifetime_max_phys_footprint,
        disk_read: Some(usage.ri_diskio_bytesread),
        disk_written: Some(usage.ri_diskio_byteswritten),
        at: Instant::now(),
    })
}

#[cfg(not(target_os = "macos"))]
pub(super) fn read(pid: u32) -> Option<Reading> {
    #[cfg(target_os = "linux")]
    {
        return read_linux(&crate::host::System, pid);
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = pid;
        None
    }
}

/// Platform-aware process accounting through `host` (Linux reads `/proc` via
/// `host.read_file`, making it fixture-testable on any OS).
pub(super) fn read_for(
    platform: crate::host::Platform,
    host: &dyn crate::host::Host,
    pid: u32,
) -> Option<Reading> {
    if pid == 0 {
        return None;
    }
    match platform {
        crate::host::Platform::Linux => read_linux(host, pid),
        _ => read(pid),
    }
}

/// Parse Linux `/proc/<pid>/io`, `/proc/<pid>/status`, and `/proc/<pid>/stat`
/// for process footprint, peak RSS (`VmHWM`), and storage I/O bytes — unlocking
/// `runtime_process_disk_{read,write}` and `weights_from_disk` on Linux.
pub(super) fn read_linux(host: &dyn crate::host::Host, pid: u32) -> Option<Reading> {
    if pid == 0 {
        return None;
    }
    let dir = format!("/proc/{pid}");
    let status = host.read_file(std::path::Path::new(&format!("{dir}/status")))?;
    let io = host.read_file(std::path::Path::new(&format!("{dir}/io")));
    let stat = host.read_file(std::path::Path::new(&format!("{dir}/stat")));
    parse_linux_proc(pid, &status, io.as_deref(), stat.as_deref(), Instant::now())
}

pub(super) fn parse_linux_proc(
    pid: u32,
    status: &str,
    io: Option<&str>,
    stat: Option<&str>,
    at: Instant,
) -> Option<Reading> {
    let kb_field = |key: &str| -> Option<u64> {
        status
            .lines()
            .find_map(|line| line.strip_prefix(key))
            .and_then(|rest| rest.split_whitespace().next())
            .and_then(|n| n.parse::<u64>().ok())
            .map(|kb| kb.saturating_mul(1024))
    };
    let resident = kb_field("VmRSS:")?;
    let peak = kb_field("VmHWM:").unwrap_or(resident);
    let anon = kb_field("RssAnon:").unwrap_or(resident);
    let swap = kb_field("VmSwap:").unwrap_or(0);
    let footprint = anon.saturating_add(swap).max(resident);
    let io_field = |key: &str| -> Option<u64> {
        io?.lines()
            .find_map(|line| line.strip_prefix(key))
            .and_then(|rest| rest.trim().parse::<u64>().ok())
    };
    let started = stat
        .and_then(|text| text.rsplit_once(')'))
        .and_then(|(_, after)| after.split_whitespace().nth(19))
        .and_then(|n| n.parse::<u64>().ok())
        .unwrap_or(0);
    Some(Reading {
        pid,
        started,
        resident,
        footprint,
        peak,
        disk_read: io_field("read_bytes:"),
        disk_written: io_field("write_bytes:"),
        at,
    })
}

pub(super) fn growth(current: &Reading, previous: Option<&Reading>) -> Option<i64> {
    let previous = previous?;
    if current.pid != previous.pid || current.started != previous.started {
        return None;
    }
    let elapsed = current.at.checked_duration_since(previous.at)?;
    if elapsed.is_zero() {
        return None;
    }
    Some(signed_rate_bytes(
        current.footprint,
        previous.footprint,
        elapsed,
    ))
}

/// Storage read and write rates in bytes per second since the previous
/// reading of the same process.
pub(super) fn disk_rates(current: &Reading, previous: Option<&Reading>) -> Option<(u64, u64)> {
    let previous = previous?;
    if current.pid != previous.pid || current.started != previous.started {
        return None;
    }
    let elapsed = current
        .at
        .checked_duration_since(previous.at)?
        .as_secs_f64();
    if elapsed <= 0.0 {
        return None;
    }
    let rate = |now: u64, then: u64| (now.saturating_sub(then) as f64 / elapsed).round() as u64;
    Some((
        rate(current.disk_read?, previous.disk_read?),
        rate(current.disk_written?, previous.disk_written?),
    ))
}

/// The footprint's lifetime peak and, unless the footprint is `charted`
/// beside it, its growth: a chart shows the growth as a shape.
pub(super) fn detail(sample: &Sample, charted: bool) -> String {
    sample
        .process_memory
        .as_ref()
        .map(|reading| {
            let peak = format!("peak {}", bytes(reading.peak));
            if charted {
                return peak;
            }
            format!(
                "{peak} · growth {}",
                sample
                    .process_memory_growth
                    .map(signed_rate)
                    .unwrap_or_else(|| "—".into())
            )
        })
        .unwrap_or_default()
}

#[cfg(test)]
#[path = "tests/process_memory.rs"]
mod tests;
