// SPDX-License-Identifier: MIT
//! `mlxtop proxy ENGINE`: a pass-through for an engine that reports nothing
//! while it works (Ollama, LM Studio, mlx-lm, LocalAI, Jan, GPT4All,
//! Magnitude). The client talks to the proxy's loopback port, the proxy
//! forwards every byte to the engine, and counts what comes back: requests
//! in flight, the wait for a first token, tokens as they stream, and the
//! engine's own counts when a response ends.
//!
//! What it keeps is counts and timings, written twice a second while a
//! request runs to a small file the dashboard reads (`State`). A prompt and
//! its answer pass through memory and are never stored, logged or sent
//! anywhere but the engine.
//!
//! What it changes: a streaming OpenAI request that does not ask for usage
//! gets `stream_options.include_usage` added, and the usage-only chunk that
//! answers it is taken out again, so the client sees the stream it would
//! have seen. An engine that refuses the field is asked again as the client
//! asked, and the field is not added after that. Each request gets its own
//! connection to the engine (`Connection: close` both ways).
//!
//! It listens on loopback only, answers only requests that name a loopback
//! host, and forwards over plain HTTP.
use crate::proxy_observe::{self as observe, Counts, Format, Observer};
use serde_json::{json, Value};
use std::collections::{BTreeMap, VecDeque};
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub(crate) const DEFAULT_LISTEN: SocketAddr =
    SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 10064);

/// The engines a proxy is for: the ones that publish no live readings.
pub(crate) use crate::provider_registry::PROXY_ENGINES as ENGINES;

const HEAD_LIMIT: usize = 64 * 1024;
/// The largest request body forwarded; it is held whole to send it on.
const BODY_LIMIT: u64 = 256 * 1024 * 1024;
/// How long a client has to send its request head, or the next of its body.
const CLIENT_WAIT: Duration = Duration::from_secs(30);
const CONNECT_WAIT: Duration = Duration::from_secs(5);
/// How often a silent engine's client is checked for having hung up.
const IDLE: Duration = Duration::from_millis(500);
const POLL: Duration = Duration::from_millis(50);
/// How often the state file is rewritten while a request runs.
const PUBLISH: Duration = Duration::from_millis(500);
/// A state this old that names running requests is a proxy that died.
const STALE_MS: u64 = 5_000;
/// How often a proxy with nothing to write says it is still there.
const HEARTBEAT: Duration = Duration::from_secs(5);
/// A state neither written nor touched for this long is a proxy that stopped.
const GONE_MS: u64 = 15_000;
const MAX_OPEN: usize = 256;
const KEPT: usize = 128;
/// Marks kept for the live rate: a window of about 3 seconds.
const MARKS: usize = 6;

/// Where a proxy forwards to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Target {
    pub(crate) host: String,
    pub(crate) port: u16,
}

impl Target {
    /// The engine's default port on this machine.
    pub(crate) fn of(provider: &str) -> Self {
        Self {
            host: "127.0.0.1".into(),
            port: crate::runtime_diagnostics::default_port(Some(provider)),
        }
    }

    /// `--to`'s value: `http://HOST:PORT`.
    pub(crate) fn parse(value: &str) -> Result<Self, String> {
        let wrong = || format!("--to takes http://HOST:PORT (got \"{value}\")");
        if value.starts_with("https://") {
            return Err(format!("proxy forwards over plain HTTP only, not {value}"));
        }
        let rest = value.strip_prefix("http://").unwrap_or(value);
        let rest = rest.strip_suffix('/').unwrap_or(rest);
        let (host, port) = rest.rsplit_once(':').ok_or_else(wrong)?;
        let host = host
            .strip_prefix('[')
            .and_then(|host| host.strip_suffix(']'))
            .unwrap_or(host);
        let port = port.parse::<u16>().ok().filter(|port| *port > 0);
        match port {
            Some(port) if !host.is_empty() && !host.contains(['/', ' ', '@']) => Ok(Self {
                host: host.into(),
                port,
            }),
            _ => Err(wrong()),
        }
    }

    pub(crate) fn authority(&self) -> String {
        if self.host.contains(':') {
            format!("[{}]:{}", self.host, self.port)
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }
}

/// A request in flight, as the state file tells it.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(crate) struct Active {
    pub(crate) id: String,
    pub(crate) model: Option<String>,
    /// Milliseconds from the request to its first token; none yet while it
    /// waits or its prompt is read.
    pub(crate) first_token_ms: Option<u64>,
    /// Pieces of output streamed so far: a token each from these engines.
    pub(crate) pieces: u64,
    /// Pieces a second over the last few seconds.
    pub(crate) per_second: Option<f64>,
    /// Milliseconds since the last piece.
    pub(crate) quiet_ms: Option<u64>,
    /// Prompt tokens, where the engine says before it answers.
    pub(crate) prompt: Option<u64>,
    /// Milliseconds to first visible (non-reasoning) output chunk.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) first_visible_token_ms: Option<u64>,
    /// Streaming inter-chunk latency p50 / p95 in milliseconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) itl_p50_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) itl_p95_ms: Option<f64>,
}

