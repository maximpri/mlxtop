use crate::test_support::*;
// SPDX-License-Identifier: MIT
use super::*;

fn record(provider: &str, usage: Value) -> Value {
    json!({"provider": provider, "request_id": "req-1", "model": "test-model",
        "observed_at": 1700000000_u64, "usage": usage})
}

#[test]
fn llama_sums_active_slots_without_inventing_missing_output() {
    let mut slots = json!([
        {"is_processing":true,"next_token":{"n_decoded":12}},
        {"is_processing":true,"next_token":{"n_decoded":8}},
        {"is_processing":false,"next_token":{"n_decoded":999}}
    ]);
    let result = llama::parse_llama_slots(&slots).unwrap();
    assert_eq!(result.active_requests, Some(2));
    assert_eq!(result.output_tokens, Some(20));
    let sample = Sample {
        llm_output_tokens: result.output_tokens,
        ..Sample::default()
    };
    assert_eq!(llm_context_tokens(&sample), None);
    slots[1]["next_token"] = json!({});
    assert_eq!(
        llama::parse_llama_slots(&slots).unwrap().output_tokens,
        None
    );
}

fn llama_metric(text: &str, name: &str) -> Option<f64> {
    crate::prometheus::Metrics::parse(text).sum(name)
}

fn llama_metric_count(text: &str, name: &str) -> Option<u64> {
    crate::prometheus::Metrics::parse(text).count(name)
}

fn merge_llama(slots: Option<LlmTelemetry>, text: Option<&str>) -> Option<LlmTelemetry> {
    let parsed = text.map(crate::prometheus::Metrics::parse);
    llama::merge_llama_metrics_parsed(slots, parsed.as_ref())
}

#[test]
fn llama_metrics_work_without_slots_and_keep_average_rates() {
    let metrics = "# TYPE llamacpp:requests_processing gauge\nllamacpp:requests_processing 2\nllamacpp:requests_deferred 3\nllamacpp:predicted_tokens_seconds 24.5\nllamacpp:prompt_tokens_seconds 100\n";
    let result = merge_llama(None, Some(metrics)).unwrap();
    assert_eq!(result.active_requests, Some(2));
    assert_eq!(result.waiting_requests, Some(3));
    assert_eq!(result.generation_tps, Some(24.5));
    assert_eq!(result.prefill_tps, Some(100.0));
    assert!(!result.generation_tps_live);
    assert!(!result.prefill_tps_live);
    assert_eq!(result.prompt_tokens, None);
    assert!(merge_llama(None, Some("<html>disabled</html>")).is_none());
    assert_eq!(llama_metric_count("count 1.5", "count"), None);
    assert_eq!(llama_metric_count("count -1", "count"), None);
    assert_eq!(llama_metric_count("count +Inf", "count"), None);
    let idle = llama::parse_llama_slots(&json!([]));
    assert_eq!(merge_llama(idle, None).unwrap().active_requests, Some(0));
}

#[test]
fn response_usage_and_incomplete_ollama_chunks() {
    let usage = parse_usage(&record(
        "LocalAI",
        json!({"input_tokens":50,
        "output_tokens":4,"input_tokens_details":{"cached_tokens":20}}),
    ))
    .unwrap();
    assert_eq!(usage.output_tokens, Some(4));
    assert_eq!(usage.requests[0].cached, Some(20));
    let mut streaming = record("Ollama", json!({"prompt_eval_count":50}));
    streaming["done"] = json!(false);
    assert!(parse_usage(&streaming).is_none());
}

#[test]
fn usage_file_supplements_live_slots_and_filters_other_providers() {
    let path = env::temp_dir().join(format!("mlxtop-mixed-{}.jsonl", std::process::id()));
    let llama = record(
        "llama-server",
        json!({"prompt_tokens":400,"completion_tokens":30}),
    );
    let mut ollama = record("ollama", json!({"prompt_eval_count":999}));
    ollama["observed_at"] = json!(1700000001);
    fs::write(&path, format!("{llama}\n{llama}\n{ollama}\n")).unwrap();
    let adapter = Adapter {
        configured: Some("llama.cpp".into()),
        usage_file: Some(path.clone()),
        proxy_folder: None,
        selected: Some("llama.cpp".into()),
        port: None,
        cached: llama::parse_llama_slots(
            &json!([{"is_processing":true,"next_token":{"n_decoded":5}}]),
        ),
        next_poll: Instant::now(),
        backoff: Duration::from_secs(1),
        kobold_uptime: None,
        kobold_session: 0,
        answered: Default::default(),
        llama: LlamaRate::default(),
        endpoint: native::Endpoint::default(),
        metrics: native::MetricsHistory::default(),
        splash: splash::SplashHistory::default(),
        splash_tools: crate::splash_log::ToolLog::in_folder(None),
        diagnostics: Default::default(),
        config_error: None,
        listening: Vec::new(),
        found: Default::default(),
    };
    let result = adapter.with_usage().unwrap();
    assert_eq!(result.source, TelemetrySource::Live);
    assert_eq!(result.active_requests, Some(1));
    assert_eq!(result.output_tokens, Some(5));
    assert_eq!(result.prompt_tokens, None);
    assert_eq!(result.requests.len(), 1);
    assert_eq!(result.requests[0].prompt, 400);
    assert!(result.requests[0].completed);
    assert_eq!(read_usage_file(&path, None).unwrap().requests.len(), 1);
    fs::write(&path, "invalid\n").unwrap();
    assert_eq!(adapter.with_usage().unwrap().active_requests, Some(1));
    fs::remove_file(path).unwrap();
}

#[test]
fn llama_http_polls_metrics_even_when_slots_are_disabled() {
    // `/metrics` first, then what the server says of itself, then the slots
    // a request in flight makes worth reading.
    let (port, server) = serve(vec![
        reply(
            "GET /metrics HTTP/1.1",
            200,
            "llamacpp:requests_processing 1\nllamacpp:requests_deferred 2\n",
        ),
        reply("GET /props HTTP/1.1", 404, "{}"),
        reply("GET /v1/models HTTP/1.1", 404, "{}"),
        reply("GET /slots HTTP/1.1", 403, "{}"),
    ]);
    let mut adapter = Adapter {
        configured: None,
        usage_file: None,
        proxy_folder: None,
        selected: Some("llama.cpp".into()),
        port: Some(port),
        cached: None,
        next_poll: Instant::now(),
        backoff: Duration::from_secs(1),
        kobold_uptime: None,
        kobold_session: 0,
        answered: Default::default(),
        llama: LlamaRate::default(),
        endpoint: native::Endpoint::default(),
        metrics: native::MetricsHistory::default(),
        splash: splash::SplashHistory::default(),
        splash_tools: crate::splash_log::ToolLog::in_folder(None),
        diagnostics: Default::default(),
        config_error: None,
        listening: Vec::new(),
        found: Default::default(),
    };
    let result = adapter.poll().unwrap();
    assert_eq!(result.waiting_requests, Some(2));
    server.join().unwrap();
}

#[test]
fn first_token_timing_is_explicit_not_derived_from_provider_durations() {
    let mut value = record(
        "Ollama",
        json!({"prompt_tokens": 100, "prompt_eval_duration": 999999}),
    );
    assert_eq!(parse_usage(&value).unwrap().requests[0].ttft_ms, None);
    value["timings"] = json!({"time_to_first_token_ms": 1250});
    assert_eq!(parse_usage(&value).unwrap().requests[0].ttft_ms, Some(1250));
    value["timings"] = json!({"time_to_first_token_ms": -1});
    assert_eq!(parse_usage(&value).unwrap().requests[0].ttft_ms, None);
}

#[test]
fn response_formats_preserve_full_prompt_and_cache_counts() {
    for provider in [
        "omlx",
        "mlx_lm.server",
        "llama.cpp",
        "koboldcpp",
        "localai",
        "tensorfold",
        "strata",
        "basalt",
        "magnitude",
    ] {
        let telemetry = parse_usage(&record(
            provider,
            json!({
                "prompt_tokens": 10000, "completion_tokens": 12,
                "prompt_tokens_details": {"cached_tokens": 9000}
            }),
        ))
        .unwrap();
        assert_eq!(telemetry.prompt_tokens, Some(10000));
        assert_eq!(telemetry.requests[0].cached, Some(9000));
        assert_eq!(telemetry.source, TelemetrySource::Report);
        assert!(!telemetry.generation_tps_live);
        assert!(telemetry.cache_efficiency.is_none()); // no aggregate/request mixing
    }
    let ollama = parse_usage(&record(
        "Ollama",
        json!({"prompt_eval_count": 800, "eval_count": 42}),
    ))
    .unwrap();
    assert_eq!(ollama.prompt_tokens, Some(800));
    assert_eq!(ollama.output_tokens, Some(42));
    let lmstudio = parse_usage(
        &json!({"provider":"LM Studio", "request_id":"r", "observed_at":1700000000,
        "stats":{"input_tokens":333,"total_output_tokens":22}}),
    )
    .unwrap();
    assert_eq!(lmstudio.prompt_tokens, Some(333));
}

#[test]
fn missing_invalid_and_future_usage_stays_unavailable() {
    for usage in [
        json!({}),
        json!({"prompt_tokens": -1}),
        json!({"prompt_tokens": 1.5}),
        json!({"prompt_tokens":"123"}),
    ] {
        assert!(parse_usage(&record("Ollama", usage)).is_none());
    }
    let mut value = record("mlx-lm", json!({"prompt_tokens":0,"cached_tokens":1}));
    let parsed = parse_usage(&value).unwrap();
    assert_eq!(parsed.prompt_tokens, Some(0));
    assert_eq!(parsed.requests[0].cached, None);
    value["observed_at"] = json!(u64::MAX);
    assert!(parse_usage(&value).is_none());
    value["observed_at"] = json!(1700000000);
    value.as_object_mut().unwrap().remove("request_id");
    assert!(parse_usage(&value).is_none());
}

#[test]
fn omlx_collects_every_model_and_request_without_aggregate_cache() {
    let requests = omlx_requests(&json!({"cache_efficiency":99,"active_models":{"models":[
        {"id":"a","generating":[{"request_id":"1","prompt_tokens":100},{"request_id":"2","prompt_tokens":200}],
         "waiting":[{"request_id":"3","prompt_tokens":0}]},
        {"id":"b","prefilling":[{"request_id":"4","prompt_tokens":300,"cached_tokens":100}]}
    ]}}));
    assert_eq!(requests.len(), 3);
    assert_eq!(requests[1].prompt, 200);
    assert_eq!(requests[0].cached, None);
    assert_eq!(requests[2].cached, Some(100));
}

