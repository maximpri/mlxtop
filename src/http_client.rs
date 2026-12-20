// SPDX-License-Identifier: MIT
//! Shared pooled HTTP client for provider adapters and oMLX.
//!
//! One reusable `ureq::Agent` keeps HTTP/1.1 connections alive across polls
//! and multi-endpoint scrapes while enforcing strict per-request timeouts,
//! loopback credential isolation, zero redirects, no proxies, and a hard
//! response-size cap.
use crate::omlx::{is_local_host, is_loopback_host};
use crate::runtime_diagnostics::ProbeIssue;
use std::cell::{Cell, RefCell};
use std::env;
use std::time::{Duration, Instant};

/// Explicit per-poll deadline carried on `Endpoint` and `LlmTelemetryClient`,
/// replacing thread-local `POLL_DEADLINE`.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct PollContext {
    pub(crate) deadline: Option<Instant>,
}

impl PollContext {
    pub(crate) fn with_budget(budget: Duration) -> Self {
        Self {
            deadline: Some(Instant::now() + budget),
        }
    }

    /// Time left for a single request: at most `limit`, clipped to the poll's
    /// remaining deadline; `None` once the deadline has passed.
    pub(crate) fn budget(self, limit: Duration) -> Option<Duration> {
        let left = self.deadline.map_or(limit, |deadline| {
            deadline.saturating_duration_since(Instant::now())
        });
        let budget = left.min(limit);
        (!budget.is_zero()).then_some(budget)
    }

    /// Equal share of remaining poll budget for one of `remaining` port probes.
    pub(crate) fn share(self, default_budget: Duration, remaining: usize) -> Self {
        let now = Instant::now();
        let left = self.deadline.map_or(default_budget, |deadline| {
            deadline.saturating_duration_since(now)
        });
        let share = left / u32::try_from(remaining.max(1)).unwrap_or(u32::MAX);
        Self {
            deadline: Some(now + share),
        }
    }
}

struct PollGuard<'a> {
    cell: &'a Cell<PollContext>,
    previous: PollContext,
}

impl Drop for PollGuard<'_> {
    fn drop(&mut self) {
        self.cell.set(self.previous);
    }
}

pub(crate) fn scoped_poll<T>(
    cell: &Cell<PollContext>,
    next: PollContext,
    f: impl FnOnce() -> T,
) -> T {
    let previous = cell.replace(next);
    let _guard = PollGuard { cell, previous };
    f()
}

pub(crate) const MAX_HTTP_RESPONSE_BYTES: usize = 4 * 1024 * 1024;
const REPLY_BUDGET: Duration = Duration::from_secs(2);
const CONNECT_BUDGET: Duration = Duration::from_millis(500);

/// Routes mlxtop asks no runtime for, whatever answers on the port: GETs
/// that change state (SGLang's cache flush and its profiler, garbage
/// collector, slow-down, memory and session routes; llama-swap's unload and
/// its pass-through, which loads the model it names; KoboldCpp's shutdown;
/// Foundry Local's load, unload and device choice; exo's benchmark) and
/// SGLang's health check that generates a token. A route ending in `/` covers
/// every path under it. SGLang's plain `/health` generates a token too, but
/// llama.cpp and oMLX answer `/health` without one, so it is not listed: the
/// SGLang adapter asks for `/metrics` alone.
pub(crate) const NEVER_ASKED: [&str; 18] = [
    "/health_generate",
    "/flush_cache",
    "/start_profile",
    "/stop_profile",
    "/freeze_gc",
    "/slow_down",
    "/release_memory_occupation",
    "/resume_memory_occupation",
    "/open_session",
    "/close_session",
    "/unload",
    "/upstream/",
    "/api/extra/shutdown",
    "/openai/load/",
    "/openai/unload/",
    "/openai/unloadall",
    "/openai/setgpudevice/",
    "/bench/",
];

/// Whether `path`, its query aside, is one of [`NEVER_ASKED`].
pub(crate) fn never_asked(path: &str) -> bool {
    let path = path.split_once('?').map_or(path, |(path, _)| path);
    NEVER_ASKED.iter().any(|route| {
        if route.ends_with('/') {
            path.starts_with(route)
        } else {
            path.strip_prefix(route)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        }
    })
}

pub(crate) struct HttpResponse {
    pub(crate) status: u16,
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) body: String,
}