/// What a proxy tells the dashboard: written whole, read whole.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(crate) struct State {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) turn: Option<crate::agent_turn::Turn>,
    pub(crate) provider: String,
    pub(crate) listen: String,
    pub(crate) to: String,
    /// When it was written, in Unix milliseconds.
    pub(crate) written_ms: u64,
    pub(crate) active: Vec<Active>,
    /// Finished requests, newest last, in the usage recorder's format.
    pub(crate) finished: Vec<Value>,
    /// Prompt tokens, and those of them cached, of every finished request
    /// whose engine said both; `None` until one has.
    pub(crate) prompt_tokens_total: Option<u64>,
    pub(crate) cached_tokens_total: Option<u64>,
    /// Requests stopped by the output token limit.
    pub(crate) truncated_total: u64,
    /// Requests that failed with an upstream 4xx, 5xx, or connection error.
    pub(crate) errors_total: u64,
    /// Upstream HTTP 4xx responses observed by the proxy.
    pub(crate) http_4xx_total: u64,
    /// Upstream HTTP 5xx responses, connection failures, or mid-body drops.
    pub(crate) http_5xx_total: u64,
    /// Requests dropped mid-flight because the client disconnected.
    pub(crate) aborts_total: u64,
    /// The proxy wrote this as it stopped.
    pub(crate) stopped: bool,
    /// When the file was last written or touched, in Unix milliseconds:
    /// set on reading, never written.
    #[serde(skip)]
    pub(crate) seen_ms: u64,
}

pub(crate) fn unix_ms(at: SystemTime) -> u64 {
    at.duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64)
}

impl State {
    /// The state file of `provider`'s proxy, beside the kept baselines.
    pub(crate) fn path(provider: &str) -> Option<PathBuf> {
        Some(Self::path_in(
            crate::baseline_store::default_path()?.parent()?,
            provider,
        ))
    }

    pub(crate) fn path_in(folder: &Path, provider: &str) -> PathBuf {
        let slug: String = provider
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() {
                    c.to_ascii_lowercase()
                } else {
                    '-'
                }
            })
            .collect();
        folder.join(format!("proxy-{slug}.json"))
    }

    pub(crate) fn read(path: &Path) -> Option<Self> {
        let metadata = std::fs::metadata(path).ok()?;
        if !metadata.is_file() || metadata.len() > 4 * 1024 * 1024 {
            return None;
        }
        let mut state: Self = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
        state.seen_ms = metadata.modified().map_or(0, unix_ms);
        Some(state)
    }

    /// Marks the file as current without rewriting it: an idle proxy's
    /// sign that it is still there.
    pub(crate) fn touch(path: &Path) -> io::Result<()> {
        std::fs::OpenOptions::new()
            .write(true)
            .open(path)?
            .set_modified(SystemTime::now())
    }

    /// Whether the proxy that wrote this is still running.
    pub(crate) fn alive(&self, now_ms: u64) -> bool {
        !self.stopped && now_ms.saturating_sub(self.written_ms.max(self.seen_ms)) <= GONE_MS
    }

    /// Written to a private file beside `path`, then renamed over it.
    pub(crate) fn write(&self, path: &Path) -> io::Result<()> {
        let folder = path.parent().unwrap_or(Path::new("."));
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(folder)?;
        let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
        let written = (|| {
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create(true).truncate(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            let mut file = options.open(&temporary)?;
            file.write_all(&serde_json::to_vec(self)?)?;
            std::fs::rename(&temporary, path)
        })();
        if written.is_err() {
            let _ = std::fs::remove_file(&temporary);
        }
        written
    }

    /// The requests in flight, unless the proxy that wrote them has gone.
    pub(crate) fn running(&self, now_ms: u64) -> &[Active] {
        if now_ms.saturating_sub(self.written_ms) > STALE_MS {
            &[]
        } else {
            &self.active
        }
    }
}

struct Flight {
    turn: Option<crate::agent_turn::Turn>,
    scope: Option<u64>,
    id: String,
    model: Option<String>,
    began: Instant,
    first: Option<Instant>,
    last: Option<Instant>,
    pieces: u64,
    prompt: Option<u64>,
    marks: VecDeque<(Instant, u64)>,
    first_visible: Option<Instant>,
    itl_ms: VecDeque<f64>,
}

/// How a proxied completion request ended.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Outcome {
    /// Upstream answered 2xx and the full response streamed to the client.
    Completed(Box<Counts>),
    /// Upstream answered with HTTP 4xx.
    Http4xx,
    /// Upstream answered with HTTP 5xx, failed to connect, or cut the body short.
    Http5xx,
    /// The client hung up before the answer finished.
    ClientAbort,
    /// Non-2xx, non-error status (e.g. 3xx) or unmeasured request.
    Other,
}

/// The requests passing through, and the last that finished.
pub(crate) struct Ledger {
    trials: Vec<crate::compare::ResultRow>,
    latest: Option<crate::agent_turn::Turn>,
    prior: VecDeque<(u64, u64)>,
    provider: &'static str,
    session: u64,
    next: u64,
    flights: BTreeMap<u64, Flight>,
    finished: VecDeque<Value>,
    /// Prompt and cached tokens of the requests that reported both.
    cache_totals: Option<(u64, u64)>,
    truncated_total: u64,
    errors_total: u64,
    http_4xx_total: u64,
    http_5xx_total: u64,
    aborts_total: u64,
    changed: bool,
}

impl Ledger {
    pub(crate) fn new(provider: &'static str, session: u64) -> Self {
        Self {
            provider,
            session,
            trials: Vec::new(),
            latest: None,
            prior: VecDeque::new(),
            next: 0,
            flights: BTreeMap::new(),
            finished: VecDeque::new(),
            cache_totals: None,
            truncated_total: 0,
            errors_total: 0,
            http_4xx_total: 0,
            http_5xx_total: 0,
            aborts_total: 0,
            changed: true,
        }
    }

