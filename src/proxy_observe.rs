// SPDX-License-Identifier: MIT
//! What a response passing through `mlxtop proxy` says about its request:
//! tokens as they stream, and the engine's own counts when it ends. Counts
//! and timings only are kept; no prompt and no output text ever is.
//!
//! Four response shapes are read, by what the JSON holds, not by the path:
//! OpenAI chat and completion chunks (`choices`, `usage`, llama-server's
//! `timings`), Ollama's lines (`message`, `response`, `done`), Anthropic
//! message events (`message_start`, `content_block_delta`, `message_delta`)
//! and OpenAI Responses events (`response.*.delta`, `response.completed`).
use serde_json::Value;

/// The most of a response that is not a stream kept to read its counts
/// from; a longer one passes through unread.
const BODY_LIMIT: usize = 8 * 1024 * 1024;
/// The most of a stream held while waiting for the end of an event or line.
const EVENT_LIMIT: usize = 4 * 1024 * 1024;

/// How a response body is framed for reading.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Format {
    /// Server-sent events: `data: {…}` and a blank line.
    Events,
    /// One JSON document a line (Ollama's stream).
    Lines,
    /// One JSON document.
    Document,
    /// Not read.
    Opaque,
}

impl Format {
    pub(crate) fn of(content_type: &str) -> Self {
        let kind = content_type
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        match kind.as_str() {
            "text/event-stream" => Self::Events,
            "application/x-ndjson" | "application/jsonl" | "application/x-jsonlines" => Self::Lines,
            "application/json" => Self::Document,
            _ => Self::Opaque,
        }
    }
}

/// The engine's counts for one request, as far as its response gave them.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Counts {
    pub(crate) tool_call: bool,
    pub(crate) tool_span_ms: Option<u64>,
    pub(crate) tool_started: Option<std::time::Instant>,
    pub(crate) tool_depth: u32,
    pub(crate) tool_failed: bool,
    /// Every prompt token, cached ones included.
    pub(crate) prompt: Option<u64>,
    pub(crate) cached: Option<u64>,
    pub(crate) output: Option<u64>,
    /// Output tokens a second, by the engine's own clock.
    pub(crate) output_tps: Option<f64>,
    /// Prompt tokens a second over the tokens the engine computed.
    pub(crate) prompt_tps: Option<f64>,
    /// Milliseconds the request waited for the model to load.
    pub(crate) load_ms: Option<u64>,
    /// Server-reported first token when a non-streaming response gives it.
    pub(crate) first_token_ms: Option<u64>,
    /// Reasoning/thinking tokens inside `output`, when reported by the engine.
    pub(crate) reasoning_tokens: Option<u64>,
    /// Monotonic latch: true once any visible (non-reasoning) output chunk has
    /// arrived for this request, so trailing empty/`finish_reason` chunks in the
    /// same TCP read can never clear it.
    pub(crate) seen_visible: bool,
    /// Why generation stopped (`"stop"`, `"length"`, `"tool_calls"`, etc.).
    pub(crate) finish_reason: Option<String>,
    pub(crate) model: Option<String>,
}

fn count(value: &Value, path: &[&str]) -> Option<u64> {
    path.iter()
        .try_fold(value, |value, key| value.get(key))?
        .as_u64()
}

fn rate(value: &Value, key: &str) -> Option<f64> {
    value
        .get(key)?
        .as_f64()
        .filter(|rate| rate.is_finite() && *rate > 0.0)
}

fn has_text(value: Option<&Value>) -> bool {
    match value {
        Some(Value::String(text)) => !text.is_empty(),
        Some(Value::Array(items)) => !items.is_empty(),
        _ => false,
    }
}

