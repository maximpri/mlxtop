// SPDX-License-Identifier: MIT
use super::*;
use crate::domain::{ThermalLevel, ThermalState};
use crate::gpu::{Device, Limits as GpuLimits, Vendor};
use crate::limits::Limit;

const GIB: u64 = 1 << 30;
const MIB: u64 = 1 << 20;

fn splash_m4_max_sample() -> Sample {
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
        llm_draft_acceptance: Some(0.40),
        llm_tokens_per_pass: Some(2.4),
        ..Sample::default()
    };
    sample.metal.device_name = Some("Apple M4 Max".into());
    sample.metal.gpu_cores = Some(32);
    sample.metal.resource_limit = Some(32 * GIB);
    // Real measured Splash telemetry for Qwen4-35B-A3B UD-Q4_K_XL on 36 GiB M4 Max.
    sample.model.resident_weights_bytes = Some(26_800 * MIB);
    sample.model.quantization = Some("UD-Q4_K_XL".into());
    sample.model.parameters = Some(35_000_000_000);
    sample.model.active_parameters = Some(3_000_000_000);
    sample.model.bytes_per_pass = Some(2_400 * MIB);
    sample.model.kv_bytes_per_token_reported = Some(5_740);
    sample.model.kv_bytes_per_element = Some(1.015625);
    sample.model.sequence_state_bytes = Some(720 * MIB);
    sample.model.fixed_state_bytes = Some(256 * MIB);
    sample.model.context_trained = Some(262_144);
    sample
}

fn nvidia_4090_sample(count: usize) -> Sample {
    let mut sample = Sample {
        total_memory: 64 * GIB,
        pressure: "GREEN".into(),
        llm_provider: "vLLM".into(),
        llm_model: "Qwen/Qwen3-32B-AWQ".into(),
        llm_model_memory: Some(18 * GIB),
        gpus: (0..count)
            .map(|idx| Device {
                index: idx as u32,
                uuid: format!("GPU-{idx}"),
                vendor: Vendor::Nvidia,
                name: "NVIDIA GeForce RTX 4090".into(),
                utilization: Some(45),
                used: Some(18 * GIB),
                total: Some(24 * GIB),
                temperature: Some(62),
                throttle_reasons: None,
                unified: false,
                limits: GpuLimits::default(),
            })
            .collect(),
        ..Sample::default()
    };
    sample.model.quantization = Some("AWQ4".into());
    sample
}