    pub(crate) fn begin(&mut self, model: Option<String>, now: Instant) -> u64 {
        self.next += 1;
        self.flights.insert(
            self.next,
            Flight {
                turn: None,
                scope: None,
                id: format!("proxy-{}-{}", self.session, self.next),
                model,
                began: now,
                first: None,
                last: None,
                pieces: 0,
                prompt: None,
                marks: VecDeque::new(),
                first_visible: None,
                itl_ms: VecDeque::new(),
            },
        );
        self.changed = true;
        self.next
    }

    /// `pieces` of output have streamed for request `n` so far.
    pub(crate) fn progress(&mut self, n: u64, pieces: u64, counts: &Counts, now: Instant) {
        let Some(flight) = self.flights.get_mut(&n) else {
            return;
        };
        flight.prompt = counts.prompt.or(flight.prompt);
        // A request that named no model is named by its answer.
        if flight.model.is_none() {
            flight.model = counts.model.clone();
        }
        if pieces > flight.pieces {
            if let Some(prev) = flight.last {
                let gap_ms = now.saturating_duration_since(prev).as_secs_f64() * 1000.0;
                if gap_ms.is_finite() && gap_ms >= 0.0 {
                    flight.itl_ms.push_back(gap_ms);
                    while flight.itl_ms.len() > 256 {
                        flight.itl_ms.pop_front();
                    }
                }
            }
            if flight.first.is_none() {
                flight.first = Some(now);
                self.changed = true;
            }
            if counts.seen_visible && flight.first_visible.is_none() {
                flight.first_visible = Some(now);
            }
            flight.last = Some(now);
            flight.pieces = pieces;
        }
    }

    /// Request `n` is over with `outcome`: recorded if it completed with counts,
    /// or tallied into HTTP 4xx / 5xx / abort counters otherwise.
    pub(crate) fn end(&mut self, n: u64, outcome: Outcome, at: SystemTime) {
        let Some(flight) = self.flights.remove(&n) else {
            return;
        };
        self.changed = true;
        let counts = match outcome {
            Outcome::Completed(ref counts) => Some(counts.as_ref()),
            Outcome::Http4xx => {
                self.http_4xx_total = self.http_4xx_total.saturating_add(1);
                self.errors_total = self.errors_total.saturating_add(1);
                None
            }
            Outcome::Http5xx => {
                self.http_5xx_total = self.http_5xx_total.saturating_add(1);
                self.errors_total = self.errors_total.saturating_add(1);
                None
            }
            Outcome::ClientAbort => {
                self.aborts_total = self.aborts_total.saturating_add(1);
                None
            }
            Outcome::Other => None,
        };
        if crate::domain::token_limit(counts.and_then(|c| c.finish_reason.as_deref())) {
            self.truncated_total = self.truncated_total.saturating_add(1);
        }
        if let Some((prompt, cached)) = counts
            .and_then(|counts| counts.prompt.zip(counts.cached))
            .filter(|(prompt, cached)| cached <= prompt)
        {
            let (prompts, cacheds) = self.cache_totals.unwrap_or((0, 0));
            self.cache_totals = Some((prompts + prompt, cacheds + cached));
        }
        if let (Some(mut t), Some(c)) = (flight.turn.clone(), counts) {
            t.end = unix_ms(at);
            t.duration = flight.began.elapsed().as_millis() as u64;
            t.input = c.prompt;
            t.output = c.output;
            t.reasoning = c.reasoning_tokens;
            t.tool_call = c.tool_call;
            t.tool_failed = c.tool_failed;
            t.native_span = c.tool_span_ms.is_some();
            t.tool_ms = c.tool_span_ms.or(t.tool_ms);
            t.uncached = c.prompt.zip(c.cached).and_then(|(p, k)| p.checked_sub(k));
            let elapsed = |x: Instant| x.saturating_duration_since(flight.began).as_millis() as u64;
            t.first = flight.first.map(elapsed).or(c.first_token_ms);
            t.visible = flight.first_visible.map(elapsed);
            t.completed = self
                .latest
                .as_ref()
                .map_or(0, |p| p.completed)
                .saturating_add(1);
            t.missing = self
                .latest
                .as_ref()
                .map_or(0, |p| p.missing)
                .saturating_add(u64::from(c.prompt.is_none() || c.output.is_none()));
            if let Some((key, p)) = flight.scope.zip(c.prompt) {
                t.growth = self
                    .prior
                    .iter()
                    .rev()
                    .find(|(k, _)| *k == key)
                    .map(|(_, last)| {
                        (i128::from(p) - i128::from(*last)).clamp(i64::MIN.into(), i64::MAX.into())
                            as i64
                    });
                self.prior.push_back((key, p));
                if self.prior.len() > KEPT {
                    self.prior.pop_front();
                }
            }
            if let Some(model) = flight.model.as_deref().or(c.model.as_deref()) {
                if let Some(row) = crate::compare::observation(
                    self.provider,
                    model,
                    self.session.saturating_mul(1000),
                    &t,
                ) {
                    self.trials.push(row);
                }
            }
            self.latest = Some(t);
        }
        if let Some(record) = counts.and_then(|counts| record(self.provider, &flight, counts, at)) {
            self.finished.push_back(record);
            while self.finished.len() > KEPT {
                self.finished.pop_front();
            }
        }
    }