impl Counts {
    /// Takes what one JSON document of the response says. Returns whether
    /// it carried output (a token, or a few) to the client.
    pub(crate) fn note(&mut self, value: &Value) -> bool {
        let kind = value.get("type").and_then(Value::as_str).unwrap_or("");
        match kind {
            "tool_call.start" => {
                if self.tool_depth == 0 {
                    self.tool_started = Some(std::time::Instant::now());
                }
                self.tool_depth = self.tool_depth.saturating_add(1);
            }
            "tool_call.success" | "tool_call.failure" => {
                self.tool_failed |= kind.ends_with("failure");
                self.tool_depth = self.tool_depth.saturating_sub(1);
                if self.tool_depth == 0 {
                    if let Some(start) = self.tool_started.take() {
                        self.tool_span_ms = Some(
                            self.tool_span_ms
                                .unwrap_or_default()
                                .saturating_add(start.elapsed().as_millis() as u64),
                        );
                    }
                }
            }
            _ => {}
        }
        // Anthropic's and the Responses API's events wrap their subject.
        let subject = value
            .get("message")
            .filter(|_| kind == "message_start")
            .or_else(|| value.get("response").filter(|inner| inner.is_object()))
            .or_else(|| value.get("result").filter(|_| kind == "chat.end"))
            .unwrap_or(value);
        if let Some(model) = subject
            .get("model")
            .or_else(|| subject.get("model_instance_id"))
            .or_else(|| value.get("model"))
            .and_then(Value::as_str)
        {
            let model: String = model
                .chars()
                .filter(|c| !c.is_control())
                .take(120)
                .collect();
            if !model.is_empty() {
                self.model = Some(model);
            }
        }
        if let Some(usage) = subject
            .get("usage")
            .or_else(|| value.get("usage"))
            .filter(|usage| usage.is_object())
        {
            self.usage(usage);
        }
        // LM Studio returns the same result as a document and inside
        // chat.end. Do not count this replay of all output as another delta.
        if let Some(stats) = subject
            .get("stats")
            .filter(|_| subject.get("model_instance_id").is_some())
        {
            let ms = |key: &str| {
                let n = stats.get(key)?.as_f64()? * 1000.0;
                (n.is_finite() && n >= 0.0 && n < u64::MAX as f64).then_some(n.round() as u64)
            };
            self.prompt = count(stats, &["input_tokens"]).or(self.prompt);
            self.output = count(stats, &["total_output_tokens"]).or(self.output);
            self.reasoning_tokens =
                count(stats, &["reasoning_output_tokens"]).or(self.reasoning_tokens);
            self.output_tps = rate(stats, "tokens_per_second").or(self.output_tps);
            self.first_token_ms = ms("time_to_first_token_seconds");
            self.load_ms = ms("model_load_time_seconds").or(self.load_ms);
        }
        if kind == "model_load.end" {
            self.load_ms = rate(value, "load_time_seconds").map(|n| (n * 1000.0).round() as u64);
        }
        if let Some(timings) = value.get("timings").filter(|timings| timings.is_object()) {
            self.cached = self.cached.or_else(|| count(timings, &["cache_n"]));
            self.output_tps = rate(timings, "predicted_per_second").or(self.output_tps);
            self.prompt_tps = rate(timings, "prompt_per_second").or(self.prompt_tps);
        }
        if value.get("done").and_then(Value::as_bool) == Some(true) {
            self.ollama(value);
        }
        let choice = value.get("choices").and_then(|choices| choices.get(0));
        let delta = choice.and_then(|choice| choice.get("delta"));
        let finish = choice
            .and_then(|c| c.get("finish_reason"))
            .or_else(|| value.get("delta").and_then(|d| d.get("stop_reason")))
            .or_else(|| value.get("done_reason"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty());
        if let Some(reason) = finish {
            self.finish_reason = Some(
                reason
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(32)
                    .collect(),
            );
        }
        self.tool_call |= delta.is_some_and(|d| d["tool_calls"].is_array())
            || value["message"]["tool_calls"].is_array()
            || value["content_block"]["type"] == "tool_use"
            || kind.contains("function_call")
            || kind.starts_with("tool_call.")
            || finish == Some("tool_calls");
        let openai_visible = ["content", "tool_calls"]
            .iter()
            .any(|key| has_text(delta.and_then(|delta| delta.get(key))))
            || has_text(choice.and_then(|choice| choice.get("text")));
        let openai_reasoning = ["reasoning_content", "reasoning"]
            .iter()
            .any(|key| has_text(delta.and_then(|delta| delta.get(key))));
        let openai = openai_visible || openai_reasoning;
        let message = value.get("message");
        let ollama_visible = value.get("done").is_some()
            && (has_text(message.and_then(|m| m.get("content")))
                || has_text(value.get("response")));
        let ollama_reasoning = value.get("done").is_some()
            && (has_text(message.and_then(|m| m.get("thinking")))
                || has_text(value.get("thinking")));
        let ollama = ollama_visible || ollama_reasoning;
        let event = kind == "content_block_delta"
            || (kind.starts_with("response.") && kind.ends_with(".delta"));
        let event_visible = event
            && !value
                .get("delta")
                .and_then(|d| d.get("type"))
                .and_then(Value::as_str)
                .is_some_and(|t| t == "thinking_delta")
            && !kind.contains("reasoning");
        let lm_delta =
            matches!(kind, "message.delta" | "reasoning.delta") && has_text(value.get("content"));
        self.seen_visible |= openai_visible
            || ollama_visible
            || event_visible
            || (lm_delta && kind == "message.delta");
        openai || ollama || event || lm_delta
    }

    fn usage(&mut self, usage: &Value) {
        let cached = count(usage, &["prompt_tokens_details", "cached_tokens"])
            .or_else(|| count(usage, &["input_tokens_details", "cached_tokens"]))
            .or_else(|| count(usage, &["cached_tokens"]));
        // Anthropic counts cached tokens beside `input_tokens`, not in them.
        let read = count(usage, &["cache_read_input_tokens"]);
        let written = count(usage, &["cache_creation_input_tokens"]);
        let beside = read.unwrap_or(0).saturating_add(written.unwrap_or(0));
        if let Some(prompt) =
            count(usage, &["prompt_tokens"]).or_else(|| count(usage, &["input_tokens"]))
        {
            self.prompt = Some(prompt.saturating_add(beside));
        }
        self.cached = cached.or(read).or(self.cached);
        self.output = count(usage, &["completion_tokens"])
            .or_else(|| count(usage, &["output_tokens"]))
            .or(self.output);
        self.reasoning_tokens = count(usage, &["completion_tokens_details", "reasoning_tokens"])
            .or_else(|| count(usage, &["output_tokens_details", "reasoning_tokens"]))
            .or(self.reasoning_tokens);
        self.output_tps = rate(usage, "tokens_per_second").or(self.output_tps);
    }

    /// Ollama's last line: counts, and durations in nanoseconds.
    fn ollama(&mut self, last: &Value) {
        let nanos = |key: &str| count(last, &[key]).filter(|nanos| *nanos > 0);
        self.prompt = count(last, &["prompt_eval_count"]).or(self.prompt);
        self.cached = count(last, &["prompt_eval_cached_count"]).or(self.cached);
        self.output = count(last, &["eval_count"]).or(self.output);
        if let Some((tokens, nanos)) = self.output.zip(nanos("eval_duration")) {
            self.output_tps = Some(tokens as f64 / nanos as f64 * 1e9);
        }
        if let Some((prompt, nanos)) = self.prompt.zip(nanos("prompt_eval_duration")) {
            let computed = prompt.saturating_sub(self.cached.unwrap_or(0));
            self.prompt_tps = Some(computed as f64 / nanos as f64 * 1e9).filter(|tps| *tps > 0.0);
        }
        self.load_ms = nanos("load_duration").map(|nanos| nanos / 1_000_000);
    }
}

/// A usage-only chunk of an OpenAI stream: the one a server adds when the
/// request asks for `stream_options.include_usage`.
fn usage_only(value: &Value) -> bool {
    value.get("usage").is_some_and(Value::is_object)
        && value
            .get("choices")
            .and_then(Value::as_array)
            .is_some_and(Vec::is_empty)
}

/// Reads a response body as it passes: `feed` takes what arrived from the
/// engine and gives what goes on to the client.
pub(crate) struct Observer {
    format: Format,
    /// Drop the stream's usage-only chunk: the proxy asked for it, the
    /// client did not, so the client sees the stream it would have seen.
    strip_usage: bool,
    held: Vec<u8>,
    pub(crate) counts: Counts,
    /// Pieces of the stream that carried output.
    pub(crate) pieces: u64,
}

impl Observer {
    pub(crate) fn new(format: Format, strip_usage: bool) -> Self {
        Self {
            format,
            strip_usage: strip_usage && format == Format::Events,
            held: Vec::new(),
            counts: Counts::default(),
            pieces: 0,
        }
    }