#[test]
fn every_supported_engine_produces_tailored_advice_and_quant_labels() {
    let sample = splash_m4_max_sample();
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
        assert_eq!(engine.step(true).step(false), engine);
        for choice in QuantChoice::ALL {
            assert!(!choice
                .label(engine.quant_family(), Some("Q4_K_M"))
                .is_empty());
            assert!(!choice
                .short_label(engine.quant_family(), Some("Q4_K_M"))
                .is_empty());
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
fn live_loaded_model_uses_real_measured_bytes_and_builds_parameter_combinations() {
    let sample = splash_m4_max_sample();
    let report = AdvisorReport::build(&sample, &[], &AdvisorState::default());

    assert_eq!(report.engine, EngineKind::Splash);
    assert!(report.engine_is_live);
    let model = report.active_model.as_ref().expect("active model");
    assert_eq!(model.name, "Qwen4-35B-A3B-GGUF");
    assert_eq!(model.weight_bytes, 26_800 * MIB);
    assert!(model.kv_measured);

    // At 32k ctx x 1 slot, the real running model fits comfortably inside the 32 GiB Metal limit!
    let selected = report.selected_eval.as_ref().expect("selected combo");
    assert_eq!(selected.grade, FitGrade::Comfortable);
    assert!(selected.headroom_bytes > 0);
    assert!(selected.est_tps.is_some_and(|tps| tps > 50.0));
    assert!(report.kv_savings_vs_fp16 > 0);
    assert_eq!(report.context_matrix.len(), CONTEXT_PRESETS.len());
    assert_eq!(report.quant_impact.len(), QuantChoice::ALL.len());
    assert_eq!(report.kv_impact.len(), KvPrecision::ALL.len());

    // 8 concurrent slots exceed 32 GiB because each Splash lane reserves 720 MiB + KV.
    let row_32k = report
        .context_matrix
        .iter()
        .find(|r| r.context_tokens == 32_768)
        .unwrap();
    assert_eq!(row_32k.cells[0].grade, FitGrade::Comfortable); // 1 slot
    assert_eq!(row_32k.cells[3].grade, FitGrade::Overflow); // 8 slots

    // What-if Q4_K_M uses less RAM than UD-Q4_K_XL, while Q8_0 overflows 32 GiB.
    let q4 = report
        .quant_impact
        .iter()
        .find(|r| r.label == "Q4_K_M")
        .unwrap();
    let q6 = report
        .quant_impact
        .iter()
        .find(|r| r.label == "Q6_K")
        .unwrap();
    let q8 = report
        .quant_impact
        .iter()
        .find(|r| r.label == "Q8_0")
        .unwrap();
    let f16 = report
        .quant_impact
        .iter()
        .find(|r| r.label == "F16")
        .unwrap();
    assert!(q4.eval.weights_bytes < selected.weights_bytes);
    assert!(q6.eval.weights_bytes > selected.weights_bytes);
    assert!(q8.eval.weights_bytes > q6.eval.weights_bytes);
    assert!(f16.eval.weights_bytes < 90 * GIB);
    assert_eq!(q8.eval.grade, FitGrade::Overflow);
    // Max context never exceeds the model's trained ceiling (262k).
    assert!(q4.max_context <= 262_144);
    assert_eq!(report.concurrency_tradeoff.len(), 4);
    // Live active DFlash + Metal limit are marked Active rather than actionable High.
    assert!(report
        .advice
        .iter()
        .any(|a| a.parameter == "DFlash draft model" && a.impact == AdviceImpact::Active));
    assert!(report
        .advice
        .iter()
        .any(|a| a.parameter == "iogpu.wired_limit_mb" && a.impact == AdviceImpact::Active));

    // Regression: a model with extra non-resident parameters (e.g. 56B total with
    // 22.5 GiB resident UD-Q4_K_XL) must scale from its quant name (~5.35 bpw),
    // never from 22.5 GiB / 56B (~3.4 bpw) which inflated Q4_K_M above UD-Q4_K_XL.
    let mut engram_like = splash_m4_max_sample();
    engram_like.model.resident_weights_bytes = Some(22_500 * MIB);
    engram_like.model.parameters = Some(56_000_000_000);
    engram_like.model.bits_per_weight = None;
    let r_engram = AdvisorReport::build(&engram_like, &[], &AdvisorState::default());
    let cur = r_engram.selected_eval.as_ref().unwrap().weights_bytes;
    let q4_e = r_engram
        .quant_impact
        .iter()
        .find(|r| r.label == "Q4_K_M")
        .unwrap()
        .eval
        .weights_bytes;
    let f16_e = r_engram
        .quant_impact
        .iter()
        .find(|r| r.label == "F16")
        .unwrap()
        .eval
        .weights_bytes;
    assert!(
        q4_e < cur,
        "Q4_K_M ({q4_e}) must be smaller than UD-Q4_K_XL ({cur})"
    );
    assert!(
        f16_e < 75 * GIB,
        "F16 ({f16_e}) should be ~67 GiB, not >100 GiB"
    );
}

#[test]
fn no_loaded_model_never_invents_synthetic_models() {
    let mut idle = Sample {
        total_memory: 36 * GIB,
        ..Sample::default()
    };
    idle.metal.device_name = Some("Apple M4 Max".into());
    idle.metal.gpu_cores = Some(32);
    let report = AdvisorReport::build(&idle, &[], &AdvisorState::default());
    assert!(report.active_model.is_none());
    assert!(report.context_matrix.is_empty());
    assert!(report.quant_impact.is_empty());
    assert!(report.headline.contains("No live model loaded"));
}

#[test]
fn hardware_budget_handles_discrete_single_multi_gpu_unified_apu_and_cpu() {
    let s1 = nvidia_4090_sample(1);
    let b1 = HardwareBudget::from_sample(&s1);
    assert_eq!(b1.budget_bytes, 24 * GIB);
    assert!(b1.has_nvidia);

    let s2 = nvidia_4090_sample(2);
    let r2 = AdvisorReport::build(&s2, &[], &AdvisorState::default());
    assert_eq!(r2.budget.budget_bytes, 48 * GIB);
    assert!(r2.budget.chip_label.starts_with("2× "));
    assert!(r2.active_model.is_some());

    let mut mac_16 = Sample {
        total_memory: 16 * GIB,
        ..Sample::default()
    };
    mac_16.metal.device_name = Some("Apple M4".into());
    let bm = HardwareBudget::from_sample(&mac_16);
    assert_eq!(bm.budget_bytes, 16 * GIB * 67 / 100);
    let rm = AdvisorReport::build(&mac_16, &[], &AdvisorState::default());
    assert!(rm
        .advice
        .iter()
        .any(|a| a.parameter == "iogpu.wired_limit_mb" && a.value.contains("sysctl")));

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
    let mut sample = splash_m4_max_sample();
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
fn advisor_state_knobs_cycle_quant_ctx_kv_slots_and_reset() {
    let sample = splash_m4_max_sample();
    let mut state = AdvisorState::default();
    let r_int8 = AdvisorReport::build(&sample, &[], &state);
    let kv_int8 = r_int8.selected_eval.as_ref().unwrap().kv_bytes;

    state.cycle_kv(); // Int4
    assert_eq!(state.kv_precision, KvPrecision::Int4);
    let kv_int4 = AdvisorReport::build(&sample, &[], &state)
        .selected_eval
        .unwrap()
        .kv_bytes;
    assert!(kv_int4 < kv_int8);

    state.cycle_kv(); // Fp16
    assert_eq!(state.kv_precision, KvPrecision::Fp16);
    let r_fp16 = AdvisorReport::build(&sample, &[], &state);
    assert_eq!(r_fp16.kv_savings_vs_fp16, 0);
    assert!(r_fp16.selected_eval.unwrap().kv_bytes > kv_int8);

    state.cycle_quant();
    assert_eq!(state.quant_choice, QuantChoice::Q4);
    state.cycle_context(true);
    assert_eq!(state.context_tokens(), 65_536);
    state.cycle_context(false);
    assert_eq!(state.context_tokens(), 32_768);
    state.cycle_concurrency();
    assert_eq!(state.concurrency(), 2);

    state.step_engine(&sample, true);
    assert_eq!(state.engine_override, Some(EngineKind::LlamaCpp));
    state.reset_defaults();
    assert_eq!(state.engine_override, None);
    assert_eq!(state.quant_choice, QuantChoice::Current);
    assert_eq!(state.resolved_engine(&sample), (EngineKind::Splash, true));
}