#[test]
fn output_speeds_belong_to_individual_generating_requests() {
    let requests = omlx_requests(&json!({"avg_generation_tps":99,"active_models":{"models":[
        {"id":"a","generating":[
            {"request_id":"1","prompt_tokens":100,"tokens_per_second":24.5},
            {"request_id":"2","prompt_tokens":200,"tokens_per_second":38.0},
            {"request_id":"3","prompt_tokens":300}],
         "prefilling":[{"request_id":"4","prompt_tokens":400,"speed":800.0}],
         "waiting":[{"request_id":"5","prompt_tokens":500,"tokens_per_second":100.0}]},
        {"id":"b","generating":[{"request_id":"1","prompt_tokens":100,"tokens_per_second":12.0}]}
    ]}}));
    assert_eq!(
        requests
            .iter()
            .map(|request| request.output_tps)
            .collect::<Vec<_>>(),
        [Some(24.5), Some(38.0), None, None, None, Some(12.0)]
    );
    // A prefilling row carries how far its prompt has got.
    assert_eq!(
        requests
            .iter()
            .map(|request| request.prefilled)
            .collect::<Vec<_>>(),
        [None, None, None, None, None, None]
    );
    let prefilling = omlx_requests(&json!({"active_models":{"models":[
        {"id":"a","prefilling":[{"request_id":"9","prompt_tokens":65536,"processed":8192,"total":65535}]}
    ]}}));
    assert_eq!(prefilling[0].prefilled, Some(8192));
    // oMLX counts a prefill over the tokens its prefix cache did not hold:
    // 10k of the 20k new tokens after an 80k cached prefix is 90k of 100k
    // held, which the dashboard shows as half the new work done.
    let cached = omlx_requests(&json!({"active_models":{"models":[
        {"id":"a","prefilling":[{"request_id":"13","prompt_tokens":100000,"cached_tokens":80000,
                                 "processed":10000,"total":19999}]}
    ]}}));
    assert_eq!(cached[0].prompt, 100000);
    assert_eq!(cached[0].cached, Some(80000));
    assert_eq!(cached[0].prefilled, Some(90000));
    // An oMLX that reports `total` alone carries no cached count to add.
    let prefilling = omlx_requests(&json!({"active_models":{"models":[
        {"id":"a","prefilling":[{"request_id":"11","processed":4096,"total":65535,"speed":360.0}]}
    ]}}));
    assert_eq!(prefilling[0].prefilled, Some(4096));
    // Without reading `total` the row would vanish for the whole prefill.
    let prefilling = omlx_requests(&json!({"active_models":{"models":[
        {"id":"a","prefilling":[{"request_id":"11","processed":4096,"total":65535,"speed":360.0}]}
    ]}}));
    assert_eq!(prefilling.len(), 1);
    assert_eq!(prefilling[0].prompt, 65535);
    assert_eq!(prefilling[0].prefilled, Some(4096));
    assert!(!prefilling[0].queued);
    // Older and newer oMLX servers must produce the same row: older builds
    // carry `prompt_tokens` beside `total`, newer ones `total` alone.
    let old_shape = omlx_requests(&json!({"active_models":{"models":[
        {"id":"a","prefilling":[{"request_id":"12","prompt_tokens":14479,"processed":1024,"total":14479}]}
    ]}}));
    let new_shape = omlx_requests(&json!({"active_models":{"models":[
        {"id":"a","prefilling":[{"request_id":"12","processed":1024,"total":14479}]}
    ]}}));
    assert_eq!(old_shape[0].prompt, new_shape[0].prompt);
    assert_eq!(old_shape[0].prefilled, new_shape[0].prefilled);
    // Only the waiting row is queued; running ones are not.
    assert_eq!(
        requests
            .iter()
            .map(|request| request.queued)
            .collect::<Vec<_>>(),
        [false, false, false, false, true, false]
    );
    let distributed = omlx_requests(&json!({"active_models":{"models":[
        omlx_cluster_model(json!([
            cluster_request("a", 100, 30, false),
            cluster_request("b", 200, 0, true)
        ]), 0.5, false)
    ]}}));
    assert_eq!(distributed[0].output_tps, Some(12.0));
    assert_eq!(distributed[1].output_tps, None);
}

#[test]
fn completed_request_speeds_use_decode_timing_and_reject_missing_or_invalid_data() {
    let mut value = record(
        "Ollama",
        json!({"prompt_eval_count":100,"eval_count":80,
        "eval_duration":2_000_000_000_u64,"prompt_eval_duration":1_000_000_000_u64,
        "total_duration":10_000_000_000_u64}),
    );
    let request = parse_usage(&value).unwrap().requests.remove(0);
    assert_eq!(request.output_tps, Some(40.0));
    assert!(request.completed);
    for duration in [json!(0), json!(-1), json!(null), json!("2 seconds")] {
        value["usage"]["eval_duration"] = duration;
        assert_eq!(parse_usage(&value).unwrap().requests[0].output_tps, None);
    }
    value["usage"]["eval_duration"] = json!(1_000_000_000_u64);
    value["usage"]["eval_count"] = json!(0);
    assert_eq!(
        parse_usage(&value).unwrap().requests[0].output_tps,
        Some(0.0)
    );
    let mut value = record(
        "oMLX",
        json!({"prompt_tokens":100,"completion_tokens":80,"avg_generation_tps":99}),
    );
    assert_eq!(parse_usage(&value).unwrap().requests[0].output_tps, None);
    value["timings"] = json!({"output_tokens_per_second":32.5});
    assert_eq!(
        parse_usage(&value).unwrap().requests[0].output_tps,
        Some(32.5)
    );
    value["timings"] = json!({"output_tokens_per_second":-1});
    assert_eq!(parse_usage(&value).unwrap().requests[0].output_tps, None);
    // llama-server's own completion timings, written as the client received
    // them, whatever runtime sent them: Splash and proxies send the same shape.
    value["timings"] = json!({"predicted_per_second":41.5, "cache_n":60});
    let request = parse_usage(&value).unwrap().requests.remove(0);
    assert_eq!(request.output_tps, Some(41.5));
    assert_eq!(request.cached, Some(60));
    let mut value = record(
        "llama.cpp",
        json!({"prompt_tokens":100,"completion_tokens":80}),
    );
    value["timings"] = json!({"predicted_per_second":41.5, "cache_n":60});
    let request = parse_usage(&value).unwrap().requests.remove(0);
    assert_eq!(request.output_tps, Some(41.5));
    assert_eq!(request.cached, Some(60));
    value["timings"] = json!({"predicted_per_second":41.5, "cache_n":600});
    assert_eq!(
        parse_usage(&value).unwrap().requests[0].cached,
        None,
        "more cached than prompted is not believed"
    );
}

/// An oMLX 0.7 distributed model as `_build_active_models_data` renders it:
/// one synthetic `rank0` row beside rank zero's per-request metrics.
fn omlx_cluster_model(running: Value, age_seconds: f64, stale: bool) -> Value {
    let last = running.as_array().and_then(|r| r.last()).cloned();
    json!({"id":"dist","active_requests":running.as_array().map_or(0, Vec::len),
        "waiting_requests":0,"prefilling":[],
        "generating":[{"request_id":"rank0","generated_tokens":9,"prompt_tokens":500,
            "tokens_per_second":12.0}],
        "cluster":{"deployment_id":"d1","live":{"age_seconds":age_seconds,"stale":stale,
            "metrics":{"scope":"end_to_end_pipeline","active_requests":2,
                "aggregate_decode_tps":0.4,"active_request_metrics":running,
                "active_request_metrics_truncated":0,"last_request":last}}}})
}

fn cluster_request(id: &str, prompt: u64, completion: u64, prefilling: bool) -> Value {
    json!({"status":"running","request_id":id,"prompt_tokens":prompt,"cached_tokens":100,
        "completion_tokens":completion,"decode_tps":if prefilling { 0.0 } else { 12.0 },
        "prefill_progress":{"active":prefilling,"processed":64,"total":prompt,"speed":80.0}})
}

#[test]
fn omlx_cluster_rows_use_rank_zero_request_ids() {
    let model = omlx_cluster_model(
        json!([
            cluster_request("chatcmpl-a", 500, 9, false),
            cluster_request("chatcmpl-b", 700, 0, true)
        ]),
        2.0,
        false,
    );
    let rows = omlx_model_requests(&model);
    assert_eq!(rows.len(), 2, "the synthetic row is replaced, not added");
    assert_eq!(rows[0].id.as_deref(), Some("chatcmpl-a"));
    assert_eq!(rows[0].phase, OmlxPhase::Generating);
    assert_eq!(rows[0].rate, Some(12.0));
    assert_eq!(rows[1].phase, OmlxPhase::Prefilling);
    assert_eq!(rows[1].rate, Some(80.0));
    assert_eq!(rows[1].age, Some(Duration::from_secs(2)));

    let before = SystemTime::now();
    let requests = omlx_requests(&json!({"active_models":{"models":[model]}}));
    assert_eq!(requests.len(), 2);
    assert!(requests.iter().all(|request| request.id != "rank0"));
    assert_eq!(requests[1].cached, Some(100));
    // Rank zero's marker age, not the poll time, dates the observation.
    assert!(requests[0].observed_at.unwrap() <= before - Duration::from_secs(1));
}

#[test]
fn successive_omlx_cluster_requests_stay_distinct() {
    let mut history = request_history::History::default();
    for id in ["chatcmpl-1", "chatcmpl-2"] {
        let model = omlx_cluster_model(json!([cluster_request(id, 500, 9, false)]), 0.5, false);
        history.observe(&omlx_requests(&json!({"active_models":{"models":[model]}})));
    }
    assert_eq!(history.len(), 2);
}

#[test]
fn omlx_cluster_placeholder_falls_back_to_last_running_request() {
    let mut model = omlx_cluster_model(
        json!([cluster_request("chatcmpl-a", 500, 9, false)]),
        0.5,
        false,
    );
    let metrics = &mut model["cluster"]["live"]["metrics"];
    metrics
        .as_object_mut()
        .unwrap()
        .remove("active_request_metrics");
    let rows = omlx_model_requests(&model);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id.as_deref(), Some("chatcmpl-a"));
    assert_eq!(rows[0].rate, Some(12.0));

    // Without any identity the row still counts as work, not as history.
    model["cluster"]["live"]["metrics"]["last_request"]["status"] = json!("completed");
    assert_eq!(omlx_model_requests(&model)[0].id, None);
    assert!(omlx_requests(&json!({"active_models":{"models":[model]}})).is_empty());
}

#[test]
fn stale_omlx_cluster_metrics_are_ignored() {
    let model = omlx_cluster_model(
        json!([cluster_request("chatcmpl-a", 500, 9, false)]),
        30.0,
        true,
    );
    let rows = omlx_model_requests(&model);
    // Stale metrics add no requests and give the placeholder no identity.
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, None);
    assert_eq!(rows[0].age, None);
}

#[test]
fn journal_deduplicates_polling_but_preserves_equal_sized_requests() {
    let mut seen = VecDeque::new();
    let mut request = parse_usage(&record("Ollama", json!({"prompt_tokens":10})))
        .unwrap()
        .requests
        .remove(0);
    assert!(new_request_summary(&mut seen, &request).is_some());
    assert!(new_request_summary(&mut seen, &request).is_none());
    request.id = "req-2".into();
    assert!(new_request_summary(&mut seen, &request).is_some());
    for n in 0..600 {
        request.id = n.to_string();
        new_request_summary(&mut seen, &request);
    }
    assert_eq!(seen.len(), 512);
}

#[test]
fn kobold_last_result_never_becomes_a_live_rate() {
    let result = parse_kobold(
        &json!({"total_gens":2,"last_input_count":1000,"last_token_count":20,
        "last_eval_speed":30,"last_process_speed":500,"idle":0,"queue":2}),
    )
    .unwrap();
    assert_eq!(result.prompt_tokens, Some(1000));
    assert_eq!(result.waiting_requests, Some(2));
    assert_eq!(result.source, TelemetrySource::Report);
    assert_eq!(result.status.as_deref(), Some("last result"));
    assert!(!result.generation_tps_live);
    assert_eq!(
        parse_kobold(&json!({"total_gens":0,"last_input_count":0}))
            .unwrap()
            .prompt_tokens,
        None
    );
    assert!(parse_kobold(&json!({"status":"ok"})).is_none());
}