    /// Whether what goes to the client can differ from what arrived.
    pub(crate) fn rewrites(&self) -> bool {
        self.strip_usage
    }

    /// Takes `bytes` of the body and returns what to send on. A stream is
    /// read an event or a line at a time; only with `strip_usage` is
    /// anything held back, and then only until its event ends.
    pub(crate) fn feed(&mut self, bytes: &[u8]) -> Vec<u8> {
        match self.format {
            Format::Opaque => return bytes.to_vec(),
            Format::Document => {
                if self.held.len() + bytes.len() <= BODY_LIMIT {
                    self.held.extend_from_slice(bytes);
                } else {
                    self.held.clear();
                    self.format = Format::Opaque;
                }
                return bytes.to_vec();
            }
            Format::Events | Format::Lines => {}
        }
        self.held.extend_from_slice(bytes);
        let mut out = Vec::new();
        while let Some((end, next)) = self.boundary() {
            let unit: Vec<u8> = self.held.drain(..next).collect();
            let keep = self.unit(&unit[..end]);
            if self.strip_usage && keep {
                out.extend_from_slice(&unit);
            }
        }
        if self.held.len() > EVENT_LIMIT {
            // Not a stream of events after all: stop reading, keep passing.
            if self.strip_usage {
                out.append(&mut self.held);
            }
            self.held.clear();
            self.format = Format::Opaque;
            self.strip_usage = false;
        }
        if self.strip_usage {
            out
        } else {
            bytes.to_vec()
        }
    }

