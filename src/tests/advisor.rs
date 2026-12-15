// SPDX-License-Identifier: MIT
use super::*;
use crate::domain::{ThermalLevel, ThermalState};
use crate::gpu::{Device, Limits as GpuLimits, Vendor};
use crate::limits::Limit;

const GIB: u64 = 1 << 30;

fn apple_m4_max_sample() -> Sample {
    let mut sample = Sample {
        total_memory: 36 * GIB,
        pressure: "GREEN".into(),
        thermal: "nominal".into(),
        thermal_state: ThermalState {
            level: Some(ThermalLevel::Nominal),
            cpu_speed_limit: None,
        },
        llm_provider: "Splash".into(),
        llm_model: "unsloth/Qwen4-35B-A3B-GGUF".into(),
        llm_generation_tps: Some(35.5),
        llm_generation_tps_live: true,
        llm_prefix_hit_rate: Some(96.5),
        ..Sample::default()
    };
    sample.metal.device_name = Some("Apple M4 Max".into());
    sample.metal.gpu_cores = Some(32);
    sample.metal.resource_limit = Some(32 * GIB);
    sample.model.parameters = Some(35_000_000_000);
    sample.model.active_parameters = Some(3_000_000_000);
    sample.model.experts = Some(128);
    sample.model.experts_per_token = Some(8);
    sample.model.quantization = Some("Q6_K".into());
    sample.model.kv_bytes_per_token_reported = Some(48 * 1024);
    sample.model.kv_bytes_per_element = Some(1.015625);
    sample
}

fn nvidia_4090_sample(count: usize) -> Sample {
    Sample {
        total_memory: 64 * GIB,
        pressure: "GREEN".into(),
        llm_provider: "vLLM".into(),
        llm_model: "Qwen/Qwen3-32B-AWQ".into(),
        gpus: (0..count)
            .map(|idx| Device {
                index: idx as u32,
                uuid: format!("GPU-{idx}"),
                vendor: Vendor::Nvidia,
                name: "NVIDIA GeForce RTX 4090".into(),
                utilization: Some(45),
                used: Some(16 * GIB),
                total: Some(24 * GIB),
                temperature: Some(62),
                throttle_reasons: None,
                unified: false,
                limits: GpuLimits::default(),
            })
            .collect(),
        ..Sample::default()
    }
}

#[test]
fn every_supported_engine_produces_tailored_advice_and_quant_labels() {
    let sample = apple_m4_max_sample();
    for engine in EngineKind::ALL {
        let state = AdvisorState {
            engine_override: Some(engine),
            ..Default::default()
        };
        let report = AdvisorReport::build(&sample, &[], &state);
        assert_eq!(report.engine, engine);
        assert!(
            report.advice.len() >= 2,
            "{} should have multiple tailored recommendations",
            engine.label()
        );
        // Step forward and backward cleanly wraps around all 17 engines.
        assert_eq!(engine.step(true).step(false), engine);
        // Every quant tier has a non-empty engine-specific label.
        for tier in QuantTier::ALL {
            assert!(!tier.label(engine.quant_family()).is_empty());
            assert!(!tier.short_header(engine.quant_family()).is_empty());
        }
        assert!(!engine.kv_allocation_label().is_empty());
    }
}