#[test]
fn kobold_restart_does_not_reuse_request_identity() {
    let mut adapter = Adapter {
        configured: None,
        usage_file: None,
        proxy_folder: None,
        selected: Some("KoboldCpp".into()),
        port: None,
        cached: None,
        next_poll: Instant::now(),
        backoff: Duration::from_secs(1),
        kobold_uptime: None,
        kobold_session: 0,
        answered: Default::default(),
        llama: LlamaRate::default(),
        endpoint: native::Endpoint::default(),
        metrics: native::MetricsHistory::default(),
        splash: splash::SplashHistory::default(),
        splash_tools: crate::splash_log::ToolLog::in_folder(None),
        diagnostics: Default::default(),
        config_error: None,
        listening: Vec::new(),
        found: Default::default(),
    };
    let first = adapter
        .kobold_result(&json!({"total_gens":1,"last_input_count":100,"uptime":500.5}))
        .unwrap();
    let repeated = adapter
        .kobold_result(&json!({"total_gens":1,"last_input_count":100,"uptime":501.5}))
        .unwrap();
    let restarted = adapter
        .kobold_result(&json!({"total_gens":1,"last_input_count":200,"uptime":5.0}))
        .unwrap();
    assert_eq!(first.requests[0].id, repeated.requests[0].id);
    assert_ne!(first.requests[0].id, restarted.requests[0].id);
    assert_eq!(restarted.source, TelemetrySource::Report);
}

#[test]
fn llama_capacity_and_processed_work_are_not_prompt_length() {
    let slots = json!([{"id":0,"id_task":10,"is_processing":true,"n_ctx":65536,
        "timings":{"prompt_n":50},"next_token":{"n_decoded":12}},
        {"id":1,"is_processing":false,"next_token":{"n_decoded":999}}]);
    let result = llama::parse_llama_slots(&slots).unwrap();
    assert_eq!(result.active_requests, Some(1));
    assert_eq!(result.output_tokens, Some(12));
    assert_eq!(result.prompt_tokens, None);
    assert!(llama::parse_llama_slots(&json!([{}])).is_none());
    let idle = llama::parse_llama_slots(&json!([])).unwrap();
    assert_eq!(idle.active_requests, Some(0));
    assert_eq!(idle.output_tokens, None);
    assert_eq!(
        llama_metric(
            "llamacpp:predicted_tokens_seconds 25\n",
            "llamacpp:predicted_tokens_seconds"
        ),
        Some(25.0)
    );
    assert_eq!(llama_metric("rate NaN\n", "rate"), None);
}

