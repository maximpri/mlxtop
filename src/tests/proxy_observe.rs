// SPDX-License-Identifier: MIT
use super::*;
use serde_json::json;

fn event(value: &Value) -> String {
    format!("data: {value}\n\n")
}

fn chat_stream() -> String {
    [
        event(&json!({"model":"qwen","choices":[{"delta":{"role":"assistant","content":""}}]})),
        event(&json!({"choices":[{"delta":{"content":"Hel"}}]})),
        event(&json!({"choices":[{"delta":{"reasoning_content":"hm"}}]})),
        event(&json!({"choices":[{"delta":{"tool_calls":[{"index":0}]}}]})),
        event(&json!({"choices":[{"delta":{},"finish_reason":"stop"}]})),
        event(
            &json!({"choices":[],"usage":{"prompt_tokens":900,"completion_tokens":3,
            "prompt_tokens_details":{"cached_tokens":800}}}),
        ),
        "data: [DONE]\n\n".to_owned(),
    ]
    .concat()
}

/// Feeds `body` in pieces of `step` bytes; what the client would get.
fn pass(observer: &mut Observer, body: &[u8], step: usize) -> Vec<u8> {
    let mut out = Vec::new();
    for piece in body.chunks(step) {
        out.extend(observer.feed(piece));
    }
    out.extend(observer.finish());
    out
}

#[test]
fn a_chat_stream_is_counted_a_piece_a_token_and_ends_with_the_engines_counts() {
    let body = chat_stream();
    for step in [1, 7, 4096] {
        let mut observer = Observer::new(Format::Events, false);
        let out = pass(&mut observer, body.as_bytes(), step);
        // Nothing was asked of the engine, so nothing is changed.
        assert_eq!(out, body.as_bytes(), "step {step}");
        assert_eq!(observer.pieces, 3, "an empty delta is no token");
        assert_eq!(
            observer.counts,
            Counts {
                tool_call: true,
                prompt: Some(900),
                cached: Some(800),
                output: Some(3),
                seen_visible: true,
                finish_reason: Some("stop".into()),
                model: Some("qwen".into()),
                ..Counts::default()
            }
        );
    }
}

#[test]
fn the_usage_chunk_the_proxy_asked_for_does_not_reach_the_client() {
    let body = chat_stream();
    let usage = body.find("data: {\"choices\":[],").unwrap();
    let done = body.find("data: [DONE]").unwrap();
    let expected = format!("{}{}", &body[..usage], &body[done..]);
    for step in [1, 11, 4096] {
        let mut observer = Observer::new(Format::Events, true);
        assert!(observer.rewrites());
        let out = pass(&mut observer, body.as_bytes(), step);
        assert_eq!(String::from_utf8(out).unwrap(), expected, "step {step}");
        assert_eq!(observer.counts.prompt, Some(900));
    }
    // CRLF events, as some servers write them.
    let crlf = body.replace("\n\n", "\r\n\r\n");
    let mut observer = Observer::new(Format::Events, true);
    let out = String::from_utf8(pass(&mut observer, crlf.as_bytes(), 5)).unwrap();
    assert!(!out.contains("usage") && out.ends_with("data: [DONE]\r\n\r\n"));
    assert_eq!(observer.pieces, 3);
    // Only an event stream is rewritten: a document passes whole.
    assert!(!Observer::new(Format::Document, true).rewrites());
}

#[test]
fn a_chunk_with_usage_and_a_choice_is_the_clients_to_keep() {
    // llama-server ends its last content chunk with usage and timings.
    let last = event(&json!({"choices":[{"delta":{"content":"!"}}],
        "usage":{"prompt_tokens":40,"completion_tokens":9},
        "timings":{"cache_n":32,"predicted_per_second":51.5,"prompt_per_second":900.0}}));
    let mut observer = Observer::new(Format::Events, true);
    assert_eq!(pass(&mut observer, last.as_bytes(), 3), last.as_bytes());
    assert_eq!(observer.counts.cached, Some(32));
    assert_eq!(observer.counts.output_tps, Some(51.5));
    assert_eq!(observer.counts.prompt_tps, Some(900.0));
}