#[test]
fn provider_mapping_covers_all_seventeen_engines_and_hosted_splash() {
    assert_eq!(
        EngineKind::from_provider("oMLX", Some("Splash")),
        Some(EngineKind::Splash)
    );
    assert_eq!(
        EngineKind::from_provider("oMLX", None),
        Some(EngineKind::Omlx)
    );
    assert_eq!(
        EngineKind::from_provider("sushi", None),
        Some(EngineKind::MlxServe)
    );
    for (name, expected) in [
        ("Splash", EngineKind::Splash),
        ("llama.cpp", EngineKind::LlamaCpp),
        ("Ollama", EngineKind::Ollama),
        ("LM Studio", EngineKind::LmStudio),
        ("vLLM", EngineKind::Vllm),
        ("SGLang", EngineKind::Sglang),
        ("mlx-lm", EngineKind::MlxLm),
        ("mlx-serve", EngineKind::MlxServe),
        ("KoboldCpp", EngineKind::KoboldCpp),
        ("LocalAI", EngineKind::LocalAi),
        ("Jan", EngineKind::Jan),
        ("GPT4All", EngineKind::Gpt4All),
        ("TensorFold", EngineKind::TensorFold),
        ("Strata", EngineKind::Strata),
        ("Basalt", EngineKind::Basalt),
        ("Magnitude", EngineKind::Magnitude),
    ] {
        assert_eq!(EngineKind::from_provider(name, None), Some(expected));
    }
    assert_eq!(EngineKind::from_provider("none", None), None);
}

#[test]
fn apple_silicon_fit_matrix_marks_small_comfortable_and_70b_overflow() {
    let sample = apple_m4_max_sample();
    let state = AdvisorState::default();
    let report = AdvisorReport::build(&sample, &[], &state);

    assert_eq!(report.engine, EngineKind::Splash);
    assert!(report.engine_is_live);
    assert_eq!(report.budget.budget_bytes, 32 * GIB);
    assert!(report.budget.peak_gb_s.is_some_and(|bw| bw > 400.0));
    assert!(report.kv_savings_vs_fp16 > 0);
    assert!(report
        .live_summary
        .as_deref()
        .unwrap()
        .contains("Qwen4-35B-A3B-GGUF"));

    // Live model is pinned as row 0.
    assert!(report.fit_rows[0].is_live);
    assert!(report.fit_rows[0].name.contains("Qwen4-35B-A3B-GGUF"));

    let row_8b = report
        .fit_rows
        .iter()
        .find(|r| r.name == "8B dense")
        .unwrap();
    assert_eq!(row_8b.fits[0].grade, FitGrade::Comfortable);
    assert!(row_8b.fits[0].est_tps.is_some_and(|tps| tps > 30.0));

    let row_70b = report
        .fit_rows
        .iter()
        .find(|r| r.name == "70B dense")
        .unwrap();
    assert_eq!(row_70b.fits[0].grade, FitGrade::Overflow);
    assert!(row_70b.best_fit.is_none());
}

#[test]
fn hardware_budget_handles_discrete_single_multi_gpu_unified_apu_and_cpu() {
    // Single RTX 4090
    let s1 = nvidia_4090_sample(1);
    let b1 = HardwareBudget::from_sample(&s1);
    assert_eq!(b1.budget_bytes, 24 * GIB);
    assert!(b1.has_nvidia);

    // Dual RTX 4090 (48 GiB unlocks 120B MoE tier)
    let s2 = nvidia_4090_sample(2);
    let r2 = AdvisorReport::build(&s2, &[], &AdvisorState::default());
    assert_eq!(r2.budget.budget_bytes, 48 * GIB);
    assert!(r2.budget.chip_label.starts_with("2× "));
    assert!(r2.fit_rows.iter().any(|r| r.name == "120B MoE"));

    // Apple Silicon without explicit metal limit falls back to 67% / 75% unified RAM
    let mut mac_16 = Sample {
        total_memory: 16 * GIB,
        ..Sample::default()
    };
    mac_16.metal.device_name = Some("Apple M4".into());
    let bm = HardwareBudget::from_sample(&mac_16);
    assert_eq!(bm.budget_bytes, 16 * GIB * 67 / 100);
    // Raising iogpu.wired_limit_mb is recommended when limit is missing.
    let rm = AdvisorReport::build(&mac_16, &[], &AdvisorState::default());
    assert!(rm
        .advice
        .iter()
        .any(|a| a.parameter == "iogpu.wired_limit_mb" && a.value.contains("sysctl")));

    // Unified AMD APU
    let apu = Sample {
        total_memory: 128 * GIB,
        gpus: vec![Device {
            index: 0,
            uuid: "APU-0".into(),
            vendor: Vendor::Amd,
            name: "AMD Radeon 8060S".into(),
            utilization: None,
            used: None,
            total: None,
            temperature: None,
            throttle_reasons: None,
            unified: true,
            limits: GpuLimits {
                ram_limit: Some(96 * GIB),
                ..Default::default()
            },
        }],
        ..Sample::default()
    };
    let r_apu = AdvisorReport::build(&apu, &[], &AdvisorState::default());
    assert_eq!(r_apu.budget.budget_bytes, 96 * GIB);
    assert!(r_apu.fit_rows.iter().any(|r| r.name == "235B MoE"));

    // CPU-only host
    let cpu = Sample {
        total_memory: 32 * GIB,
        ..Sample::default()
    };
    let r_cpu = AdvisorReport::build(&cpu, &[], &AdvisorState::default());
    assert_eq!(r_cpu.engine, EngineKind::LlamaCpp);
    assert!(!r_cpu.engine_is_live);
    assert!(r_cpu.budget.budget_bytes > 20 * GIB);
}