    /// The requests in flight as of `now`; marks each for the live rate.
    pub(crate) fn active(&mut self, now: Instant) -> Vec<Active> {
        self.flights
            .values_mut()
            .map(|flight| {
                let per_second = flight.first.and_then(|first| {
                    let (from, base) = flight.marks.front().copied().unwrap_or((first, 1));
                    let span = now.saturating_duration_since(from).as_secs_f64();
                    (span >= 0.4 && flight.pieces > base)
                        .then(|| (flight.pieces - base) as f64 / span)
                });
                if flight.first.is_some() {
                    flight.marks.push_back((now, flight.pieces));
                    while flight.marks.len() > MARKS {
                        flight.marks.pop_front();
                    }
                }
                let millis = |from: Instant, to: Instant| {
                    to.saturating_duration_since(from).as_millis() as u64
                };
                Active {
                    id: flight.id.clone(),
                    model: flight.model.clone(),
                    first_token_ms: flight.first.map(|first| millis(flight.began, first)),
                    pieces: flight.pieces,
                    per_second,
                    quiet_ms: flight.last.map(|last| millis(last, now)),
                    prompt: flight.prompt,
                    first_visible_token_ms: flight
                        .first_visible
                        .map(|first| millis(flight.began, first)),
                    itl_p50_ms: (flight.itl_ms.len() >= 3)
                        .then(|| crate::stats::percentile(flight.itl_ms.iter().copied(), 0.50))
                        .flatten(),
                    itl_p95_ms: (flight.itl_ms.len() >= 3)
                        .then(|| crate::stats::percentile(flight.itl_ms.iter().copied(), 0.95))
                        .flatten(),
                }
            })
            .collect()
    }

    pub(crate) fn state(&mut self, listen: &str, to: &str, now: Instant, at: SystemTime) -> State {
        self.changed = false;
        State {
            turn: self.latest.clone(),
            provider: self.provider.into(),
            listen: listen.into(),
            to: to.into(),
            written_ms: unix_ms(at),
            active: self.active(now),
            finished: self.finished.iter().cloned().collect(),
            prompt_tokens_total: self.cache_totals.map(|(prompt, _)| prompt),
            cached_tokens_total: self.cache_totals.map(|(_, cached)| cached),
            truncated_total: self.truncated_total,
            errors_total: self.errors_total,
            http_4xx_total: self.http_4xx_total,
            http_5xx_total: self.http_5xx_total,
            aborts_total: self.aborts_total,
            stopped: false,
            seen_ms: 0,
        }
    }
}

/// A finished request in the usage recorder's format, which the dashboard
/// already reads. `None` when the engine never said how long the prompt was.
fn record(provider: &str, flight: &Flight, counts: &Counts, at: SystemTime) -> Option<Value> {
    let prompt = counts.prompt?;
    let output = counts
        .output
        .or((flight.pieces > 0).then_some(flight.pieces));
    let mut usage = json!({ "prompt_tokens": prompt });
    if let Some(output) = output {
        usage["completion_tokens"] = json!(output);
    }
    if let Some(cached) = counts.cached.filter(|cached| *cached <= prompt) {
        usage["prompt_tokens_details"] = json!({ "cached_tokens": cached });
    }
    if let Some(reasoning) = counts.reasoning_tokens {
        usage["completion_tokens_details"] = json!({ "reasoning_tokens": reasoning });
    }
    // The engine's own speed, else the stream's: tokens after the first
    // over the time they took.
    let streamed = flight.first.zip(flight.last).and_then(|(first, last)| {
        let span = last.saturating_duration_since(first).as_secs_f64();
        let after = output?.checked_sub(1).filter(|after| *after > 0)?;
        (span >= 0.2).then_some(after as f64 / span)
    });
    let mut timings = json!({});
    if let Some(speed) = counts.output_tps.or(streamed) {
        timings["output_tokens_per_second"] = json!(speed);
    }
    if let Some(speed) = counts.prompt_tps {
        timings["prompt_tokens_per_second"] = json!(speed);
    }
    if let Some(load) = counts.load_ms {
        timings["model_load_ms"] = json!(load);
    }
    if let Some(first_vis) = flight.first_visible {
        timings["first_visible_token_ms"] = json!(first_vis
            .saturating_duration_since(flight.began)
            .as_millis() as u64);
    }
    if let Some(reason) = &counts.finish_reason {
        timings["finish_reason"] = json!(reason);
    }
    if flight.itl_ms.len() >= 3 {
        if let Some(p50) = crate::stats::percentile(flight.itl_ms.iter().copied(), 0.50) {
            timings["itl_p50_ms"] = json!(p50);
        }
        if let Some(p95) = crate::stats::percentile(flight.itl_ms.iter().copied(), 0.95) {
            timings["itl_p95_ms"] = json!(p95);
        }
    }
    if let Some(first) = flight.first {
        timings["time_to_first_token_ms"] =
            json!(first.saturating_duration_since(flight.began).as_millis() as u64);
    } else if let Some(ms) = counts.first_token_ms {
        timings["time_to_first_token_ms"] = json!(ms);
    }
    let mut record = json!({
        "provider": provider,
        "request_id": flight.id,
        "observed_at": at.duration_since(UNIX_EPOCH).ok()?.as_secs(),
        // To the millisecond, on the clock the state is written by: a
        // request ends after the last state that listed it as running.
        "finished_ms": unix_ms(at),
        "usage": usage,
        "timings": timings,
    });
    if let Some(model) = flight.model.as_ref().or(counts.model.as_ref()) {
        record["model"] = json!(model);
    }
    Some(record)
}

/// A request's or a response's first line and headers.
#[derive(Debug, PartialEq)]
pub(crate) struct Head {
    pub(crate) line: String,
    pub(crate) headers: Vec<(String, String)>,
}