    /// The end of the body: what was still held, for the client.
    pub(crate) fn finish(&mut self) -> Vec<u8> {
        let held = std::mem::take(&mut self.held);
        match self.format {
            Format::Document => {
                if let Ok(value) = serde_json::from_slice::<Value>(&held) {
                    self.counts.note(&value);
                }
                Vec::new()
            }
            Format::Events | Format::Lines => {
                let keep = self.unit(&held);
                if self.strip_usage && keep {
                    held
                } else {
                    Vec::new()
                }
            }
            Format::Opaque => Vec::new(),
        }
    }

    /// Where the first whole event or line in `held` ends, and where the
    /// next begins.
    fn boundary(&self) -> Option<(usize, usize)> {
        let held = &self.held;
        match self.format {
            Format::Lines => held
                .iter()
                .position(|byte| *byte == b'\n')
                .map(|at| (at, at + 1)),
            _ => (0..held.len()).find_map(|at| {
                if held[at..].starts_with(b"\n\n") {
                    Some((at, at + 2))
                } else if held[at..].starts_with(b"\r\n\r\n") {
                    Some((at, at + 4))
                } else {
                    None
                }
            }),
        }
    }

    /// Reads one event or line; whether the client is to get it.
    fn unit(&mut self, unit: &[u8]) -> bool {
        let Ok(text) = std::str::from_utf8(unit) else {
            return true;
        };
        let document = match self.format {
            Format::Lines => text.trim().to_owned(),
            _ => text
                .lines()
                .filter_map(|line| line.strip_prefix("data:"))
                .map(str::trim_start)
                .collect::<Vec<_>>()
                .join("\n"),
        };
        let Ok(value) = serde_json::from_str::<Value>(&document) else {
            return true;
        };
        if self.counts.note(&value) {
            self.pieces += 1;
        }
        !(self.strip_usage && usage_only(&value))
    }
}

/// A request body with `stream_options.include_usage` added, when it is an
/// OpenAI chat or completion request that streams and sets no stream
/// options: without it most servers end a stream with no counts. The field
/// is written in after the opening brace and the rest is left byte for
/// byte, so the engine reads the same prompt. `None` when the body is to go
/// on as it came.
pub(crate) fn with_usage(path: &str, body: &[u8]) -> Option<Vec<u8>> {
    let path = path.split('?').next().unwrap_or(path);
    if !(path.ends_with("/chat/completions") || path.ends_with("/completions")) {
        return None;
    }
    let value: Value = serde_json::from_slice(body).ok()?;
    let request = value.as_object()?;
    if request.get("stream").and_then(Value::as_bool) != Some(true)
        || request.contains_key("stream_options")
    {
        return None;
    }
    let open = body.iter().position(|byte| *byte == b'{')?;
    let mut asking = body[..=open].to_vec();
    asking.extend_from_slice(br#""stream_options":{"include_usage":true},"#);
    asking.extend_from_slice(&body[open + 1..]);
    Some(asking)
}

/// The model a request body names.
#[cfg(test)]
pub(crate) fn request_model(body: &[u8]) -> Option<String> {
    model_of(&serde_json::from_slice::<Value>(body).ok()?)
}
pub(crate) fn model_of(value: &Value) -> Option<String> {
    let model: String = value
        .get("model")?
        .as_str()?
        .chars()
        .filter(|c| !c.is_control())
        .take(120)
        .collect();
    (!model.is_empty()).then_some(model)
}

/// Whether `method path` is a request for a completion, the kind the proxy
/// measures. Everything else passes through unread.
pub(crate) fn measured(method: &str, path: &str) -> bool {
    let path = path.split('?').next().unwrap_or(path);
    method == "POST"
        && [
            "/chat/completions",
            "/completions",
            "/responses",
            "/messages",
            "/api/chat",
            "/api/v1/chat",
            "/api/generate",
        ]
        .iter()
        .any(|end| path.ends_with(end))
}

#[cfg(test)]
#[path = "tests/proxy_observe.rs"]
mod tests;