#[test]
fn usage_file_ignores_partial_and_bad_records_and_keeps_original_time() {
    let path = env::temp_dir().join(format!(
        "mlxtop-usage-test-{}-{}.jsonl",
        std::process::id(),
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let valid = record("mlx-lm", json!({"prompt_tokens":1024}));
    fs::write(&path, format!("not json\n{valid}\n{{\"partial\":")).unwrap();
    let result = read_usage_file(&path, None).unwrap();
    assert_eq!(result.prompt_tokens, Some(1024));
    assert_eq!(result.requests.len(), 1);
    assert_eq!(
        result.observed_at,
        Some(SystemTime::UNIX_EPOCH + Duration::from_secs(1700000000))
    );
    fs::write(&path, valid.to_string()).unwrap();
    assert!(read_usage_file(&path, None).is_none());
    fs::remove_file(path).unwrap();
}

#[test]
fn provider_switch_drops_cached_counts() {
    let mut adapter = Adapter {
        configured: None,
        usage_file: None,
        proxy_folder: None,
        selected: Some("KoboldCpp".into()),
        // Nothing listens on port 1: the poll fails whatever runs on this
        // machine's Ollama port.
        port: Some(1),
        cached: parse_kobold(&json!({"total_gens":1,"last_input_count":20})),
        next_poll: Instant::now(),
        backoff: Duration::from_secs(30),
        kobold_uptime: None,
        kobold_session: 0,
        answered: Default::default(),
        llama: LlamaRate::default(),
        endpoint: native::Endpoint::default(),
        metrics: native::MetricsHistory::default(),
        splash: splash::SplashHistory::default(),
        splash_tools: crate::splash_log::ToolLog::in_folder(None),
        diagnostics: Default::default(),
        config_error: None,
        listening: Vec::new(),
        found: Default::default(),
    };
    assert!(adapter.selected(Some("Ollama")));
    assert!(adapter.cached.is_none());
    assert!(adapter.poll().is_none());
    assert!(!adapter.selected(Some("oMLX")));
}

#[test]
fn native_poll_uses_get_and_preserves_last_result_age() {
    use std::net::TcpListener;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = thread::spawn(move || {
        for path in ["/api/extra/perf", "/api/v1/model"].repeat(2) {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut bytes = [0; 2048];
            let n = stream.read(&mut bytes).unwrap();
            assert!(
                String::from_utf8_lossy(&bytes[..n]).starts_with(&format!("GET {path} HTTP/1.1"))
            );
            let body = if path == "/api/v1/model" {
                r#"{"result":"koboldcpp/gemma-4-12b-it-Q4_K_M"}"#
            } else {
                r#"{"total_gens":1,"last_input_count":456}"#
            };
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            )
            .unwrap();
        }
    });
    let mut adapter = Adapter {
        configured: Some("KoboldCpp".into()),
        usage_file: None,
        proxy_folder: None,
        selected: Some("KoboldCpp".into()),
        port: Some(port),
        cached: None,
        next_poll: Instant::now(),
        backoff: Duration::from_secs(1),
        kobold_uptime: None,
        kobold_session: 0,
        answered: Default::default(),
        llama: LlamaRate::default(),
        endpoint: native::Endpoint::default(),
        metrics: native::MetricsHistory::default(),
        splash: splash::SplashHistory::default(),
        splash_tools: crate::splash_log::ToolLog::in_folder(None),
        diagnostics: Default::default(),
        config_error: None,
        listening: Vec::new(),
        found: Default::default(),
    };
    let first = adapter.poll().unwrap();
    adapter.next_poll = Instant::now();
    let second = adapter.poll().unwrap();
    assert_eq!(first.prompt_tokens, Some(456));
    assert_eq!(first.model.as_deref(), Some("gemma-4-12b-it-Q4_K_M"));
    assert_eq!(first.requests[0].model, "gemma-4-12b-it-Q4_K_M");
    assert_eq!(first.observed_at, second.observed_at);
    server.join().unwrap();
}

#[test]
fn request_summaries_label_sampled_and_final_output_speeds() {
    let mut request = RequestUsage {
        provider: "oMLX".into(),
        model: "qwen".into(),
        id: "r1".into(),
        prompt: 800,
        cached: None,
        output: Some(64),
        output_tps: Some(41.25),
        completed: false,
        queued: false,
        prefilled: None,
        idle_for: None,
        ttft_ms: None,
        observed_at: None,
        tools: None,
        ..RequestUsage::default()
    };
    assert_eq!(
        request.summary(),
        "observed prompt 800 · out 64 · oMLX · qwen · r1 · output 41.2 tok/s (sampled)"
    );
    request.completed = true;
    request.cached = Some(200);
    request.ttft_ms = Some(310);
    request.output = None;
    assert_eq!(
        request.summary(),
        "reported prompt 800 · out — · oMLX · qwen · r1 · cached 200 · output 41.2 tok/s (request avg) · first token 310 ms (reported)"
    );
}

#[test]
fn identifiers_accept_numbers_and_reject_structures_or_empty_text() {
    assert_eq!(identifier(&json!({"id": 42}), "id").as_deref(), Some("42"));
    assert_eq!(
        identifier(&json!({"id": "a\u{0007}b"}), "id").as_deref(),
        Some("ab")
    );
    assert_eq!(identifier(&json!({"id": {"nested": 1}}), "id"), None);
    assert_eq!(identifier(&json!({"id": "\u{0007}"}), "id"), None);
    assert_eq!(identifier(&json!({}), "id"), None);
    assert_eq!(canonical_provider("vLLM"), Some("vLLM"));
}

#[test]
fn llama_metrics_status_follows_processing_and_deferred_counters() {
    let status = |metrics: &str| merge_llama(None, Some(metrics)).unwrap().status.unwrap();
    assert_eq!(status("llamacpp:requests_processing 0\n"), "idle");
    assert_eq!(
        status("llamacpp:requests_processing 0\nllamacpp:requests_deferred 1\n"),
        "processing"
    );
    assert_eq!(status("llamacpp:requests_processing 2\n"), "processing");
    assert_eq!(
        status("llamacpp:predicted_tokens_seconds 12.5\n"),
        "running"
    );
    assert_eq!(
        llama_metric_count(
            "llamacpp:requests_processing 1.5\n",
            "llamacpp:requests_processing"
        ),
        None
    );
}

#[test]
fn usage_files_skip_a_partial_head_and_reject_non_files() {
    let dir = env::temp_dir().join(format!("mlxtop-usage-tail-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    assert!(
        read_usage_file(&dir, None).is_none(),
        "directories are not usage files"
    );
    assert!(read_usage_file(&dir.join("missing.jsonl"), None).is_none());

    // A file larger than the tail window starts mid-record; that record is
    // skipped and the complete ones after it are kept.
    let path = dir.join("usage.jsonl");
    let filler = "x".repeat(MAX_USAGE_BYTES as usize);
    let valid = record("mlx-lm", json!({"prompt_tokens": 77}));
    fs::write(&path, format!("{filler}\n{valid}\n")).unwrap();
    let result = read_usage_file(&path, None).unwrap();
    assert_eq!(result.prompt_tokens, Some(77));
    // A window that holds only the tail of one huge line has no record.
    fs::write(
        &path,
        format!("{}\n", "y".repeat(2 * MAX_USAGE_BYTES as usize)),
    )
    .unwrap();
    assert!(read_usage_file(&path, None).is_none());
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn future_usage_records_are_ignored() {
    let future = json!({"provider": "mlx-lm", "request_id": "r", "observed_at": u64::MAX / 2,
        "usage": {"prompt_tokens": 1}});
    assert!(parse_usage(&future).is_none());
    let unfinished = json!({"done": false, "provider": "ollama"});
    assert!(parse_usage(&unfinished).is_none());
}

#[test]
fn every_new_adapter_polls_its_native_read_only_endpoint() {
    for (provider, paths) in [
        (
            "Ollama",
            vec![("/api/ps", r#"{"models":[{"name":"test","size_vram":1}]}"#)],
        ),
        (
            "LM Studio",
            vec![(
                "/api/v1/models",
                r#"{"models":[{"loaded_instances":[{"id":"test"}]}]}"#,
            )],
        ),
        (
            "LM Studio",
            vec![
                ("/api/v1/models", "{}"),
                (
                    "/api/v0/models",
                    r#"{"data":[{"id":"test","state":"loaded"}]}"#,
                ),
            ],
        ),
        (
            "LM Studio",
            vec![
                ("/api/v1/models", "{}"),
                ("/api/v0/models", "{}"),
                ("/v1/models", r#"{"data":[{"id":"test"}]}"#),
            ],
        ),
        (
            "mlx-lm",
            vec![("/v1/models", r#"{"data":[{"id":"test"}]}"#)],
        ),
        (
            "LocalAI",
            vec![("/v1/models", r#"{"data":[{"id":"test"}]}"#)],
        ),
        ("Jan", vec![("/v1/models", r#"{"data":[{"id":"test"}]}"#)]),
        (
            "GPT4All",
            vec![("/v1/models", r#"{"data":[{"id":"test"}]}"#)],
        ),
        (
            "TensorFold",
            vec![
                ("/metrics", "tensorfold:requests_running 1\n"),
                ("/v1/models", r#"{"data":[{"id":"local-glm"}]}"#),
            ],
        ),
        (
            "TensorFold",
            vec![
                ("/metrics", "unrelated 1\n"),
                ("/v1/models", r#"{"data":[{"id":"local-glm"}]}"#),
            ],
        ),
        (
            "Strata",
            vec![
                (
                    "/metrics?format=prometheus",
                    "vllm:num_requests_running 1\n",
                ),
                ("/v1/models", r#"{"data":[{"id":"strata-model"}]}"#),
            ],
        ),
        (
            "Basalt",
            vec![
                ("/metrics?format=prometheus", "basalt_requests_running 1\n"),
                ("/v1/models", r#"{"data":[{"id":"basalt-model"}]}"#),
            ],
        ),
        ("vLLM", vec![("/metrics", "vllm:num_requests_running 1\n")]),
        ("SGLang", vec![("/metrics", "sglang:num_running_reqs 1\n")]),
    ] {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            for (path, body) in paths {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let mut data = [0; 4096];
                let n = stream.read(&mut data).unwrap();
                assert!(String::from_utf8_lossy(&data[..n])
                    .starts_with(&format!("GET {path} HTTP/1.1")));
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
        });
        let mut adapter = Adapter {
            configured: Some(provider.into()),
            usage_file: None,
            proxy_folder: None,
            selected: None,
            port: Some(port),
            cached: None,
            next_poll: Instant::now(),
            backoff: Duration::from_secs(1),
            kobold_uptime: None,
            kobold_session: 0,
            answered: Default::default(),
            llama: LlamaRate::default(),
            endpoint: native::Endpoint::default(),
            metrics: native::MetricsHistory::default(),
            splash: splash::SplashHistory::default(),
            splash_tools: crate::splash_log::ToolLog::in_folder(None),
            diagnostics: Default::default(),
            config_error: None,
            listening: Vec::new(),
            found: Default::default(),
        };
        assert!(adapter.selected(Some("oMLX")));
        let result = adapter.poll().unwrap();
        assert_eq!(result.provider.as_deref(), Some(provider));
        if provider == "TensorFold" {
            assert_eq!(result.model.as_deref(), Some("local-glm"));
        }
        assert_eq!(result.source, TelemetrySource::Live);
        let observed = result.observed_at;
        assert_eq!(
            adapter.poll().unwrap().observed_at,
            observed,
            "cached polls retain age"
        );
        server.join().unwrap();
        adapter.next_poll = Instant::now();
        assert_eq!(
            adapter.poll().unwrap().observed_at,
            observed,
            "connection failure retains age"
        );
        assert_eq!(adapter.backoff, Duration::from_secs(2));
    }
}

#[test]
fn lm_native_usage_preserves_decode_and_explicit_first_token_timing() {
    let mut record = record(
        "lmstudio",
        json!({"input_tokens":40,"total_output_tokens":10,
        "tokens_per_second":25.0,"time_to_first_token_seconds":0.25}),
    );
    let result = parse_usage(&record).unwrap();
    assert_eq!(result.requests[0].output_tps, Some(25.0));
    assert_eq!(result.requests[0].ttft_ms, Some(250));
    assert!(!result.generation_tps_live);
    record["usage"]["time_to_first_token_seconds"] = json!(-1);
    assert_eq!(parse_usage(&record).unwrap().requests[0].ttft_ms, None);
}

fn diagnostic_adapter(provider: &str, port: u16) -> Adapter {
    Adapter {
        configured: Some(provider.into()),
        selected: None,
        usage_file: None,
        proxy_folder: None,
        port: Some(port),
        cached: None,
        next_poll: Instant::now(),
        backoff: Duration::from_secs(1),
        kobold_uptime: None,
        kobold_session: 0,
        answered: Default::default(),
        llama: LlamaRate::default(),
        endpoint: native::Endpoint::default(),
        metrics: native::MetricsHistory::default(),
        splash: splash::SplashHistory::default(),
        splash_tools: crate::splash_log::ToolLog::in_folder(None),
        diagnostics: Default::default(),
        config_error: None,
        listening: Vec::new(),
        found: Default::default(),
    }
}

#[test]
fn runtime_report_distinguishes_auth_schema_and_optional_endpoint_failures() {
    use crate::runtime_diagnostics::ProbeIssue;
    for (status, body, issue) in [
        (401, "{}", ProbeIssue::Http(401)),
        (200, "not json", ProbeIssue::InvalidResponse),
        (200, "{}", ProbeIssue::InvalidResponse),
    ] {
        let (port, server) = serve(vec![reply("GET /api/ps", status, body)]);
        let mut adapter = diagnostic_adapter("ollama", port);
        assert!(adapter.selected(None));
        assert!(adapter.poll().is_none());
        let report = adapter.report();
        assert!(report.failed());
        assert!(report.probes.iter().any(|p| p.issue == Some(issue.clone())));
        server.join().unwrap();
    }
    // GPT4All has no API key: its 401 means the local API server is off, not
    // that a key was refused.
    let (port, server) = serve(vec![reply("GET /v1/models", 401, "")]);
    let mut adapter = diagnostic_adapter("gpt4all", port);
    assert!(adapter.selected(None));
    assert!(adapter.poll().is_none());
    let report = adapter.report();
    assert!(report
        .probes
        .iter()
        .any(|p| p.issue == Some(ProbeIssue::ApiServerOff)));
    assert_eq!(report.key_need(), None);
    assert!(ProbeIssue::ApiServerOff
        .to_string()
        .contains("Enable Local API Server"));
    server.join().unwrap();
    // An idle llama-server is not asked for its slots; what it does not
    // describe is an optional endpoint missing, not a failure.
    let (port, server) = serve(vec![
        reply("GET /metrics", 200, "llamacpp:requests_processing 0\n"),
        reply("GET /props", 404, "{}"),
        reply("GET /v1/models", 404, "{}"),
    ]);
    let mut adapter = diagnostic_adapter("llama.cpp", port);
    adapter.selected(None);
    assert!(adapter.poll().is_some());
    let report = adapter.report();
    assert!(report.connected && !report.failed());
    assert!(report.status().contains("partial"));
    assert!(!report.probes.iter().any(|probe| probe.path == "/slots"));
    server.join().unwrap();
}

#[test]
fn legacy_fallback_is_connected_and_invalid_selection_never_polls() {
    use crate::runtime_diagnostics::ProbeIssue;
    let (port, server) = serve(vec![
        reply("GET /api/v1/models", 404, "{}"),
        reply("GET /api/v0/models", 200, r#"{"data":[]}"#),
    ]);
    let mut adapter = diagnostic_adapter("lmstudio", port);
    adapter.selected(None);
    assert!(adapter.poll().is_some());
    assert!(adapter.report().connected);
    assert!(adapter
        .report()
        .probes
        .iter()
        .any(|p| p.path == "/api/v0/models" && p.issue.is_none()));
    server.join().unwrap();
    let mut adapter = diagnostic_adapter("unsupported", 1);
    adapter.selected(None);
    assert!(adapter.poll().is_none());
    assert_eq!(
        adapter.report().probes[0].issue,
        Some(ProbeIssue::InvalidProvider)
    );
    let mut adapter = diagnostic_adapter("ollama", 1);
    adapter.selected(None);
    adapter.config_error = Some(ProbeIssue::InvalidPort);
    assert!(adapter.poll().is_none());
    assert_eq!(
        adapter.report().probes[0].issue,
        Some(ProbeIssue::InvalidPort)
    );
}

#[test]
fn recorder_only_reports_usage_without_claiming_an_api_connection() {
    let dir = TempDir::new("recorder-only-diagnostics");
    let usage = record("ollama", json!({"prompt_eval_count":50}));
    let path = dir.write("usage.jsonl", &format!("{usage}\n"));
    let mut adapter = diagnostic_adapter("ollama", 1);
    adapter.configured = None;
    adapter.usage_file = Some(path.clone());
    assert!(adapter.selected(None));
    assert!(adapter.poll().is_some());
    let report = adapter.report();
    assert_eq!(report.provider.as_deref(), Some("Ollama"));
    assert_eq!(report.status(), "Usage recorder only");
    assert!(!report.failed() && !report.connected);
    assert!(report.attempted_at.is_none() && report.endpoint.is_empty());
    assert!(report.probes.is_empty());
    fs::write(path, "invalid\n").unwrap();
    assert!(adapter.poll().is_none());
    assert!(adapter.report().usage.contains("no valid"));
    assert!(!adapter.report().failed());
}

#[test]
fn mlx_serve_stops_asking_for_metrics_json_after_a_404_until_restart() {
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let paths = Arc::new(Mutex::new(Vec::<String>::new()));
    let start = Arc::new(Mutex::new(1_700_000_000_u64));
    let (log, boot) = (paths.clone(), start.clone());
    let server = thread::spawn(move || {
        while let Ok((mut stream, _)) = listener.accept() {
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut bytes = [0; 2048];
            let n = stream.read(&mut bytes).unwrap_or(0);
            let request = String::from_utf8_lossy(&bytes[..n]).to_string();
            let Some(path) = request.split_whitespace().nth(1).map(str::to_owned) else {
                break;
            };
            log.lock().unwrap().push(path.clone());
            let (status, body) = if path == "/metrics" {
                ("200 OK", format!("vllm:num_requests_running 1\nvllm:num_requests_waiting 0\nmlx_serve:process_start_time_seconds {}\n", boot.lock().unwrap()))
            } else {
                ("404 Not Found", String::new())
            };
            write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
    });
    let mut adapter = Adapter {
        configured: Some("mlx-serve".into()),
        usage_file: None,
        proxy_folder: None,
        selected: Some("mlx-serve".into()),
        port: Some(port),
        cached: None,
        next_poll: Instant::now(),
        backoff: Duration::from_secs(1),
        kobold_uptime: None,
        kobold_session: 0,
        answered: Default::default(),
        llama: LlamaRate::default(),
        endpoint: native::Endpoint::default(),
        metrics: native::MetricsHistory::default(),
        splash: splash::SplashHistory::default(),
        splash_tools: crate::splash_log::ToolLog::in_folder(None),
        diagnostics: Default::default(),
        config_error: None,
        listening: Vec::new(),
        found: Default::default(),
    };
    for _ in 0..3 {
        adapter.next_poll = Instant::now();
        assert!(adapter.poll().is_some());
    }
    *start.lock().unwrap() += 60; // the server restarted: it may have been upgraded
    adapter.next_poll = Instant::now();
    assert!(adapter.poll().is_some());
    drop(std::net::TcpStream::connect(("127.0.0.1", port)));
    server.join().unwrap();
    let json_requests = paths
        .lock()
        .unwrap()
        .iter()
        .filter(|p| *p == "/metrics.json")
        .count();
    assert_eq!(
        json_requests,
        2,
        "one probe, then one more after the restart: {:?}",
        paths.lock().unwrap()
    );
}

#[test]
fn llama_slots_read_next_token_as_an_object_or_a_list() {
    let object = json!([{"id":0,"id_task":7,"is_processing":true,"next_token":{"n_decoded":40}}]);
    let list = json!([{"id":0,"id_task":7,"is_processing":true,"next_token":[{"n_decoded":40}]}]);
    for slots in [&object, &list] {
        assert_eq!(
            llama::parse_llama_slots(slots).unwrap().output_tokens,
            Some(40)
        );
        assert_eq!(llama::llama_progress(slots), Some(vec![(0, 7, 40)]));
    }
    // Idle slots are not running requests; a running slot without a task id
    // cannot be followed between samples.
    let idle = json!([{"id":0,"id_task":7,"is_processing":false,"next_token":[{"n_decoded":40}]}]);
    assert_eq!(llama::llama_progress(&idle), Some(vec![]));
    let untracked = json!([{"id":0,"is_processing":true,"next_token":[{"n_decoded":40}]}]);
    assert_eq!(llama::llama_progress(&untracked), None);
    assert_eq!(llama::llama_progress(&json!({"error":"disabled"})), None);
}

#[test]
fn llama_live_rate_follows_the_same_request_between_samples() {
    let start = Instant::now();
    let at = |ms: u64| start + Duration::from_millis(ms);
    let mut rate = LlamaRate::default();
    assert_eq!(rate.observe(Some(vec![(0, 7, 100)]), at(0)), None);
    assert_eq!(rate.observe(Some(vec![(0, 7, 127)]), at(1000)), Some(27.0));
    // A stalled request reads as zero, not as missing, once it was decoding.
    assert_eq!(rate.observe(Some(vec![(0, 7, 127)]), at(2000)), Some(0.0));
    // A new task in the same slot starts over instead of reading as speed.
    assert_eq!(rate.observe(Some(vec![(0, 8, 400)]), at(3000)), None);
    assert_eq!(rate.observe(Some(vec![(0, 8, 427)]), at(4000)), Some(27.0));
    // Two slots add up; only requests seen in both samples count.
    assert_eq!(
        rate.observe(Some(vec![(0, 8, 437), (1, 9, 5)]), at(5000)),
        Some(10.0)
    );
    assert_eq!(
        rate.observe(Some(vec![(0, 8, 447), (1, 9, 15)]), at(5500)),
        Some(40.0)
    );
}

#[test]
fn llama_live_rate_waits_for_decoding_to_start() {
    let start = Instant::now();
    let at = |ms: u64| start + Duration::from_millis(ms);
    let mut rate = LlamaRate::default();
    // Prefill: the request runs but has no output yet, which is not a stall.
    assert_eq!(rate.observe(Some(vec![(0, 7, 0)]), at(0)), None);
    assert_eq!(rate.observe(Some(vec![(0, 7, 0)]), at(1000)), None);
    // The first sample after prefill also covers prompt time.
    assert_eq!(rate.observe(Some(vec![(0, 7, 12)]), at(2000)), None);
    assert_eq!(rate.observe(Some(vec![(0, 7, 39)]), at(3000)), Some(27.0));
    // A prefilling request beside a decoding one adds nothing.
    assert_eq!(
        rate.observe(Some(vec![(0, 7, 66), (1, 8, 0)]), at(4000)),
        Some(27.0)
    );
    assert_eq!(
        rate.observe(Some(vec![(0, 7, 93), (1, 8, 0)]), at(5000)),
        Some(27.0)
    );
}

#[test]
fn llama_live_rate_resets_on_gaps_and_failed_reads() {
    let start = Instant::now();
    let mut rate = LlamaRate::default();
    rate.observe(Some(vec![(0, 7, 100)]), start);
    // Too far apart to be the current speed.
    assert_eq!(
        rate.observe(Some(vec![(0, 7, 200)]), start + Duration::from_secs(60)),
        None
    );
    // A failed read forgets the baseline.
    assert_eq!(rate.observe(None, start + Duration::from_secs(61)), None);
    assert_eq!(
        rate.observe(Some(vec![(0, 7, 300)]), start + Duration::from_secs(62)),
        None
    );
    // The same instant twice and a counter that went backwards give nothing.
    let same = start + Duration::from_secs(62);
    assert_eq!(rate.observe(Some(vec![(0, 7, 300)]), same), None);
    assert_eq!(
        rate.observe(Some(vec![(0, 7, 10)]), start + Duration::from_secs(63)),
        None
    );
    // Nothing running.
    assert_eq!(
        rate.observe(Some(vec![]), start + Duration::from_secs(64)),
        None
    );
}

#[test]
fn runtimes_with_two_default_ports_use_the_one_that_answered() {
    use crate::runtime_diagnostics::default_ports;
    assert_eq!(default_ports(Some("llama.cpp")), &[9931, 8080]);
    assert_eq!(default_ports(Some("Jan")), &[1337, 6767]);
    assert_eq!(default_ports(Some("Strata")), &[8080, 8095]);
    // sushi serves mlx-serve's API on its own port.
    assert_eq!(default_ports(Some("mlx-serve")), &[11234, 12345]);
    assert!(default_ports(Some("Ollama")).is_empty());
    let mut adapter = diagnostic_adapter("Jan", 1);
    adapter.port = None;
    adapter.answered.set(Some(6767));
    assert_eq!(adapter.answering_port("Jan", "/v1/models"), 6767);
    assert!(adapter.diagnostics.borrow().endpoint.ends_with(":6767"));
    // A port the runtime never uses is not remembered for it.
    adapter.answered.set(Some(5001));
    adapter.endpoint.url = Some("http://127.0.0.1:1".into());
    assert_eq!(
        adapter.answering_port("Jan", "/v1/models"),
        1337,
        "a configured URL is used as given"
    );
    assert_eq!(adapter.answering_port("Ollama", "/api/ps"), 11434);
    let configured = diagnostic_adapter("llama.cpp", 4242);
    assert_eq!(configured.answering_port("llama.cpp", "/health"), 9931);
    adapter.answered.set(Some(1337));
    adapter.configured = None;
    adapter.selected(Some("Ollama"));
    assert_eq!(adapter.answered.get(), None, "a new runtime probes again");
}

#[test]
fn refused_endpoints_retry_within_seconds_and_timed_out_ones_back_off() {
    let mut refused = Duration::from_secs(1);
    let mut timed_out = Duration::from_secs(1);
    for _ in 0..10 {
        refused = next_backoff(refused, false);
        timed_out = next_backoff(timed_out, true);
    }
    assert_eq!(refused, Duration::from_secs(4));
    assert_eq!(timed_out, Duration::from_secs(30));
}

#[test]
fn a_poll_shares_one_deadline_across_its_requests() {
    let endpoint = native::Endpoint::default();
    assert_eq!(
        endpoint.poll.get().budget(Duration::from_secs(2)),
        Some(Duration::from_secs(2))
    );
    endpoint.with_poll(
        crate::http_client::PollContext::with_budget(POLL_BUDGET),
        || {
            let budget = endpoint.poll.get().budget(Duration::from_secs(2)).unwrap();
            assert!(budget <= POLL_BUDGET);
        },
    );
    assert_eq!(
        endpoint.poll.get().budget(Duration::from_secs(2)),
        Some(Duration::from_secs(2))
    );
}

#[test]
fn hung_runtime_costs_one_sample_at_most_the_poll_budget() {
    // A listener that accepts connections and never answers.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let held = std::thread::spawn(move || {
        let mut open = Vec::new();
        listener.set_nonblocking(true).unwrap();
        let until = Instant::now() + Duration::from_secs(6);
        while Instant::now() < until {
            if let Ok((stream, _)) = listener.accept() {
                open.push(stream);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    });
    let mut adapter = Adapter {
        configured: Some("llama.cpp".into()),
        usage_file: None,
        proxy_folder: None,
        selected: Some("llama.cpp".into()),
        port: Some(port),
        cached: None,
        next_poll: Instant::now(),
        backoff: Duration::from_secs(1),
        kobold_uptime: None,
        kobold_session: 0,
        answered: Default::default(),
        llama: LlamaRate::default(),
        endpoint: native::Endpoint::default(),
        metrics: native::MetricsHistory::default(),
        splash: splash::SplashHistory::default(),
        splash_tools: crate::splash_log::ToolLog::in_folder(None),
        diagnostics: Default::default(),
        config_error: None,
        listening: Vec::new(),
        found: Default::default(),
    };
    let started = Instant::now();
    let _ = adapter.poll_with_budget(POLL_BUDGET);
    let first = started.elapsed();
    assert!(
        first < Duration::from_millis(2000),
        "first poll took {first:?}"
    );
    let started = Instant::now();
    let _ = adapter.poll_with_budget(POLL_BUDGET);
    let second = started.elapsed();
    assert!(
        second < Duration::from_millis(100),
        "second poll took {second:?}"
    );
    held.join().unwrap();
}

#[test]
fn a_port_that_answers_with_401_is_kept() {
    let port = first_answering_port_with(
        &[1337, 6767],
        crate::http_client::PollContext::default(),
        |port, _| {
            if port == 1337 {
                Err(ProbeIssue::Transport)
            } else {
                Err(ProbeIssue::Http(401))
            }
        },
    );
    assert_eq!(port, Some(6767));
    assert_eq!(
        first_answering_port_with(
            &[1, 2],
            crate::http_client::PollContext::default(),
            |_, _| Err(ProbeIssue::Timeout),
        ),
        None
    );
}

#[test]
fn llama_average_rates_come_from_counter_deltas_not_the_scrape_window_gauges() {
    let scrape = |predicted: u64, predicted_s: u64, prompt: u64, prompt_s: u64| {
        format!(
            "llamacpp:tokens_predicted_total {predicted}\n\
llamacpp:tokens_predicted_seconds_total {predicted_s}\n\
llamacpp:prompt_tokens_total {prompt}\n\
llamacpp:prompt_seconds_total {prompt_s}\n\
llamacpp:predicted_tokens_seconds 0\n\
llamacpp:prompt_tokens_seconds 0\n"
        )
    };
    let mut rate = LlamaRate::default();
    assert_eq!(
        rate.averages_parsed(&crate::prometheus::Metrics::parse(&scrape(100, 2, 1000, 1))),
        Some((None, None))
    );
    assert_eq!(
        rate.averages_parsed(&crate::prometheus::Metrics::parse(&scrape(300, 6, 3000, 2))),
        Some((Some(50.0), Some(2000.0)))
    );
    // Nothing grew: the last averages hold.
    assert_eq!(
        rate.averages_parsed(&crate::prometheus::Metrics::parse(&scrape(300, 6, 3000, 2))),
        Some((Some(50.0), Some(2000.0)))
    );
    // Without the counters, the gauges are left to their own reading.
    assert_eq!(
        rate.averages_parsed(&crate::prometheus::Metrics::parse(
            "llamacpp:predicted_tokens_seconds 12\n"
        )),
        None
    );
}

#[test]
fn a_sleeping_llama_server_is_never_asked_for_its_slots() {
    use std::net::TcpListener;
    use std::sync::Arc;
    // A llama-server on a loopback port, answering as llama.cpp v1.0.0 does:
    // `/props` and `/metrics` while asleep without waking it, while a
    // `/slots` request wakes it and loads the model again. It counts every
    // path it is asked for.
    struct State {
        sleeping: bool,
        metrics: bool,
        processing: u64,
        asked: Vec<String>,
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let state = Arc::new(Mutex::new(State {
        sleeping: true,
        metrics: false,
        processing: 0,
        asked: Vec::new(),
    }));
    let shared = state.clone();
    let server = thread::spawn(move || {
        while let Ok((mut stream, _)) = listener.accept() {
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut bytes = [0; 2048];
            let n = stream.read(&mut bytes).unwrap_or(0);
            let request = String::from_utf8_lossy(&bytes[..n]).to_string();
            let Some(path) = request.split_whitespace().nth(1).map(str::to_owned) else {
                break;
            };
            let mut state = shared.lock().unwrap();
            state.asked.push(path.clone());
            let (status, body) = match path.as_str() {
                "/metrics" if state.metrics => (
                    "200 OK",
                    format!(
                        "llamacpp:requests_processing {}\nllamacpp:requests_deferred 0\n",
                        state.processing
                    ),
                ),
                "/props" => (
                    "200 OK",
                    json!({"default_generation_settings": {"n_ctx": 4096},
                           "total_slots": 1, "endpoint_slots": true,
                           "build_info": "b8240-4f1e2a7", "is_sleeping": state.sleeping})
                    .to_string(),
                ),
                "/v1/models" => (
                    "200 OK",
                    json!({"object": "list", "data": [{"id": "/models/tiny.gguf",
                           "meta": {"n_params": 494032768_u64, "size": 397808192_u64,
                                    "n_ctx": 4096, "n_ctx_train": 32768}}]})
                    .to_string(),
                ),
                "/slots" => {
                    state.sleeping = false;
                    (
                        "200 OK",
                        json!([{"id": 0, "n_ctx": 4096, "speculative": false,
                                "is_processing": false}])
                        .to_string(),
                    )
                }
                _ => (
                    "501 Not Implemented",
                    r#"{"error":{"code":501,"type":"not_supported_error"}}"#.into(),
                ),
            };
            write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
    });
    let poll = |adapter: &mut Adapter| {
        adapter.next_poll = Instant::now();
        adapter.poll()
    };
    let slot_reads = || {
        state
            .lock()
            .unwrap()
            .asked
            .iter()
            .filter(|path| *path == "/slots")
            .count()
    };
    // Without `--metrics` and asleep: idle and asleep, not a failure, and
    // the server sleeps on.
    let mut adapter = diagnostic_adapter("llama.cpp", port);
    adapter.selected(None);
    for _ in 0..5 {
        let result = poll(&mut adapter).expect("asleep is not a failure");
        assert!(result.llama.asleep);
        assert_eq!(result.status.as_deref(), Some("idle"));
        assert!(!adapter.report().failed());
    }
    assert_eq!(slot_reads(), 0, "{:?}", state.lock().unwrap().asked);
    assert!(state.lock().unwrap().sleeping);
    // With `--metrics`: asleep while nothing is in flight, and its slots are
    // read as soon as a request has woken it.
    state.lock().unwrap().metrics = true;
    let mut adapter = diagnostic_adapter("llama.cpp", port);
    adapter.selected(None);
    for _ in 0..5 {
        assert!(poll(&mut adapter).unwrap().llama.asleep);
    }
    assert_eq!(slot_reads(), 0);
    assert!(state.lock().unwrap().sleeping);
    {
        let mut state = state.lock().unwrap();
        state.sleeping = false;
        state.processing = 1;
    }
    let busy = poll(&mut adapter).unwrap();
    assert!(!busy.llama.asleep);
    assert_eq!(slot_reads(), 1);
    assert_eq!(busy.model.as_deref(), Some("tiny.gguf"));
    drop(std::net::TcpStream::connect(("127.0.0.1", port)));
    server.join().unwrap();
}

/// A chat completion's final reply from llama-server, as
/// server-task.cpp@v1.0.0 `usage_json_oaicompat` and server-common.cpp@v1.0.0
/// `server_slot_stats::to_json` write its counts and `timings` (`draft_n`
/// only when a draft ran), copied into a usage record as a client receives it.
fn llama_server_record(provider: &str) -> Value {
    let mut value = record(
        provider,
        json!({"completion_tokens": 512, "prompt_tokens": 30720, "total_tokens": 31232,
               "prompt_tokens_details": {"cached_tokens": 24576}}),
    );
    value["timings"] = json!({
        "cache_n": 24576, "prompt_n": 6144, "prompt_ms": 7680.0,
        "prompt_per_token_ms": 1.25, "prompt_per_second": 800.0,
        "predicted_n": 512, "predicted_ms": 12800.0,
        "predicted_per_token_ms": 25.0, "predicted_per_second": 40.0,
        "draft_n": 600, "draft_n_accepted": 420
    });
    value
}

#[test]
fn llama_server_timings_give_prefill_speed_whatever_runtime_sent_them() {
    for provider in ["llama.cpp", "splash", "omlx", "tensorfold"] {
        let usage = parse_usage(&llama_server_record(provider)).unwrap();
        let request = &usage.requests[0];
        assert_eq!(request.output_tps, Some(40.0), "{provider}");
        assert_eq!(request.cached, Some(24576), "{provider}");
        assert_eq!(
            usage.request_timings,
            [RequestTiming {
                provider: request.provider.clone(),
                model: "test-model".into(),
                id: "req-1".into(),
                prefill_tps: Some(800.0),
                load_ms: None,
            }],
            "{provider}"
        );
        assert!(usage.request_timings[0].belongs_to(request));
    }
    // The cached count comes from the timings when the usage lacks it.
    let mut value = llama_server_record("splash");
    value["usage"]
        .as_object_mut()
        .unwrap()
        .remove("prompt_tokens_details");
    assert_eq!(parse_usage(&value).unwrap().requests[0].cached, Some(24576));
    // A speed of zero means the server had no time to divide by.
    value["timings"]["prompt_per_second"] = json!(0.0);
    assert!(parse_usage(&value).unwrap().request_timings.is_empty());
    value["timings"]["prompt_per_second"] = json!(-5.0);
    assert!(parse_usage(&value).unwrap().request_timings.is_empty());
    // mlxtop's own recorder field wins.
    value["timings"]["prompt_tokens_per_second"] = json!(640.5);
    assert_eq!(
        parse_usage(&value).unwrap().request_timings[0].prefill_tps,
        Some(640.5)
    );
}

#[test]
fn ollama_reports_prefill_speed_over_uncached_tokens_and_its_model_load() {
    // A final `/api/chat` reply: `api.Metrics` in types.go@v0.40.16, every
    // duration in nanoseconds.
    let value = record(
        "ollama",
        json!({"total_duration": 9_500_000_000_u64, "load_duration": 3_250_000_000_u64,
               "prompt_eval_count": 2048, "prompt_eval_cached_count": 1024,
               "prompt_eval_duration": 2_000_000_000_u64,
               "eval_count": 100, "eval_duration": 4_000_000_000_u64}),
    );
    let usage = parse_usage(&value).unwrap();
    assert_eq!(usage.requests[0].output_tps, Some(25.0));
    let timing = &usage.request_timings[0];
    // 1,024 tokens computed in two seconds; the cached half was not read.
    assert_eq!(timing.prefill_tps, Some(512.0));
    assert_eq!(timing.load_ms, Some(3250));
    // A warm model still reports its few milliseconds of hand-over.
    let mut warm = value.clone();
    warm["usage"]["load_duration"] = json!(12_400_000);
    assert_eq!(
        parse_usage(&warm).unwrap().request_timings[0].load_ms,
        Some(12)
    );
    // A prompt served whole from the cache was not timed; a bad duration
    // is not a duration.
    let mut cached = value.clone();
    cached["usage"]["prompt_eval_cached_count"] = json!(2048);
    assert_eq!(
        parse_usage(&cached).unwrap().request_timings[0].prefill_tps,
        None
    );
    for duration in [json!(0), json!(-1), json!(1.5), json!("2s")] {
        let mut bad = value.clone();
        bad["usage"]["prompt_eval_duration"] = duration.clone();
        bad["usage"]["load_duration"] = duration;
        assert!(parse_usage(&bad).unwrap().request_timings.is_empty());
    }
    // Ollama's names mean nothing from another runtime.
    let mut other = value.clone();
    other["provider"] = json!("mlx-lm");
    assert!(parse_usage(&other).unwrap().request_timings.is_empty());
}

#[test]
fn lm_studio_reports_a_model_load_only_after_one() {
    // A `/api/v1/chat` reply's `stats`: `model_load_time_seconds` is sent
    // only when the model was not already loaded (LM Studio REST chat).
    let mut value = json!({"provider": "lmstudio", "request_id": "r", "observed_at": 1700000000,
        "stats": {"input_tokens": 40, "total_output_tokens": 10, "tokens_per_second": 25.0,
                  "time_to_first_token_seconds": 4.75, "model_load_time_seconds": 4.5}});
    let usage = parse_usage(&value).unwrap();
    assert_eq!(usage.request_timings[0].load_ms, Some(4500));
    assert_eq!(usage.request_timings[0].prefill_tps, None);
    assert_eq!(usage.requests[0].ttft_ms, Some(4750));
    value["stats"]
        .as_object_mut()
        .unwrap()
        .remove("model_load_time_seconds");
    assert!(parse_usage(&value).unwrap().request_timings.is_empty());
    value["stats"]["model_load_time_seconds"] = json!(-1);
    assert!(parse_usage(&value).unwrap().request_timings.is_empty());
    // The recorder's own field, from any runtime.
    let mut recorded = record("mlx-lm", json!({"prompt_tokens": 10}));
    recorded["timings"] = json!({"model_load_ms": 1800});
    assert_eq!(
        parse_usage(&recorded).unwrap().request_timings[0].load_ms,
        Some(1800)
    );
}

/// A streamed chat's final usage, as oMLX v0.8.0rc1 server.py writes it:
/// `Usage` (api/openai_models.py) extended with timings in seconds, its
/// `None` fields left out. A 14,479-token prompt read in full after the
/// model took 6.48 s to load.
fn omlx_usage() -> Value {
    record(
        "omlx",
        json!({"prompt_tokens": 14479, "completion_tokens": 812, "total_tokens": 15291,
               "prompt_tokens_details": {"cached_tokens": 0},
               "completion_tokens_details": {"reasoning_tokens": 0},
               "model_load_duration": 6.48, "time_to_first_token": 55.31,
               "total_time": 61.91, "prompt_eval_duration": 48.62,
               "generation_duration": 6.6, "prompt_tokens_per_second": 297.8,
               "generation_tokens_per_second": 123.03}),
    )
}

#[test]
fn omlx_reports_prefill_speed_over_computed_tokens_and_a_load_over_a_second() {
    let usage = parse_usage(&omlx_usage()).unwrap();
    assert_eq!(
        usage.request_timings,
        [RequestTiming {
            provider: "oMLX".into(),
            model: "test-model".into(),
            id: "req-1".into(),
            // oMLX divides only the tokens it computed by the prefill time.
            prefill_tps: Some(297.8),
            load_ms: Some(6480),
        }]
    );
    assert!(usage.request_timings[0].belongs_to(&usage.requests[0]));
    assert_eq!(usage.requests[0].cached, Some(0));
    // A model already loaded: oMLX leaves out a load under a second.
    let mut warm = omlx_usage();
    warm["usage"]
        .as_object_mut()
        .unwrap()
        .remove("model_load_duration");
    let timing = &parse_usage(&warm).unwrap().request_timings[0];
    assert_eq!((timing.prefill_tps, timing.load_ms), (Some(297.8), None));
    // A prompt served whole from the cache was not timed.
    warm["usage"]["prompt_tokens_per_second"] = json!(0.0);
    assert!(parse_usage(&warm).unwrap().request_timings.is_empty());
    // A bad figure is no figure.
    for bad in [json!(-1.0), json!("6.5s"), json!(null)] {
        let mut value = omlx_usage();
        value["usage"]["model_load_duration"] = bad.clone();
        value["usage"]["prompt_tokens_per_second"] = bad;
        assert!(parse_usage(&value).unwrap().request_timings.is_empty());
    }
    // oMLX's names mean nothing from another runtime.
    let mut other = omlx_usage();
    other["provider"] = json!("mlx-lm");
    assert!(parse_usage(&other).unwrap().request_timings.is_empty());
    // The usage recorder's own fields win.
    let mut recorded = omlx_usage();
    recorded["timings"] = json!({"prompt_tokens_per_second": 310.5, "model_load_ms": 7000});
    let timing = &parse_usage(&recorded).unwrap().request_timings[0];
    assert_eq!(
        (timing.prefill_tps, timing.load_ms),
        (Some(310.5), Some(7000))
    );
}

#[test]
fn usage_files_keep_each_request_s_timing_with_its_last_record() {
    let dir = TempDir::new("usage-timings");
    let mut first = llama_server_record("llama.cpp");
    first["request_id"] = json!("a");
    let mut second = record("llama.cpp", json!({"prompt_tokens": 50}));
    second["request_id"] = json!("b");
    second["observed_at"] = json!(1700000001);
    // `a` written again without its timings: the last record wins.
    let mut again = record("llama.cpp", json!({"prompt_tokens": 30720}));
    again["request_id"] = json!("a");
    again["observed_at"] = json!(1700000002);
    let mut third = llama_server_record("llama.cpp");
    third["request_id"] = json!("c");
    third["observed_at"] = json!(1700000003);
    let path = dir.write(
        "usage.jsonl",
        &format!("{first}\n{second}\n{again}\n{third}\n"),
    );
    let usage = read_usage_file(&path, Some("llama.cpp")).unwrap();
    let ids: Vec<_> = usage.requests.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(ids, ["b", "a", "c"]);
    assert_eq!(usage.request_timings.len(), 1);
    assert_eq!(usage.request_timings[0].id, "c");
    // Beside live slots, the recorder's requests bring their timings.
    let mut adapter = diagnostic_adapter("llama.cpp", 1);
    adapter.selected(None);
    adapter.usage_file = Some(path);
    adapter.cached = llama::parse_llama_slots(&json!([{"is_processing": false}]));
    let merged = adapter.with_usage().unwrap();
    assert_eq!(merged.source, TelemetrySource::Live);
    assert_eq!(merged.requests.len(), 3);
    assert_eq!(merged.request_timings.len(), 1);
}

#[test]
fn splash_on_a_port_of_its_own_is_found_from_its_launchers_record() {
    // `splash serve --port 8080 --api-key …`: the port from Splash's own
    // lock, and its refusal still finds it, so Settings can ask for the key.
    let (port, server) = serve(vec![reply("GET /status", 401, "{}")]);
    let dir = env::temp_dir().join(format!("mlxtop-splash-port-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(format!("serve-{port}.lock")), "{}").unwrap();
    let mut adapter = diagnostic_adapter("splash", 1);
    adapter.port = None;
    adapter.selected = Some("Splash".into());
    assert_eq!(adapter.splash_port_in(Some(&dir)), port);
    assert!(adapter
        .diagnostics
        .borrow()
        .endpoint
        .ends_with(&format!(":{port}")));
    assert_eq!(adapter.answered.get(), Some(port), "remembered");
    server.join().unwrap();
    // Without a record, the default; a configured port is used as given.
    adapter.answered.set(None);
    let empty = dir.join("none");
    assert_eq!(adapter.splash_port_in(Some(&empty)), SPLASH_PORT);
    adapter.port = Some(4242);
    assert_eq!(adapter.splash_port_in(Some(&dir)), SPLASH_PORT);
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_proxys_state_makes_an_engine_that_reports_nothing_live() {
    use crate::proxy::{Active, State};
    let now = SystemTime::now();
    let answering = Active {
        id: "proxy-1-2".into(),
        model: Some("llama3".into()),
        first_token_ms: Some(800),
        pieces: 40,
        per_second: Some(21.5),
        quiet_ms: Some(30),
        prompt: None,
        ..Active::default()
    };
    let waiting = Active {
        id: "proxy-1-3".into(),
        model: Some("llama3".into()),
        prompt: Some(640),
        ..Active::default()
    };
    let state = State {
        provider: "Ollama".into(),
        listen: "127.0.0.1:10064".into(),
        to: "127.0.0.1:11434".into(),
        written_ms: crate::proxy::unix_ms(now),
        active: vec![answering.clone(), waiting.clone()],
        finished: vec![json!({"provider":"Ollama","request_id":"proxy-1-1",
            "observed_at":1_700_000_000u64,"model":"llama3",
            "usage":{"prompt_tokens":900,"completion_tokens":50,
                "prompt_tokens_details":{"cached_tokens":800}},
            "timings":{"output_tokens_per_second":20.0,"prompt_tokens_per_second":300.0,
                "model_load_ms":1500,"time_to_first_token_ms":700}})],
        prompt_tokens_total: Some(2000),
        cached_tokens_total: Some(1500),
        ..State::default()
    };
    let catalogue = native::models("Ollama", &json!({"data":[{"id":"a"},{"id":"b"}]}));
    assert_eq!(
        catalogue.as_ref().unwrap().model.as_deref(),
        Some("2 models · a")
    );

    let live = proxied(catalogue.clone(), &state, now);
    assert_eq!(live.source, TelemetrySource::Live);
    assert_eq!(live.status.as_deref(), Some("generating"));
    // The request names its model; the catalogue only lists what there is.
    assert_eq!(live.model.as_deref(), Some("llama3"));
    assert_eq!(
        (live.generation_tps, live.generation_tps_live),
        (Some(21.5), true)
    );
    assert_eq!(live.active_requests, Some(2));
    // The KV cache chart reads these totals as it does any engine's.
    assert_eq!(
        (live.total_prompt_tokens, live.total_cached_tokens),
        (Some(2000), Some(1500))
    );
    assert_eq!(
        (live.prefix_hit_rate, live.cache_efficiency),
        (Some(75.0), Some(75.0))
    );
    assert_eq!(live.output_tokens, None, "two answers, no one count");
    assert_eq!(
        live.details.as_deref(),
        Some("2 available models · through mlxtop proxy on 127.0.0.1:10064")
    );
    let [done, running, queued] = live.requests.as_slice() else {
        panic!("three requests: {:?}", live.requests);
    };
    assert!(done.completed && !running.completed && !queued.completed);
    assert_eq!(
        (done.prompt, done.cached, done.output),
        (900, Some(800), Some(50))
    );
    assert_eq!((done.output_tps, done.ttft_ms), (Some(20.0), Some(700)));
    assert_eq!(live.request_timings.len(), 1);
    assert_eq!(live.request_timings[0].prefill_tps, Some(300.0));
    assert_eq!(live.request_timings[0].load_ms, Some(1500));
    assert_eq!(
        (running.id.as_str(), running.model.as_str()),
        ("proxy-1-2", "llama3")
    );
    assert_eq!((running.prompt, running.output), (0, Some(40)));
    assert_eq!(
        (running.output_tps, running.ttft_ms),
        (Some(21.5), Some(800))
    );
    assert_eq!(running.idle_for, Some(Duration::from_millis(30)));
    assert_eq!(
        (queued.prompt, queued.output, queued.ttft_ms),
        (640, None, None)
    );
    assert!(
        !queued.queued,
        "waiting for a first token is not known to be a queue"
    );

    // One request, still reading its prompt.
    let one = State {
        active: vec![waiting.clone()],
        ..state.clone()
    };
    let reading = proxied(None, &one, now);
    assert_eq!(reading.provider.as_deref(), Some("Ollama"));
    assert_eq!(reading.status.as_deref(), Some("prefilling"));
    assert_eq!(
        (reading.generation_tps, reading.generation_tps_live),
        (None, false)
    );
    assert_eq!(reading.prompt_tokens, Some(640));
    // One request answering, of a model the catalogue has to name.
    let unnamed = State {
        active: vec![Active {
            model: None,
            ..answering.clone()
        }],
        finished: Vec::new(),
        listen: String::new(),
        ..state.clone()
    };
    let impossible = State {
        cached_tokens_total: Some(2001),
        ..unnamed.clone()
    };
    assert_eq!(proxied(None, &impossible, now).total_prompt_tokens, None);
    let none_read = State {
        prompt_tokens_total: Some(0),
        cached_tokens_total: Some(0),
        ..unnamed.clone()
    };
    assert_eq!(proxied(None, &none_read, now).cache_efficiency, None);
    let named = proxied(catalogue.clone(), &unnamed, now);
    assert_eq!(named.output_tokens, Some(40));
    assert_eq!(named.requests[0].model, "2 models · a");
    assert_eq!(named.details.as_deref(), Some("2 available models"));
    assert_eq!(proxied(None, &unnamed, now).requests[0].model, "unknown");
    // Two models at once: the catalogue's line stays.
    let mut mixed = state.clone();
    mixed.active[1].model = Some("other".into());
    assert_eq!(
        proxied(catalogue.clone(), &mixed, now).model.as_deref(),
        Some("2 models · a")
    );

    // A proxy with nothing passing says the engine is idle.
    let quiet = State {
        active: Vec::new(),
        ..state.clone()
    };
    let idle = proxied(catalogue.clone(), &quiet, now);
    assert_eq!(idle.status.as_deref(), Some("idle"));
    assert_eq!(idle.active_requests, Some(0));
    assert_eq!(idle.model.as_deref(), Some("2 models · a"));
    // An idle proxy only touches its file: that keeps it current.
    let touched = State {
        seen_ms: crate::proxy::unix_ms(now) + 60_000,
        ..quiet.clone()
    };
    let minute = now + Duration::from_secs(61);
    assert_eq!(
        proxied(None, &touched, minute).status.as_deref(),
        Some("idle")
    );
    // A proxy that stopped writing mid-request has nothing running; what
    // finished stays.
    let later = now + Duration::from_secs(6);
    let stale = proxied(catalogue.clone(), &state, later);
    assert_eq!(stale.active_requests, Some(0));
    assert_eq!(stale.status.as_deref(), Some("idle"));
    assert_eq!(stale.requests.len(), 1);
    // One that has gone, or said it stopped, says nothing about now.
    let stopped = State {
        stopped: true,
        ..quiet.clone()
    };
    for (state, at) in [(&quiet, now + Duration::from_secs(16)), (&stopped, now)] {
        let gone = proxied(catalogue.clone(), state, at);
        assert_eq!(gone.status.as_deref(), Some("available"));
        assert_eq!(gone.active_requests, None);
        assert_eq!(gone.details.as_deref(), Some("2 available models"));
        assert_eq!(gone.requests.len(), 1);
    }
    // A request the usage file also recorded is listed once.
    let twice = proxied(Some(stale.clone()), &state, later);
    assert_eq!(twice.requests.len(), 1);

    // The adapter reads the file of the engine it watches, and no other.
    let folder = env::temp_dir().join(format!("mlxtop-proxied-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    state.write(&State::path_in(&folder, "Ollama")).unwrap();
    state.write(&State::path_in(&folder, "Jan")).unwrap();
    state.write(&State::path_in(&folder, "llama.cpp")).unwrap();
    let mut adapter = Adapter::new(None);
    assert_eq!(
        adapter.proxy_folder, None,
        "a test reads no state of this machine"
    );
    adapter.usage_file = None;
    adapter.selected = Some("Ollama".into());
    assert!(adapter.with_usage().is_none());
    adapter.proxy_folder = Some(folder.clone());
    assert_eq!(adapter.with_usage().unwrap().active_requests, Some(2));
    for other in ["Jan", "llama.cpp", "LM Studio"] {
        // Another engine's state under this name, an engine that needs no
        // proxy, and an engine with no proxy running.
        adapter.selected = Some(other.into());
        assert!(adapter.with_usage().is_none(), "{other}");
    }
    let _ = fs::remove_dir_all(&folder);
}

#[test]
fn a_request_seen_through_the_proxy_gets_its_size_when_it_ends() {
    use crate::proxy::{Active, State};
    // The dashboard reads a state a moment after the proxy wrote it, and
    // the request ends between two reads.
    let written = SystemTime::UNIX_EPOCH + Duration::from_millis(1_700_000_000_900);
    let read = written + Duration::from_millis(480);
    let running = State {
        provider: "Ollama".into(),
        written_ms: crate::proxy::unix_ms(written),
        active: vec![Active {
            id: "proxy-1-1".into(),
            model: Some("llama3".into()),
            pieces: 12,
            ..Active::default()
        }],
        ..State::default()
    };
    let ended = State {
        written_ms: crate::proxy::unix_ms(written) + 150,
        active: Vec::new(),
        // Whole seconds alone would put its end before its last sighting.
        finished: vec![json!({"provider":"Ollama","request_id":"proxy-1-1",
            "observed_at":1_700_000_000u64,"finished_ms":1_700_000_001_020u64,
            "model":"llama3","usage":{"prompt_tokens":3100,"completion_tokens":40,
                "prompt_tokens_details":{"cached_tokens":3000}}})],
        ..State::default()
    };
    let sample = |state: &State, now: SystemTime| {
        let telemetry = proxied(None, state, now);
        Sample {
            llm_source: telemetry.source,
            llm_provider: "Ollama".into(),
            llm_observed_at: telemetry.observed_at,
            llm_active_requests: telemetry.active_requests,
            llm_requests: telemetry.requests,
            ..Sample::default()
        }
    };
    let first = sample(&running, read);
    assert_eq!(first.llm_requests[0].observed_at, Some(written));
    let second = sample(&ended, read + Duration::from_secs(1));
    assert_eq!(
        second.llm_requests[0].observed_at,
        Some(SystemTime::UNIX_EPOCH + Duration::from_millis(1_700_000_001_020))
    );
    let mut history = crate::request_history::History::default();
    history.observe_sample(None, &first);
    assert_eq!(history.entries[0].usage.prompt, 0);
    assert_eq!(history.entries[0].conversation, None);
    history.observe_sample(Some(&first), &second);
    assert_eq!(history.len(), 1, "one request, not two");
    let entry = &history.entries[0];
    assert!(entry.usage.completed);
    assert_eq!((entry.usage.prompt, entry.usage.cached), (3100, Some(3000)));
    assert!(
        entry.conversation.is_some(),
        "sized, so it joins a conversation"
    );
    // A record from an older proxy has no millisecond: its second stands.
    let mut old = ended.clone();
    old.finished[0]
        .as_object_mut()
        .unwrap()
        .remove("finished_ms");
    assert_eq!(
        proxied(None, &old, read).requests[0].observed_at,
        Some(SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000))
    );
}

/// Strata's JSON `/metrics` keeps its last 500 finished requests: each
/// becomes a finished request with its cache split and speeds (#92).
#[test]
fn strata_lists_its_finished_requests_in_its_json_metrics() {
    // The entry from the issue, with an id and time.
    let value = json!({"requests": [
        {"id": 7, "time": 1_765_400_000.25, "duration_s": 60.3, "finish": "stop",
         "prompt_tokens": 106_530, "reused": 99_830, "hit_rate": 0.937,
         "output_tokens": 5297, "decode_tok_s": 94.3, "prompt_ms": 4123.5,
         "decode_ms": 56_172.0},
        // No time: when it ended is unknown, so it is left out.
        {"id": 8, "prompt_tokens": 10},
        // More reused than read is not a cache split.
        {"id": 9, "time": 1_765_400_010.0, "prompt_tokens": 10, "reused": 50,
         "model": "own-name"},
    ]});
    let requests: Vec<_> = strata_requests(&value, "Strata", Some("qwen4"))
        .into_iter()
        .map(|finished| {
            (
                finished.requests[0].clone(),
                finished.request_timings.first().cloned(),
            )
        })
        .collect();
    assert_eq!(requests.len(), 2);
    let (first, timing) = &requests[0];
    assert_eq!(first.provider, "Strata");
    assert_eq!(first.model, "qwen4");
    assert_eq!(first.id, "7@1765400000250");
    assert!(first.completed);
    assert_eq!(first.prompt, 106_530);
    assert_eq!(first.cached, Some(99_830));
    assert_eq!(first.output, Some(5297));
    assert_eq!(first.output_tps, Some(94.3));
    assert_eq!(
        first.observed_at,
        Some(SystemTime::UNIX_EPOCH + Duration::from_secs(1_765_400_000))
    );
    // 6,700 tokens read in 4.12 s.
    let read = timing.as_ref().unwrap().prefill_tps.unwrap();
    assert!((read - 6700.0 / 4.1235).abs() < 0.01, "{read}");
    let (second, _) = &requests[1];
    assert_eq!(second.model, "own-name");
    assert_eq!(second.cached, None);
    // No list, or not JSON's shape: nothing.
    assert!(strata_requests(&json!({}), "Strata", None).is_empty());
    assert!(strata_requests(&json!({"requests": 3}), "Strata", None).is_empty());
}

#[test]
fn strata_keeps_its_newest_128_requests() {
    let requests: Vec<Value> = (0..500)
        .map(|n| json!({"id": n, "time": 1_765_400_000 + n, "prompt_tokens": 100}))
        .collect();
    let kept = strata_requests(&json!({ "requests": requests }), "Strata", None);
    assert_eq!(kept.len(), 128);
    assert_eq!(kept[0].requests[0].id, "372@1765400372000");
    assert_eq!(kept[127].requests[0].id, "499@1765400499000");
}

#[test]
fn idle_proxy_retains_truncated_and_error_outcome_counters() {
    let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000);
    let state = crate::proxy::State {
        turn: None,
        provider: "mlx-lm".into(),
        listen: "127.0.0.1:10064".into(),
        to: "http://127.0.0.1:8080".into(),
        written_ms: crate::proxy::unix_ms(now),
        active: Vec::new(),
        finished: Vec::new(),
        prompt_tokens_total: None,
        cached_tokens_total: None,
        truncated_total: 4,
        errors_total: 2,
        http_4xx_total: 1,
        http_5xx_total: 1,
        aborts_total: 3,
        stopped: false,
        seen_ms: 0,
    };
    let result = proxied(None, &state, now);
    assert_eq!(result.status.as_deref(), Some("idle"));
    assert_eq!(result.extras.truncated_total, Some(4));
    assert_eq!(result.extras.errors_total, Some(2));
    assert_eq!(result.extras.aborts_total, Some(3));
    assert_eq!(result.extras.http_4xx_total, Some(1));
    assert_eq!(result.extras.http_5xx_total, Some(1));
    let fresh = crate::proxy::State {
        written_ms: state.written_ms,
        ..Default::default()
    };
    let zero = proxied(None, &fresh, now);
    assert_eq!(zero.extras.http_4xx_total, Some(0));
    assert_eq!(zero.extras.errors_total, Some(0));
    assert_eq!(zero.extras.truncated_total, Some(0));
}

#[test]
fn proxy_plumbs_reasoning_first_visible_and_finish_reason_end_to_end() {
    let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_100);
    let record = json!({
        "provider": "mlx-lm",
        "request_id": "proxy-1-1",
        "observed_at": 1_700_000_090u64,
        "finished_ms": 1_700_000_090_500u64,
        "model": "qwen-thinking",
        "usage": {
            "prompt_tokens": 500,
            "completion_tokens": 200,
            "completion_tokens_details": { "reasoning_tokens": 150 }
        },
        "timings": {
            "time_to_first_token_ms": 120,
            "first_visible_token_ms": 840,
            "finish_reason": "length",
            "output_tokens_per_second": 42.0
        }
    });
    let state = crate::proxy::State {
        turn: None,
        provider: "mlx-lm".into(),
        listen: "127.0.0.1:10064".into(),
        to: "http://127.0.0.1:8080".into(),
        written_ms: crate::proxy::unix_ms(now),
        active: vec![crate::proxy::Active {
            id: "proxy-1-2".into(),
            model: Some("qwen-thinking".into()),
            first_token_ms: Some(90),
            first_visible_token_ms: Some(610),
            pieces: 12,
            per_second: Some(38.0),
            quiet_ms: Some(20),
            prompt: Some(400),
            ..crate::proxy::Active::default()
        }],
        finished: vec![record],
        truncated_total: 1,
        ..crate::proxy::State::default()
    };
    let result = proxied(None, &state, now);
    let finished = result
        .requests
        .iter()
        .find(|r| r.id == "proxy-1-1")
        .expect("finished request");
    assert_eq!(finished.reasoning_tokens, Some(150));
    assert_eq!(finished.first_visible_token_ms, Some(840));
    assert_eq!(finished.finish_reason.as_deref(), Some("length"));
    let active = result
        .requests
        .iter()
        .find(|r| r.id == "proxy-1-2")
        .expect("active request");
    assert_eq!(active.first_visible_token_ms, Some(610));
    assert_eq!(result.extras.truncated_total, Some(1));
}

#[test]
fn ollama_optional_metrics_add_load_without_losing_inventory_or_inventing_speeds() {
    let ps = r#"{"models":[{"name":"local","size_vram":1234,"context_length":8192}]}"#;
    let metrics = "ollama_requests_running 2\nollama_requests_waiting 1\nollama_prompt_tokens_total 500\nollama_cached_tokens_total 250\nollama_completion_tokens_total 100\nollama_time_to_first_token_seconds_bucket{le=\"1\"} 20\nollama_time_to_first_token_seconds_bucket{le=\"+Inf\"} 20\n";
    let later = metrics.replace("total 100", "total 135");
    let (port, server) = serve(vec![
        reply("GET /api/ps", 200, ps),
        reply("GET /metrics", 200, metrics),
        reply("GET /api/ps", 200, ps),
        reply("GET /metrics", 200, &later),
    ]);
    let mut adapter = diagnostic_adapter("ollama", port);
    assert!(adapter.selected(None));
    let first = adapter.poll().unwrap();
    assert_eq!(first.model_memory, Some(1234));
    assert_eq!(first.active_requests, Some(2));
    assert_eq!(first.waiting_requests, Some(1));
    assert_eq!(first.cache_efficiency, Some(50.0));
    assert!(first.generation_tps.is_none());
    assert_eq!(first.extras.serving_histograms.len(), 1);
    adapter.next_poll = Instant::now();
    let later = adapter.poll().unwrap();
    assert!(later.generation_tps.is_some_and(|v| v > 0.0) && !later.generation_tps_live);
    let now = SystemTime::now();
    let idle = crate::proxy::State {
        provider: "Ollama".into(),
        written_ms: crate::proxy::unix_ms(now),
        ..Default::default()
    };
    assert_eq!(proxied(Some(later), &idle, now).active_requests, Some(2));
    server.join().unwrap();
    let (port, server) = serve(vec![
        reply("GET /api/ps", 200, ps),
        reply("GET /metrics", 404, ""),
        reply("GET /api/ps", 200, ps),
    ]);
    let mut adapter = diagnostic_adapter("ollama", port);
    assert!(adapter.selected(None));
    for _ in 0..2 {
        adapter.next_poll = Instant::now();
        let old = adapter.poll().unwrap();
        assert_eq!(old.active_requests, None);
        assert_eq!(old.model_memory, Some(1234));
        assert!(!adapter.report().failed());
    }
    server.join().unwrap();
}

#[test]
fn an_idle_proxy_does_not_mask_a_failed_inventory_poll() {
    let folder = env::temp_dir().join(format!("mlxtop-api-down-{}", std::process::id()));
    let (port, server) = serve(vec![reply("GET /v1/models", 401, "")]);
    let mut adapter = diagnostic_adapter("gpt4all", port);
    adapter.proxy_folder = Some(folder.clone());
    assert!(adapter.selected(None));
    let state = crate::proxy::State {
        provider: "GPT4All".into(),
        listen: "127.0.0.1:10064".into(),
        written_ms: crate::proxy::unix_ms(SystemTime::now()),
        ..Default::default()
    };
    state
        .write(&crate::proxy::State::path_in(&folder, "GPT4All"))
        .unwrap();
    let s = adapter.poll().unwrap();
    let _ = fs::remove_dir_all(folder);
    server.join().unwrap();
    assert!(adapter.report().failed());
    assert_eq!(s.active_requests, None);
    assert_eq!(s.status.as_deref(), Some("proxy idle · API unavailable"));
}