impl Head {
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let mut lines = text.split("\r\n");
        let line = lines.next().filter(|line| !line.is_empty())?.to_owned();
        let headers = lines
            .map(|line| {
                let (name, value) = line.split_once(':')?;
                (!name.is_empty() && !name.contains(' '))
                    .then(|| (name.to_owned(), value.trim().to_owned()))
            })
            .collect::<Option<_>>()?;
        Some(Self { line, headers })
    }

    pub(crate) fn get(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    fn says(&self, name: &str, token: &str) -> bool {
        self.get(name).is_some_and(|value| {
            value
                .split(',')
                .any(|part| part.trim().eq_ignore_ascii_case(token))
        })
    }

    /// The status of a response's first line.
    fn status(&self) -> Option<u16> {
        self.line.split(' ').nth(1)?.parse().ok()
    }

    /// The headers to send on: all but the ones that belong to one hop.
    fn forwarded(&self, also_without: &[&str]) -> String {
        const HOP: [&str; 9] = [
            "x-mlxtop-session",
            "x-mlxtop-tool-ms",
            "host",
            "connection",
            "proxy-connection",
            "keep-alive",
            "content-length",
            "transfer-encoding",
            "expect",
        ];
        self.headers
            .iter()
            .filter(|(name, _)| {
                !HOP.iter()
                    .chain(also_without)
                    .any(|hop| name.eq_ignore_ascii_case(hop))
            })
            .map(|(name, value)| format!("{name}: {value}\r\n"))
            .collect()
    }
}

fn invalid(what: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what)
}

fn timed_out(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
    )
}

fn find(held: &[u8], mark: &[u8]) -> Option<usize> {
    held.windows(mark.len()).position(|window| window == mark)
}