impl HttpResponse {
    pub(crate) fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

/// Build a pooled `ureq::Agent` that never follows redirects, ignores system
/// proxies, and returns HTTP 4xx/5xx responses intact for caller inspection.
pub(crate) fn pooled_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .max_redirects(0)
        .proxy(None)
        .max_idle_connections(8)
        .max_idle_connections_per_host(4)
        .timeout_connect(Some(CONNECT_BUDGET))
        .timeout_global(Some(REPLY_BUDGET))
        .build()
        .into()
}

/// Send a bounded HTTP request on `agent` to `http://{host}:{port}{path}` and
/// return status, headers, and body without converting HTTP error statuses into
/// transport errors.
pub(crate) fn http_request_with(
    agent: &ureq::Agent,
    (host, port): (&str, u16),
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<&str>,
    poll: PollContext,
) -> Result<HttpResponse, ProbeIssue> {
    if never_asked(path) {
        return Err(ProbeIssue::InvalidEndpoint);
    }
    let authority = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]")
    } else {
        host.to_owned()
    };
    let url = format!("http://{authority}:{port}{path}");
    execute_url(agent, &url, method, headers, body, poll)
}

pub(crate) fn execute_url(
    agent: &ureq::Agent,
    url: &str,
    method: &str,
    headers: &[(&str, &str)],
    body: Option<&str>,
    poll: PollContext,
) -> Result<HttpResponse, ProbeIssue> {
    let budget = poll.budget(REPLY_BUDGET).ok_or(ProbeIssue::Timeout)?;
    let connect = budget.min(CONNECT_BUDGET);
    let reply = match (method, body) {
        ("POST", Some(payload)) => {
            let mut req = agent
                .post(url)
                .config()
                .timeout_global(Some(budget))
                .timeout_connect(Some(connect))
                .build();
            for (key, value) in headers {
                req = req.header(*key, *value);
            }
            req.send(payload)
        }
        ("POST", None) => {
            let mut req = agent
                .post(url)
                .config()
                .timeout_global(Some(budget))
                .timeout_connect(Some(connect))
                .build();
            for (key, value) in headers {
                req = req.header(*key, *value);
            }
            req.send_empty()
        }
        _ => {
            let mut req = agent
                .get(url)
                .config()
                .timeout_global(Some(budget))
                .timeout_connect(Some(connect))
                .build();
            for (key, value) in headers {
                req = req.header(*key, *value);
            }
            req.call()
        }
    };
    let mut response = reply.map_err(request_issue)?;
    let status = response.status().as_u16();
    let resp_headers = response
        .headers()
        .iter()
        .filter_map(|(k, v)| Some((k.as_str().to_owned(), v.to_str().ok()?.to_owned())))
        .collect();
    let text = response
        .body_mut()
        .with_config()
        .limit(MAX_HTTP_RESPONSE_BYTES as u64)
        .read_to_string()
        .map_err(request_issue)?;
    Ok(HttpResponse {
        status,
        headers: resp_headers,
        body: text,
    })
}

pub(crate) fn request_issue(error: ureq::Error) -> ProbeIssue {
    match error {
        ureq::Error::StatusCode(status) => ProbeIssue::Http(status),
        ureq::Error::Timeout(_) => ProbeIssue::Timeout,
        ureq::Error::BodyExceedsLimit(_) => ProbeIssue::ResponseTooLarge,
        ureq::Error::Io(io) => ProbeIssue::from_io(io),
        _ => ProbeIssue::Transport,
    }
}

/// Reusable HTTP endpoint configuration backed by a pooled `ureq::Agent`.
pub(crate) struct Endpoint {
    pub url: Option<String>,
    pub host: Option<String>,
    pub api_key: Option<String>,
    pub allow_remote_auth: bool,
    pub(crate) agent: ureq::Agent,
    pub(crate) poll: Cell<PollContext>,
    pub(crate) ollama_shown: RefCell<crate::providers::native::ShownModels>,
}

impl Default for Endpoint {
    fn default() -> Self {
        Self {
            url: None,
            host: None,
            api_key: None,
            allow_remote_auth: false,
            agent: pooled_agent(),
            poll: Cell::new(PollContext::default()),
            ollama_shown: RefCell::default(),
        }
    }
}

impl Endpoint {
    /// Run `f` with a derived `PollContext` (e.g., per-port share).
    pub(crate) fn with_poll<T>(&self, next: PollContext, f: impl FnOnce() -> T) -> T {
        scoped_poll(&self.poll, next, f)
    }