#[test]
fn live_bottlenecks_pin_live_action_recommendations_at_top() {
    let mut sample = apple_m4_max_sample();
    sample.disk.weights = 50_000_000;
    sample.llm_model_offloaded = Some(4 * GIB);
    sample.pressure = "RED".into();
    sample.llm_prefix_hit_rate = Some(25.0);
    sample.thermal = "heavy".into();
    sample.thermal_state = ThermalState {
        level: Some(ThermalLevel::Heavy),
        cpu_speed_limit: None,
    };
    let limits = vec![Limit {
        id: "weights_from_disk",
        title: "Weights read from disk".into(),
        headline: "weights read from disk".into(),
        what: "test".into(),
        cost: "10s".into(),
        lost_s: Some(10.0),
        step: "smaller quant".into(),
        measured: "test".into(),
        informational: false,
    }];
    let report = AdvisorReport::build(&sample, &limits, &AdvisorState::default());
    let live_actions: Vec<_> = report
        .advice
        .iter()
        .filter(|item| item.impact == AdviceImpact::LiveAction)
        .collect();
    assert_eq!(live_actions.len(), 5);
    assert_eq!(report.advice[0].impact, AdviceImpact::LiveAction);
}

#[test]
fn advisor_state_knobs_cycle_cleanly_and_scale_kv_memory() {
    let sample = apple_m4_max_sample();
    let mut state = AdvisorState::default();
    let r_int8 = AdvisorReport::build(&sample, &[], &state);

    state.cycle_kv(); // Int4
    assert_eq!(state.kv_precision, KvPrecision::Int4);
    let r_int4 = AdvisorReport::build(&sample, &[], &state);
    assert!(r_int4.sample_kv_bytes < r_int8.sample_kv_bytes);

    state.cycle_kv(); // Fp16
    assert_eq!(state.kv_precision, KvPrecision::Fp16);
    let r_fp16 = AdvisorReport::build(&sample, &[], &state);
    assert_eq!(r_fp16.kv_savings_vs_fp16, 0);
    assert!(r_fp16.sample_kv_bytes > r_int8.sample_kv_bytes);

    state.cycle_context(true); // 65k
    assert_eq!(state.context_tokens(), 65_536);
    state.cycle_context(false); // back to 32k
    assert_eq!(state.context_tokens(), 32_768);

    state.cycle_concurrency(); // 2
    assert_eq!(state.concurrency(), 2);

    state.step_engine(&sample, true);
    assert_eq!(state.engine_override, Some(EngineKind::LlamaCpp));
    state.reset_auto_engine();
    assert_eq!(state.engine_override, None);
    assert_eq!(state.resolved_engine(&sample), (EngineKind::Splash, true));
}