/// Reads a head from `source`, keeping in `held` what arrived after it.
/// When a read times out, `wait` says whether to keep waiting.
pub(crate) fn read_head<R: Read>(
    source: &mut R,
    held: &mut Vec<u8>,
    mut wait: impl FnMut() -> bool,
) -> io::Result<Head> {
    loop {
        if let Some(end) = find(held, b"\r\n\r\n") {
            let head: Vec<u8> = held.drain(..end + 4).collect();
            return std::str::from_utf8(&head[..end])
                .ok()
                .and_then(Head::parse)
                .ok_or_else(|| invalid("not an HTTP head"));
        }
        if held.len() > HEAD_LIMIT {
            return Err(invalid("head too long"));
        }
        let mut chunk = [0u8; 8192];
        match source.read(&mut chunk) {
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(n) => held.extend_from_slice(&chunk[..n]),
            Err(error) if timed_out(&error) && wait() => {}
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
}

/// How a body is delimited, and how far through it the reader is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Framing {
    Length(u64),
    /// Chunked: at a chunk's size line.
    Size,
    Data(u64),
    DataEnd,
    Trailers,
    /// Until the connection closes.
    Close,
    Done,
}

impl Framing {
    /// A message's framing by its headers; `fallback` when they say none.
    pub(crate) fn of(head: &Head, fallback: Self) -> Self {
        if head.says("transfer-encoding", "chunked") {
            Self::Size
        } else {
            head.get("content-length")
                .and_then(|length| length.parse().ok())
                .map_or(fallback, Self::Length)
        }
    }
}

/// A message body read a piece at a time, chunked encoding taken off.
pub(crate) struct Body<R: Read> {
    pub(crate) source: R,
    pub(crate) held: Vec<u8>,
    pub(crate) framing: Framing,
}

impl<R: Read> Body<R> {
    /// Reads more into `held`; an engine that closes early is an error.
    fn fill(&mut self) -> io::Result<()> {
        let mut chunk = [0u8; 16 * 1024];
        match self.source.read(&mut chunk)? {
            0 => Err(io::ErrorKind::UnexpectedEof.into()),
            n => {
                self.held.extend_from_slice(&chunk[..n]);
                Ok(())
            }
        }
    }

    /// The line at the front of `held`, without its CRLF, once it is whole.
    fn line(&mut self) -> io::Result<Option<String>> {
        let Some(end) = find(&self.held, b"\r\n") else {
            if self.held.len() > 4096 {
                return Err(invalid("chunk line too long"));
            }
            self.fill()?;
            return Ok(None);
        };
        let line: Vec<u8> = self.held.drain(..end + 2).collect();
        Ok(Some(String::from_utf8_lossy(&line[..end]).into_owned()))
    }

    /// The next piece of the body, `None` at its end. A read that times
    /// out returns its error and may be tried again.
    pub(crate) fn next(&mut self) -> io::Result<Option<Vec<u8>>> {
        loop {
            match self.framing {
                Framing::Done => return Ok(None),
                Framing::Length(0) => self.framing = Framing::Done,
                Framing::Data(0) => self.framing = Framing::DataEnd,
                Framing::Length(left) | Framing::Data(left) => {
                    if self.held.is_empty() {
                        self.fill()?;
                    }
                    let take = (self.held.len() as u64).min(left) as usize;
                    self.framing = match self.framing {
                        Framing::Length(_) => Framing::Length(left - take as u64),
                        _ => Framing::Data(left - take as u64),
                    };
                    return Ok(Some(self.held.drain(..take).collect()));
                }
                Framing::Close => {
                    if self.held.is_empty() {
                        let mut chunk = [0u8; 16 * 1024];
                        match self.source.read(&mut chunk)? {
                            0 => self.framing = Framing::Done,
                            n => return Ok(Some(chunk[..n].to_vec())),
                        }
                    } else {
                        return Ok(Some(std::mem::take(&mut self.held)));
                    }
                }
                Framing::Size => {
                    if let Some(line) = self.line()? {
                        let digits = line.split(';').next().unwrap_or("").trim();
                        let size = u64::from_str_radix(digits, 16)
                            .map_err(|_| invalid("bad chunk size"))?;
                        self.framing = if size == 0 {
                            Framing::Trailers
                        } else {
                            Framing::Data(size)
                        };
                    }
                }
                Framing::DataEnd => {
                    if self.line()?.is_some() {
                        self.framing = Framing::Size;
                    }
                }
                Framing::Trailers => {
                    if self.line()?.is_some_and(|line| line.is_empty()) {
                        self.framing = Framing::Done;
                    }
                }
            }
        }
    }
}

struct Shared {
    ledger: Mutex<Ledger>,
    target: Target,
    /// Whether to ask streams for their usage; off once an engine refuses.
    inject: AtomicBool,
    open: AtomicUsize,
}

impl Shared {
    fn ledger(&self) -> MutexGuard<'_, Ledger> {
        self.ledger
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// `mlxtop proxy`: forward what arrives on `listener` to `target` and keep
/// `state` current, until `stop` says so.
pub(crate) fn run(
    provider: &'static str,
    listener: TcpListener,
    target: Target,
    state: Option<PathBuf>,
    stop: &dyn Fn() -> bool,
) -> io::Result<()> {
    let address = listener.local_addr()?;
    let (listen, to) = (address.to_string(), target.authority());
    let shared = Arc::new(Shared {
        ledger: Mutex::new(Ledger::new(provider, unix_ms(SystemTime::now()) / 1000)),
        target,
        inject: AtomicBool::new(true),
        open: AtomicUsize::new(0),
    });
    let closing = Arc::new(AtomicBool::new(false));
    let acceptor = {
        let (shared, closing) = (Arc::clone(&shared), Arc::clone(&closing));
        thread::spawn(move || accept_all(&listener, &shared, &closing))
    };
    let mut published = Instant::now();
    let mut publish = |stopped: bool| {
        let Some(path) = &state else {
            return;
        };
        let now = Instant::now();
        let mut ledger = shared.ledger();
        let quiet = now.duration_since(published);
        let due = !ledger.flights.is_empty() && quiet >= PUBLISH;
        if stopped || ledger.changed || due {
            let mut written = ledger.state(&listen, &to, now, SystemTime::now());
            let rows = std::mem::take(&mut ledger.trials);
            drop(ledger);
            if let Err(e) = crate::compare::append(rows) {
                eprintln!("mlxtop: unable to save Advisor observations: {e}");
            }
            written.stopped = stopped;
            published = now;
            let _ = written.write(path);
        } else if quiet >= HEARTBEAT {
            published = now;
            let _ = State::touch(path);
        }
    };
    while !stop() {
        publish(false);
        thread::sleep(POLL);
    }
    // Wake the acceptor so it sees the close, then say nothing runs.
    closing.store(true, Ordering::SeqCst);
    let _ = TcpStream::connect_timeout(&address, CONNECT_WAIT);
    let _ = acceptor.join();
    shared.ledger().flights.clear();
    publish(true);
    Ok(())
}

fn accept_all(listener: &TcpListener, shared: &Arc<Shared>, closing: &AtomicBool) {
    loop {
        let accepted = listener.accept();
        if closing.load(Ordering::SeqCst) {
            return;
        }
        let Ok((mut stream, _)) = accepted else {
            thread::sleep(POLL);
            continue;
        };
        if shared.open.fetch_add(1, Ordering::SeqCst) >= MAX_OPEN {
            shared.open.fetch_sub(1, Ordering::SeqCst);
            refuse(
                &mut stream,
                "503 Service Unavailable",
                "too many connections",
            );
            continue;
        }
        let shared = Arc::clone(shared);
        thread::spawn(move || {
            handle(stream, &shared);
            shared.open.fetch_sub(1, Ordering::SeqCst);
        });
    }
}

/// An answer of the proxy's own, in the shape an OpenAI client reports.
fn refuse(client: &mut TcpStream, status: &str, message: &str) {
    let body =
        json!({"error": {"message": format!("mlxtop proxy: {message}"), "type": "mlxtop_proxy"}})
            .to_string();
    let _ = client.write_all(
        format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .as_bytes(),
    );
}

fn connect(target: &Target) -> io::Result<TcpStream> {
    let mut last = io::Error::from(io::ErrorKind::AddrNotAvailable);
    for address in (target.host.as_str(), target.port).to_socket_addrs()? {
        match TcpStream::connect_timeout(&address, CONNECT_WAIT) {
            Ok(stream) => {
                let _ = stream.set_nodelay(true);
                return Ok(stream);
            }
            Err(error) => last = error,
        }
    }
    Err(last)
}

/// Whether the client has hung up: a request it no longer waits for is
/// dropped, so the engine stops working on it.
fn gone(client: &TcpStream) -> bool {
    if client.set_nonblocking(true).is_err() {
        return true;
    }
    let mut byte = [0u8; 1];
    let gone = match client.peek(&mut byte) {
        Ok(0) => true,
        Ok(_) => false,
        Err(error) => !timed_out(&error),
    };
    let _ = client.set_nonblocking(false);
    gone
}

fn handle(mut client: TcpStream, shared: &Shared) {
    // An accepted socket can inherit the listener's mode.
    let _ = client.set_nonblocking(false);
    let _ = client.set_nodelay(true);
    let _ = client.set_read_timeout(Some(CLIENT_WAIT));
    let _ = client.set_write_timeout(Some(CLIENT_WAIT));
    let mut held = Vec::new();
    let Ok(head) = read_head(&mut &client, &mut held, || false) else {
        return;
    };
    let mut words = head.line.split(' ');
    let (Some(method), Some(path), Some(version)) = (words.next(), words.next(), words.next())
    else {
        return refuse(&mut client, "400 Bad Request", "not an HTTP request");
    };
    if !head.get("host").is_some_and(crate::exporter::loopback_host) {
        return refuse(
            &mut client,
            "403 Forbidden",
            "only requests that name a loopback host are forwarded",
        );
    }
    if head.get("upgrade").is_some() {
        return tunnel(client, &held, &head, shared);
    }
    let framing = Framing::of(&head, Framing::Length(0));
    if matches!(framing, Framing::Length(length) if length > BODY_LIMIT) {
        return refuse(
            &mut client,
            "413 Content Too Large",
            "request body too large",
        );
    }
    if head.says("expect", "100-continue") {
        let _ = client.write_all(b"HTTP/1.1 100 Continue\r\n\r\n");
    }
    let mut reader = Body {
        source: &client,
        held,
        framing,
    };
    let mut body = Vec::new();
    loop {
        match reader.next() {
            Ok(Some(piece)) if (body.len() + piece.len()) as u64 <= BODY_LIMIT => {
                body.extend_from_slice(&piece)
            }
            Ok(Some(_)) => {
                return refuse(
                    &mut client,
                    "413 Content Too Large",
                    "request body too large",
                )
            }
            Ok(None) => break,
            Err(_) => return,
        }
    }
    let measured = observe::measured(method, path);
    let parsed = measured
        .then(|| serde_json::from_slice::<Value>(&body).ok())
        .flatten();
    let model = parsed.as_ref().and_then(observe::model_of);
    let turn = parsed.as_ref().map(|v| {
        use std::hash::{Hash, Hasher};
        let tool = head.get("x-mlxtop-tool-ms").and_then(|n| n.parse().ok());
        let local = shared.target.host == "localhost"
            || shared
                .target
                .host
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.is_loopback());
        let scope = head
            .get("x-mlxtop-session")
            .filter(|s| !s.is_empty())
            .or_else(|| {
                v["messages"]
                    .as_array()?
                    .iter()
                    .find(|m| m["role"] == "user")?["content"]
                    .as_str()
            })
            .map(|session| {
                let mut h = std::hash::DefaultHasher::new();
                (model.as_deref(), session).hash(&mut h);
                h.finish()
            });
        (crate::agent_turn::Turn::read(v, tool, local), scope)
    });
    drop(parsed);
    let asking = (measured && shared.inject.load(Ordering::SeqCst))
        .then(|| observe::with_usage(path, &body))
        .flatten();
    let flight = measured.then(|| {
        let mut ledger = shared.ledger();
        let n = ledger.begin(model, Instant::now());
        if let (Some((t, scope)), Some(f)) = (turn, ledger.flights.get_mut(&n)) {
            f.turn = Some(t);
            f.scope = scope;
        }
        n
    });
    let request = Request {
        head: &head,
        method,
        path,
        chunked: version == "HTTP/1.1",
        body: &body,
        asking: asking.as_deref(),
        flight,
    };
    let outcome = relay(&mut client, shared, &request);
    if let Some(n) = flight {
        shared.ledger().end(n, outcome, SystemTime::now());
    }
}

struct Request<'a> {
    head: &'a Head,
    method: &'a str,
    path: &'a str,
    /// Whether the client reads chunked encoding (HTTP/1.1).
    chunked: bool,
    body: &'a [u8],
    /// The body with usage asked for, when the proxy added that.
    asking: Option<&'a [u8]>,
    flight: Option<u64>,
}

