// SPDX-License-Identifier: MIT
//! The TCP ports a runtime's processes listen on, from the OS.
//!
//! mlxtop finds a runtime by its process, then asks it over HTTP. Each
//! runtime has a default port (Ollama 11434, Splash 8000, llama.cpp 9931 or
//! 8080, …), but a server started with `--port` listens elsewhere, and a
//! default port may hold something else (a container's forwarded port). The
//! OS knows which ports the runtime's own processes listen on: `lsof` on
//! macOS, `ss` on Linux and `netstat` on Windows. Only ports reachable on loopback count, since that
//! is where mlxtop asks.
//!
//! Reading them costs a command, so it is done when the runtime's processes
//! change and otherwise every `REREAD`.
use crate::host::Host;
use crate::host::Platform;
use std::time::{Duration, Instant};

/// How long a reading of the same processes' ports is kept.
const REREAD: Duration = Duration::from_secs(10);

#[derive(Debug, Default)]
pub(crate) struct Listening {
    pids: Vec<u32>,
    ports: Vec<u16>,
    read_at: Option<Instant>,
}

impl Listening {
    /// The ports processes `pids` listen on, read again when the processes
    /// changed or the last reading is `REREAD` old.
    pub(crate) fn update(
        &mut self,
        host: &dyn Host,
        platform: Platform,
        pids: &[u32],
        now: Instant,
    ) -> &[u16] {
        let mut pids = pids.to_vec();
        pids.sort_unstable();
        pids.dedup();
        let due = pids != self.pids
            || self
                .read_at
                .is_none_or(|at| now.saturating_duration_since(at) >= REREAD);
        if due {
            self.ports = if pids.is_empty() {
                Vec::new()
            } else {
                read(host, platform, &pids)
            };
            self.pids = pids;
            self.read_at = Some(now);
        }
        &self.ports
    }
}

/// The loopback-reachable TCP ports processes `pids` listen on, sorted;
/// empty when the OS did not report a matching listener.
pub(crate) fn read(host: &dyn Host, platform: Platform, pids: &[u32]) -> Vec<u16> {
    let _step = crate::progress::step(|| "finding the runtime's port".to_owned());
    let mut ports = match platform {
        Platform::MacOs => {
            let list = pids
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join(",");
            host.command(
                "/usr/sbin/lsof",
                &["-nP", "-a", "-p", &list, "-iTCP", "-sTCP:LISTEN", "-Fn"],
            )
            .map(|text| parse_lsof(&text))
            .unwrap_or_default()
        }
        Platform::Linux => host
            .command("ss", &["-H", "-ltnp"])
            .map(|text| parse_ss(&text, pids))
            .or_else(|| {
                host.command("netstat", &["-ltnp"])
                    .map(|text| netstat(&text, pids, false))
            })
            .unwrap_or_default(),
        Platform::Windows => host
            .command("netstat.exe", &["-ano"])
            .map(|text| netstat(&text, pids, true))
            .unwrap_or_default(),
    };
    ports.sort_unstable();
    ports.dedup();
    ports
}

/// Windows localizes the state name. A TCP listener has a wildcard
/// foreign endpoint with port zero. Linux -l already selects listeners.
fn netstat(text: &str, pids: &[u32], windows: bool) -> Vec<u16> {
    text.lines()
        .filter_map(|line| {
            let fields: Vec<_> = line.split_whitespace().collect();
            let (address, pid) = match fields.as_slice() {
                ["TCP", local, "0.0.0.0:0" | "[::]:0", _, pid] if windows => (*local, *pid),
                ["tcp" | "tcp6", _, _, local, _, _, owner, ..] if !windows => {
                    (*local, owner.split_once('/')?.0)
                }
                _ => return None,
            };
            let pid = pid.parse::<u32>().ok()?;
            if pid == 0 || !pids.contains(&pid) {
                return None;
            }
            loopback_port(address)
        })
        .collect()
}

/// `lsof -Fn` output: a `n` line per socket, `n127.0.0.1:8080`, `n*:8080`
/// or `n[::1]:8080`.
pub(crate) fn parse_lsof(text: &str) -> Vec<u16> {
    text.lines()
        .filter_map(|line| line.strip_prefix('n'))
        .filter_map(loopback_port)
        .collect()
}

/// `ss -H -ltnp` output: a row per listening socket, the local address in
/// the fourth column and its processes last:
/// `LISTEN 0 4096 127.0.0.1:8080 0.0.0.0:* users:(("llama-server",pid=123,fd=3))`.
pub(crate) fn parse_ss(text: &str, pids: &[u32]) -> Vec<u16> {
    text.lines()
        .filter(|line| {
            line.split("pid=").skip(1).any(|rest| {
                let pid: String = rest.chars().take_while(char::is_ascii_digit).collect();
                pid.parse().is_ok_and(|pid: u32| pids.contains(&pid))
            })
        })
        .filter_map(|line| line.split_whitespace().nth(3))
        .filter_map(loopback_port)
        .collect()
}

/// The port of a local address mlxtop can reach on loopback: bound to every
/// address (`*`, `0.0.0.0`, `[::]`) or to loopback itself.
fn loopback_port(address: &str) -> Option<u16> {
    let (host, port) = address.rsplit_once(':')?;
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let host = host.split('%').next().unwrap_or(host);
    let reachable = matches!(host, "*" | "0.0.0.0" | "::" | "localhost" | "::1")
        || host.starts_with("127.")
        || host == "::ffff:127.0.0.1";
    reachable
        .then(|| port.parse().ok())
        .flatten()
        .filter(|port| *port > 0)
}

#[cfg(test)]
#[path = "tests/listening.rs"]
mod tests;