#[test]
fn ollamas_lines_give_tokens_then_counts_and_durations() {
    let body = [
        json!({"model":"llama3","message":{"role":"assistant","content":"Hi"},"done":false}),
        json!({"model":"llama3","message":{"role":"assistant","content":"","thinking":"so"},"done":false}),
        json!({"model":"llama3","message":{"role":"assistant","content":""},"done":false}),
        json!({"model":"llama3","message":{"role":"assistant","content":""},"done":true,
            "prompt_eval_count":1000,"prompt_eval_cached_count":600,
            "prompt_eval_duration":2_000_000_000u64,"eval_count":50,
            "eval_duration":1_000_000_000u64,"load_duration":3_500_000_000u64}),
    ]
    .map(|line| format!("{line}\n"))
    .concat();
    let mut observer = Observer::new(Format::Lines, true);
    assert!(
        !observer.rewrites(),
        "only an event stream has a usage chunk"
    );
    assert_eq!(pass(&mut observer, body.as_bytes(), 9), body.as_bytes());
    assert_eq!(observer.pieces, 2);
    assert_eq!(
        observer.counts,
        Counts {
            prompt: Some(1000),
            cached: Some(600),
            output: Some(50),
            output_tps: Some(50.0),
            // 400 tokens computed in 2 s.
            prompt_tps: Some(200.0),
            load_ms: Some(3500),
            seen_visible: true,
            model: Some("llama3".into()),
            ..Counts::default()
        }
    );
    // `/api/generate` puts the text in `response`; a last line without a
    // newline still counts.
    let generate = format!(
        "{}\n{}",
        json!({"response":"a","done":false}),
        json!({"response":"","done":true,"prompt_eval_count":7,"eval_count":1})
    );
    let mut observer = Observer::new(Format::Lines, false);
    pass(&mut observer, generate.as_bytes(), 4);
    assert_eq!((observer.pieces, observer.counts.prompt), (1, Some(7)));
    assert_eq!(observer.counts.output_tps, None, "no duration, no speed");
}

#[test]
fn anthropic_events_count_cached_tokens_into_the_prompt() {
    let body = [
        (
            "message_start",
            json!({"type":"message_start","message":{"model":"m","usage":
            {"input_tokens":20,"cache_read_input_tokens":500,"cache_creation_input_tokens":80,
             "output_tokens":1}}}),
        ),
        (
            "content_block_delta",
            json!({"type":"content_block_delta","delta":{"type":"text_delta","text":"a"}}),
        ),
        (
            "content_block_delta",
            json!({"type":"content_block_delta","delta":{"type":"text_delta","text":"b"}}),
        ),
        (
            "message_delta",
            json!({"type":"message_delta","usage":{"output_tokens":12}}),
        ),
        ("message_stop", json!({"type":"message_stop"})),
    ]
    .map(|(name, data)| format!("event: {name}\ndata: {data}\n\n"))
    .concat();
    let mut observer = Observer::new(Format::Events, false);
    let mut early = None;
    for piece in body.as_bytes().chunks(64) {
        observer.feed(piece);
        early = early.or(observer.counts.prompt);
    }
    observer.finish();
    assert_eq!(early, Some(600), "known before the first token");
    assert_eq!(observer.pieces, 2);
    assert_eq!(observer.counts.prompt, Some(600));
    assert_eq!(observer.counts.cached, Some(500));
    assert_eq!(observer.counts.output, Some(12));
    assert_eq!(observer.counts.model.as_deref(), Some("m"));
}

#[test]
fn responses_events_and_whole_documents_are_read_too() {
    let body = [
        json!({"type":"response.created","response":{"model":"m2"}}),
        json!({"type":"response.output_text.delta","delta":"x"}),
        json!({"type":"response.output_text.done","text":"x"}),
        json!({"type":"response.completed","response":{"model":"m2","usage":
            {"input_tokens":70,"output_tokens":4,"input_tokens_details":{"cached_tokens":64}}}}),
    ]
    .map(|data| event(&data))
    .concat();
    let mut observer = Observer::new(Format::Events, false);
    pass(&mut observer, body.as_bytes(), 13);
    assert_eq!(observer.pieces, 1);
    assert_eq!(
        (
            observer.counts.prompt,
            observer.counts.cached,
            observer.counts.output
        ),
        (Some(70), Some(64), Some(4))
    );

    // A response that does not stream is read once it is whole.
    let document = json!({"model":"lm","choices":[{"message":{"content":"hello"}}],
        "usage":{"prompt_tokens":11,"completion_tokens":2,"tokens_per_second":33.0}})
    .to_string();
    let mut observer = Observer::new(Format::Document, false);
    assert_eq!(
        pass(&mut observer, document.as_bytes(), 10),
        document.as_bytes()
    );
    assert_eq!(observer.pieces, 0, "nothing streamed");
    assert_eq!(observer.counts.prompt, Some(11));
    assert_eq!(observer.counts.output_tps, Some(33.0));
    assert_eq!(observer.counts.model.as_deref(), Some("lm"));
}