/// Sends `body` to the engine and reads its answer's head.
fn exchange(
    client: &TcpStream,
    shared: &Shared,
    request: &Request,
    body: &[u8],
) -> io::Result<(TcpStream, Vec<u8>, Head)> {
    let mut upstream = connect(&shared.target)?;
    let measured = request.flight.is_some();
    let mut head = format!(
        "{} {} HTTP/1.1\r\nHost: {}\r\n{}Connection: close\r\n",
        request.method,
        request.path,
        shared.target.authority(),
        // A measured answer has to be readable: no compression.
        request
            .head
            .forwarded(if measured { &["accept-encoding"] } else { &[] }),
    );
    if measured {
        head.push_str("Accept-Encoding: identity\r\n");
    }
    if !body.is_empty() || matches!(request.method, "POST" | "PUT" | "PATCH") {
        head.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    head.push_str("\r\n");
    upstream.write_all(head.as_bytes())?;
    upstream.write_all(body)?;
    upstream.set_read_timeout(Some(IDLE))?;
    let mut held = Vec::new();
    loop {
        let answer = read_head(&mut &upstream, &mut held, || !gone(client))?;
        // An interim answer (100 Continue) is the engine's to the proxy.
        if !matches!(answer.status(), Some(100..=199)) {
            return Ok((upstream, held, answer));
        }
    }
}

/// Forwards one request and its answer. Returns the request's outcome, with
/// counts for a measured request that finished cleanly.
fn relay(client: &mut TcpStream, shared: &Shared, request: &Request) -> Outcome {
    let unreachable = |client: &mut TcpStream, error: io::Error| {
        if timed_out(&error) && gone(client) {
            return Outcome::ClientAbort;
        }
        if !timed_out(&error) {
            refuse(
                client,
                "502 Bad Gateway",
                &format!("nothing answers at http://{}", shared.target.authority()),
            );
        }
        Outcome::Http5xx
    };
    let mut asked = request.asking.is_some();
    let mut answered = match exchange(
        client,
        shared,
        request,
        request.asking.unwrap_or(request.body),
    ) {
        Ok(answered) => answered,
        Err(error) => return unreachable(client, error),
    };
    if asked && matches!(answered.2.status(), Some(400 | 422)) {
        // A validation error may be unrelated to the added field. Only
        // stop asking for usage if the original body actually succeeds.
        asked = false;
        answered = match exchange(client, shared, request, request.body) {
            Ok(answered) => answered,
            Err(error) => return unreachable(client, error),
        };
        if matches!(answered.2.status(), Some(200..=299)) {
            shared.inject.store(false, Ordering::SeqCst);
        }
    }
    let (upstream, held, answer) = answered;
    let status = answer.status().unwrap_or(0);
    let good = (200..300).contains(&status);
    let non_ok = if (400..500).contains(&status) {
        Some(Outcome::Http4xx)
    } else if status >= 500 || status == 0 {
        Some(Outcome::Http5xx)
    } else if !good {
        Some(Outcome::Other)
    } else {
        None
    };
    let framing = if request.method == "HEAD" || matches!(status, 204 | 304) {
        Framing::Length(0)
    } else {
        Framing::of(&answer, Framing::Close)
    };
    let encoded = answer
        .get("content-encoding")
        .is_some_and(|encoding| !encoding.eq_ignore_ascii_case("identity"));
    let format = if request.flight.is_some() && good && !encoded {
        Format::of(answer.get("content-type").unwrap_or(""))
    } else {
        Format::Opaque
    };
    let mut observer = Observer::new(format, asked);
    let length = match framing {
        Framing::Length(length) if !observer.rewrites() => Some(length),
        _ => None,
    };
    let chunked = length.is_none() && request.chunked;
    let mut head = format!(
        "{}\r\n{}Connection: close\r\n",
        answer.line,
        answer.forwarded(&[])
    );
    match length {
        Some(length) => head.push_str(&format!("Content-Length: {length}\r\n")),
        None if chunked => head.push_str("Transfer-Encoding: chunked\r\n"),
        None => {}
    }
    head.push_str("\r\n");
    if client.write_all(head.as_bytes()).is_err() {
        return non_ok.unwrap_or(Outcome::ClientAbort);
    }
    let send = |client: &mut TcpStream, bytes: &[u8]| -> io::Result<()> {
        if bytes.is_empty() {
            return Ok(());
        }
        if !chunked {
            return client.write_all(bytes);
        }
        let mut framed = format!("{:x}\r\n", bytes.len()).into_bytes();
        framed.extend_from_slice(bytes);
        framed.extend_from_slice(b"\r\n");
        client.write_all(&framed)
    };
    let mut reader = Body {
        source: &upstream,
        held,
        framing,
    };
    let mut seen = (0, None, false);
    let mut client_gone = false;
    let mut upstream_error = false;
    let whole = loop {
        match reader.next() {
            Ok(Some(piece)) => {
                let out = observer.feed(&piece);
                if send(client, &out).is_err() {
                    client_gone = true;
                    break false;
                }
                let counts = &observer.counts;
                let now = (observer.pieces, counts.prompt, counts.model.is_some());
                if let Some(n) = request.flight.filter(|_| now != seen) {
                    seen = now;
                    shared.ledger().progress(n, now.0, counts, Instant::now());
                }
            }
            Ok(None) => {
                let rest = observer.finish();
                let ended = send(client, &rest)
                    .and_then(|()| {
                        if chunked {
                            client.write_all(b"0\r\n\r\n")
                        } else {
                            Ok(())
                        }
                    })
                    .is_ok();
                if !ended {
                    client_gone = true;
                }
                break ended;
            }
            Err(error) if timed_out(&error) && !gone(client) => {}
            Err(error) if timed_out(&error) => {
                client_gone = true;
                break false;
            }
            Err(_) => {
                upstream_error = true;
                break false;
            }
        }
    };
    let _ = client.flush();
    let _ = upstream.shutdown(Shutdown::Both);
    let _ = client.shutdown(Shutdown::Write);
    if let Some(outcome) = non_ok {
        return outcome;
    }
    if client_gone {
        return Outcome::ClientAbort;
    }
    if upstream_error || !whole {
        return Outcome::Http5xx;
    }
    if request.flight.is_some() {
        Outcome::Completed(Box::new(observer.counts))
    } else {
        Outcome::Other
    }
}

/// A connection that asks to change protocol (a WebSocket) is joined to
/// the engine and left alone: bytes both ways, nothing read.
fn tunnel(mut client: TcpStream, held: &[u8], head: &Head, shared: &Shared) {
    let Ok(mut upstream) = connect(&shared.target) else {
        return refuse(
            &mut client,
            "502 Bad Gateway",
            &format!("nothing answers at http://{}", shared.target.authority()),
        );
    };
    let mut opening = format!("{}\r\nHost: {}\r\n", head.line, shared.target.authority());
    for (name, value) in &head.headers {
        if !name.eq_ignore_ascii_case("host") {
            opening.push_str(&format!("{name}: {value}\r\n"));
        }
    }
    opening.push_str("\r\n");
    if upstream.write_all(opening.as_bytes()).is_err() || upstream.write_all(held).is_err() {
        return;
    }
    let _ = client.set_read_timeout(None);
    let _ = client.set_write_timeout(None);
    let (Ok(mut from), Ok(mut to)) = (upstream.try_clone(), client.try_clone()) else {
        return;
    };
    let back = thread::spawn(move || {
        let _ = io::copy(&mut from, &mut to);
        let _ = to.shutdown(Shutdown::Both);
    });
    let _ = io::copy(&mut client, &mut upstream);
    let _ = upstream.shutdown(Shutdown::Both);
    let _ = back.join();
}

#[cfg(test)]
#[path = "tests/proxy.rs"]
mod tests;