    /// The endpoint from environment variables, falling back to `config.json`.
    pub fn from_config(config: &crate::config::Config) -> Self {
        let env_url = env::var("MLXTOP_PROVIDER_URL")
            .ok()
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty());
        let url = env_url.or_else(|| config.provider_url().map(str::to_owned));
        let host = if url.is_none() {
            config.provider_host().map(str::to_owned)
        } else {
            None
        };
        Self {
            url,
            host,
            api_key: env::var("MLXTOP_PROVIDER_API_KEY")
                .ok()
                .filter(|key| !key.trim().is_empty())
                .or_else(|| config.api_key()),
            allow_remote_auth: env::var("MLXTOP_ALLOW_REMOTE_AUTH").is_ok_and(|value| value == "1")
                || config.allow_remote_auth(),
            agent: pooled_agent(),
            poll: Cell::new(PollContext::default()),
            ollama_shown: RefCell::default(),
        }
    }

    /// Whether the server runs on another machine, so its load is not this
    /// machine's hardware.
    pub fn is_remote(&self) -> bool {
        !self.host_is(is_local_host)
    }

    /// Credentials go only to loopback unless remote authentication is
    /// allowed, even to a server on another of this machine's addresses.
    fn off_loopback(&self) -> bool {
        !self.host_is(is_loopback_host)
    }

    /// `test` of the configured URL or host; true with neither (the default
    /// is loopback) or a URL that does not parse.
    fn host_is(&self, test: fn(&str) -> bool) -> bool {
        if let Some(url) = self.url.as_deref() {
            return url
                .parse::<ureq::http::Uri>()
                .ok()
                .and_then(|uri| uri.host().map(test))
                .unwrap_or(true);
        }
        self.host.as_deref().map(test).unwrap_or(true)
    }

    pub fn base_url(&self, port: u16) -> Result<String, ProbeIssue> {
        let built = match (&self.url, &self.host) {
            (Some(url), _) => url.clone(),
            (None, Some(host)) => {
                let authority = if host.contains(':') && !host.starts_with('[') {
                    format!("[{host}]")
                } else {
                    host.clone()
                };
                format!("http://{authority}:{port}")
            }
            (None, None) => format!("http://127.0.0.1:{port}"),
        };
        let base = built.trim_end_matches('/');
        crate::runtime_diagnostics::safe_endpoint(base).ok_or(ProbeIssue::InvalidEndpoint)
    }

    pub fn get(&self, port: u16, path: &str) -> Result<String, ProbeIssue> {
        let body = self.request(port, path, None)?;
        if path == crate::providers::native::OLLAMA_RUNNING {
            // The poll asks only for the models Ollama runs; what each one is
            // comes from `/api/show`, asked here on the same endpoint and
            // cached on this endpoint instance (no thread-local state).
            crate::providers::native::ShownModels::learn(&self.ollama_shown, self, port, &body);
        }
        Ok(body)
    }

    /// A GET, or with `json` a POST of that body; refused for a route in
    /// [`NEVER_ASKED`].
    pub fn request(&self, port: u16, path: &str, json: Option<&str>) -> Result<String, ProbeIssue> {
        if never_asked(path) {
            return Err(ProbeIssue::InvalidEndpoint);
        }
        let base = self.base_url(port)?;
        if self.api_key.is_some() && self.off_loopback() && !self.allow_remote_auth {
            return Err(ProbeIssue::RemoteAuthBlocked);
        }
        let authorization = match &self.api_key {
            Some(key) if key.is_empty() || key.chars().any(char::is_control) => {
                return Err(ProbeIssue::InvalidCredential)
            }
            key => key.as_ref().map(|key| format!("Bearer {key}")),
        };
        let mut headers: Vec<(&str, &str)> = Vec::new();
        if let Some(value) = &authorization {
            headers.push(("Authorization", value.as_str()));
        }
        let method = if json.is_some() {
            headers.push(("Content-Type", "application/json"));
            "POST"
        } else {
            "GET"
        };
        let url = format!("{base}{path}");
        let response = execute_url(&self.agent, &url, method, &headers, json, self.poll.get())?;
        if response.status != 200 {
            return Err(ProbeIssue::Http(response.status));
        }
        Ok(response.body)
    }
}

#[cfg(test)]
#[path = "tests/http_client.rs"]
mod tests;