#[test]
fn what_cannot_be_read_passes_through_untouched() {
    // Not JSON, not UTF-8, another content type: all go on as they came.
    let junk =
        b"data: not json\n\n\xff\xfe\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"a\"}}]}\n\n";
    let mut observer = Observer::new(Format::Events, true);
    assert_eq!(pass(&mut observer, junk, 5), junk);
    assert_eq!(observer.pieces, 1);
    let mut observer = Observer::new(Format::Opaque, true);
    assert_eq!(pass(&mut observer, b"\x00\x01", 1), b"\x00\x01");
    // An "event" that never ends is not held for ever.
    let endless = vec![b'a'; EVENT_LIMIT + 10];
    let mut observer = Observer::new(Format::Events, true);
    let mut out = observer.feed(&endless);
    out.extend(observer.feed(b"tail\n\n"));
    out.extend(observer.finish());
    assert_eq!(out.len(), endless.len() + 6);
    assert!(!observer.rewrites());
    // A document past the limit is passed and not parsed.
    let mut observer = Observer::new(Format::Document, false);
    let big = vec![b' '; BODY_LIMIT / 2 + 1];
    assert_eq!(observer.feed(&big).len(), big.len());
    assert_eq!(observer.feed(&big).len(), big.len());
    assert!(observer.finish().is_empty());
    assert_eq!(observer.counts, Counts::default());
    // A model name is kept printable and short.
    let mut counts = Counts::default();
    counts.note(&json!({"model": format!("a\u{7}{}", "b".repeat(200))}));
    assert_eq!(counts.model.as_ref().map(String::len), Some(120));
    counts.note(&json!({"model": ""}));
    assert_eq!(counts.model.as_ref().map(String::len), Some(120));
}

#[test]
fn usage_is_asked_of_a_streaming_openai_request_and_nothing_else_changes() {
    let body = br#" {"model":"m","stream":true,"messages":[{"role":"user","content":"{z} a"}]}"#;
    let asking = with_usage("/v1/chat/completions?x=1", body).unwrap();
    assert_eq!(
        String::from_utf8(asking.clone()).unwrap(),
        r#" {"stream_options":{"include_usage":true},"model":"m","stream":true,"messages":[{"role":"user","content":"{z} a"}]}"#
    );
    let parsed: Value = serde_json::from_slice(&asking).unwrap();
    assert_eq!(parsed["stream_options"]["include_usage"], json!(true));
    assert!(with_usage("/v1/completions", body).is_some());
    for (path, body) in [
        // Not streaming, already has its options, not OpenAI's shape, not JSON.
        ("/v1/chat/completions", r#"{"model":"m","stream":false}"#),
        ("/v1/chat/completions", r#"{"model":"m"}"#),
        (
            "/v1/chat/completions",
            r#"{"stream":true,"stream_options":{}}"#,
        ),
        ("/api/chat", r#"{"model":"m","stream":true}"#),
        ("/v1/messages", r#"{"model":"m","stream":true}"#),
        ("/v1/chat/completions", r#"[{"stream":true}]"#),
        ("/v1/chat/completions", "stream"),
    ] {
        assert_eq!(with_usage(path, body.as_bytes()), None, "{path} {body}");
    }
    assert_eq!(request_model(body).as_deref(), Some("m"));
    assert_eq!(request_model(br#"{"model":""}"#), None);
    assert_eq!(request_model(br#"{"model":7}"#), None);
    assert_eq!(request_model(b"{"), None);
}

#[test]
fn completions_are_measured_and_everything_else_passes() {
    for path in [
        "/v1/chat/completions",
        "/v1/completions?a=b",
        "/v1/responses",
        "/v1/messages",
        "/api/chat",
        "/api/generate",
        "/inference/v1/chat/completions",
    ] {
        assert!(measured("POST", path), "{path}");
        assert!(!measured("GET", path), "{path}");
    }
    for path in ["/v1/models", "/api/ps", "/api/pull", "/v1/embeddings"] {
        assert!(!measured("POST", path), "{path}");
    }
    assert_eq!(
        Format::of("text/event-stream; charset=utf-8"),
        Format::Events
    );
    assert_eq!(Format::of("application/x-ndjson"), Format::Lines);
    assert_eq!(Format::of("Application/JSON"), Format::Document);
    assert_eq!(Format::of("text/html"), Format::Opaque);
    assert_eq!(Format::of(""), Format::Opaque);
}

#[test]
fn extracts_reasoning_tokens_visible_flag_and_finish_reason() {
    let mut counts = Counts::default();
    assert!(counts.note(&serde_json::json!({
        "choices": [{"delta": {"reasoning_content": "hmm"}, "finish_reason": null}]
    })));
    assert!(!counts.seen_visible);
    assert!(counts.note(&serde_json::json!({
        "choices": [{"delta": {"content": "42"}, "finish_reason": null}]
    })));
    assert!(counts.seen_visible);
    // A trailing empty/finish_reason chunk must not clear `seen_visible`.
    assert!(!counts.note(&serde_json::json!({
        "choices": [{"delta": {}, "finish_reason": "length"}],
        "usage": {
            "prompt_tokens": 100,
            "completion_tokens": 50,
            "completion_tokens_details": {"reasoning_tokens": 35}
        }
    })));
    assert!(counts.seen_visible);
    assert_eq!(counts.reasoning_tokens, Some(35));
    assert_eq!(counts.finish_reason.as_deref(), Some("length"));
}

#[test]
fn lm_studio_native_chat_reads_counts_without_changing_the_payload() {
    assert!(measured("POST", "/api/v1/chat?stream=true"));
    assert!(!measured("GET", "/api/v1/chat"));
    let result = json!({"model_instance_id":"qwen","output":[{"type":"message","content":"hello"}],
        "stats":{"input_tokens":329,"total_output_tokens":268,"reasoning_output_tokens":5,
        "tokens_per_second":32.8,"time_to_first_token_seconds":0.781,"model_load_time_seconds":0.25}});
    let msgs = [
        event(&json!({"type":"chat.start","model_instance_id":"qwen"})),
        event(&json!({"type":"reasoning.delta","content":"private"})),
        event(&json!({"type":"message.delta","content":"hello"})),
        event(&json!({"type":"chat.end","result":result})),
    ]
    .concat();
    for (format, body) in [
        (Format::Document, result.to_string()),
        (Format::Events, msgs),
    ] {
        let mut observer = Observer::new(format, false);
        assert_eq!(pass(&mut observer, body.as_bytes(), 1), body.as_bytes());
        assert_eq!(observer.counts.model.as_deref(), Some("qwen"));
        assert_eq!(observer.counts.prompt, Some(329));
        assert_eq!(observer.counts.output, Some(268));
        assert_eq!(observer.counts.reasoning_tokens, Some(5));
        assert_eq!(observer.counts.output_tps, Some(32.8));
        assert_eq!(observer.counts.load_ms, Some(250));
        assert_eq!(observer.counts.first_token_ms, Some(781));
    }
    let mut counts = Counts::default();
    assert!(counts.note(&json!({"type":"reasoning.delta","content":"x"})));
    assert!(!counts.seen_visible);
    assert!(!counts.note(&json!({"type":"message.delta","content":""})));
    assert!(counts.note(&json!({"type":"message.delta","content":"y"})));
    assert!(counts.seen_visible);
}

#[test]
fn overlapping_native_tool_calls_measure_union_and_failures() {
    let mut counts = Counts::default();
    for kind in ["tool_call.start", "tool_call.start", "tool_call.success"] {
        counts.note(&json!({"type":kind}));
    }
    assert!(counts.tool_span_ms.is_none());
    counts.note(&json!({"type":"tool_call.failure"}));
    assert!(counts.tool_failed && counts.tool_span_ms.is_some() && counts.tool_call);
}

fn request_model(body: &[u8]) -> Option<String> {
    model_of(&serde_json::from_slice::<Value>(body).ok()?)
}
