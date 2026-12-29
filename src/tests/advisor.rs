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

    // Regression: on a dynamic MoE quant (`UD-Q4_K_XL` at 22.5 GiB resident),
    // `facts.bits_per_weight` is ~7.5 bpw (active dense/head tensors), NOT whole-model
    // storage bpw (~5.5 bpw). Whole-model scaling must keep Q4_K_M < UD-Q4_K_XL < Q6_K < Q8_0
    // and show Q8_0 (~35 GiB) as Overflow on a 32 GiB Metal limit.
    let mut moe_dynamic = splash_m4_max_sample();
    moe_dynamic.model.resident_weights_bytes = Some(22_500 * MIB);
    moe_dynamic.model.parameters = Some(56_000_000_000);
    moe_dynamic.model.experts = Some(128);
    moe_dynamic.model.bits_per_weight = Some(7.48);
    moe_dynamic.model.kv_bytes_per_token_reported = Some(10_800);
    moe_dynamic.model.kv_bytes_per_element = Some(1.015625);
    let r_moe = AdvisorReport::build(&moe_dynamic, &[], &AdvisorState::default());
    let cur = r_moe.selected_eval.as_ref().unwrap().weights_bytes;
    let q4_e = r_moe
        .quant_impact
        .iter()
        .find(|r| r.label == "Q4_K_M")
        .unwrap();
    let q6_e = r_moe
        .quant_impact
        .iter()
        .find(|r| r.label == "Q6_K")
        .unwrap();
    let q8_e = r_moe
        .quant_impact
        .iter()
        .find(|r| r.label == "Q8_0")
        .unwrap();
    let f16_e = r_moe
        .quant_impact
        .iter()
        .find(|r| r.label == "F16")
        .unwrap();
    assert!(
        q4_e.eval.weights_bytes < cur,
        "Q4_K_M ({}) must be smaller than UD-Q4_K_XL ({cur})",
        q4_e.eval.weights_bytes
    );
    assert!(
        q6_e.eval.weights_bytes > cur,
        "Q6_K ({}) must be larger than UD-Q4_K_XL ({cur})",
        q6_e.eval.weights_bytes
    );
    assert_eq!(
        q8_e.eval.grade,
        FitGrade::Overflow,
        "Q8_0 ({}) must overflow 32 GiB Metal limit",
        q8_e.eval.weights_bytes
    );
    assert!(
        f16_e.eval.weights_bytes > 60 * GIB && f16_e.eval.weights_bytes < 75 * GIB,
        "F16 ({}) should be ~65 GiB for 35B model",
        f16_e.eval.weights_bytes
    );
    // Decode speed must stay strictly monotonic with quant precision: Q4_K_M > UD-Q4_K_XL > Q6_K.
    let cur_tps = r_moe.selected_eval.as_ref().unwrap().est_tps.unwrap();
    let q4_tps = q4_e.eval.est_tps.unwrap();
    let q6_tps = q6_e.eval.est_tps.unwrap();
    assert!(
        q4_tps > cur_tps && cur_tps > q6_tps,
        "speed must decrease with higher precision: Q4 ({q4_tps:.1}) > UD-Q4 ({cur_tps:.1}) > Q6 ({q6_tps:.1})"
    );
    // Raising concurrency to 2 slots must visibly shrink Q6_K's max context below UD-Q4_K_XL.
    let mut state_2x = AdvisorState::default();
    state_2x.cycle_concurrency();
    let r_2x = AdvisorReport::build(&moe_dynamic, &[], &state_2x);
    let cur_2x = r_2x.quant_impact.iter().find(|r| r.selected).unwrap();
    let q6_2x = r_2x
        .quant_impact
        .iter()
        .find(|r| r.label == "Q6_K")
        .unwrap();
    assert!(
        q6_2x.max_context < cur_2x.max_context,
        "Q6_K max ctx ({}) should tighten below UD-Q4_K_XL ({}) at 2 slots",
        q6_2x.max_context,
        cur_2x.max_context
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
        wait_share: None,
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

    state.cycle_kv(&sample); // Int4
    assert_eq!(state.kv_precision, KvPrecision::Int4);
    let kv_int4 = AdvisorReport::build(&sample, &[], &state)
        .selected_eval
        .unwrap()
        .kv_bytes;
    assert!(kv_int4 < kv_int8);

    state.cycle_kv(&sample); // Fp16
    assert_eq!(state.kv_precision, KvPrecision::Fp16);
    let r_fp16 = AdvisorReport::build(&sample, &[], &state);
    assert_eq!(r_fp16.kv_savings_vs_fp16, 0);
    assert!(r_fp16.selected_eval.unwrap().kv_bytes > kv_int8);

    state.cycle_quant();
    assert_eq!(state.quant_choice, QuantChoice::Q4);
    state.cycle_context(&sample, true);
    assert_eq!(state.context_tokens(), 65_536);
    state.cycle_context(&sample, false);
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

#[test]
fn what_fits_table_answers_quant_context_and_kv_cache_across_budgets() {
    // M4 Max 32 GiB with 22.5 GiB UD-Q4_K_XL and realistic 20.7 KiB/tok FP16-eq KV.
    let mut s_m4 = splash_m4_max_sample();
    s_m4.model.resident_weights_bytes = Some(22_500 * MIB);
    s_m4.model.kv_bytes_per_token_reported = Some(10_800);
    s_m4.model.kv_bytes_per_element = Some(1.015625);
    let r_m4 = AdvisorReport::build(&s_m4, &[], &AdvisorState::default());

    // Sorted smallest -> largest by weight bytes.
    let weights: Vec<u64> = r_m4
        .quant_impact
        .iter()
        .map(|r| r.eval.weights_bytes)
        .collect();
    assert!(weights.windows(2).all(|w| w[0] <= w[1]));

    let q6 = r_m4
        .quant_impact
        .iter()
        .find(|r| r.label == "Q6_K")
        .unwrap();
    // Q6_K needs compressed KV to hit full 262.1k on 32 GiB Metal.
    assert!(q6.max_ctx_by_kv[0] < q6.max_ctx_by_kv[1]);
    assert_eq!(q6.max_ctx_by_kv[1], 262_144);
    assert!(q6.verdict.contains("int8"));

    let q8 = r_m4
        .quant_impact
        .iter()
        .find(|r| r.label == "Q8_0")
        .unwrap();
    assert_eq!(q8.max_ctx_by_kv, [0, 0, 0]);
    assert!(q8.verdict.contains("won't fit"));

    // Raising to 2 parallel users shows Q6_K needing Q4_0 KV for 262.1k.
    let mut state_2u = AdvisorState::default();
    state_2u.step_concurrency(true);
    let r_2u = AdvisorReport::build(&s_m4, &[], &state_2u);
    let q6_2u = r_2u
        .quant_impact
        .iter()
        .find(|r| r.label == "Q6_K")
        .unwrap();
    assert!(q6_2u.max_ctx_by_kv[0] < q6_2u.max_ctx_by_kv[1]);
    assert!(q6_2u.max_ctx_by_kv[1] < q6_2u.max_ctx_by_kv[2]);
    assert!(q6_2u.verdict.contains("Q4_0"));

    // Dense model with large KV where even Q4_0 KV caps context below 262k.
    let mut s_dense = s_m4.clone();
    s_dense.model.resident_weights_bytes = Some(24 * GIB);
    s_dense.model.kv_bytes_per_token_reported = Some(128 * 1024);
    s_dense.model.kv_bytes_per_element = Some(1.0);
    let r_dense = AdvisorReport::build(&s_dense, &[], &AdvisorState::default());
    let cur = r_dense.quant_impact.iter().find(|r| r.is_live).unwrap();
    assert!(cur.max_ctx_by_kv[2] < 262_144);
    assert!(cur.verdict.contains("up to"));

    // TensorFold respects max_users == 1 (never recommends max_num_seqs = 4 when only 1 fits)
    // and uses MLX-style 4-bit/6-bit labels instead of CUDA AWQ4.
    let tf_state = AdvisorState {
        engine_override: Some(EngineKind::TensorFold),
        quant_choice: QuantChoice::Q6,
        context_index: 5, // 262.1k
        ..AdvisorState::default()
    };
    let r_tf = AdvisorReport::build(&s_m4, &[], &tf_state);
    assert_eq!(r_tf.max_users_at_context, Some(1));
    assert!(r_tf.quant_impact.iter().any(|r| r.label == "4-bit"));
    assert!(r_tf.quant_impact.iter().all(|r| r.label != "AWQ4"));
    let cap_tip = r_tf
        .advice
        .iter()
        .find(|a| a.parameter == "Concurrency cap")
        .unwrap();
    assert_eq!(cap_tip.value, "max_num_seqs = 1");
}

/// Basalt on a 16 GB RTX 5060 Ti, started as issue #105 describes.
fn basalt_5060_ti_sample(command: &str) -> Sample {
    let mut sample = Sample {
        total_memory: 56 * GIB,
        pressure: "GREEN".into(),
        llm_provider: "Basalt".into(),
        llm_model: "Qwen4-35B-A3B".into(),
        llm_model_memory: Some(14_600 * MIB),
        gpus: vec![Device {
            index: 0,
            uuid: "GPU-0".into(),
            vendor: Vendor::Nvidia,
            name: "NVIDIA GeForce RTX 5060 Ti".into(),
            utilization: Some(40),
            used: Some(14_913 * MIB),
            total: Some(16_311 * MIB),
            temperature: Some(60),
            throttle_reasons: None,
            unified: false,
            limits: GpuLimits::default(),
        }],
        ..Sample::default()
    };
    sample.llm_processes = vec![crate::domain::LlmProcess {
        pid: 7,
        name: "basalt.exe".into(),
        command: command.into(),
        rss: 46 * GIB,
        cpu: 50.0,
        memory_percent: None,
        state: "R".into(),
        pageins: None,
        pagein_rate: None,
        footprint: None,
        gpu_time_ns: None,
        gpu_percent: None,
    }];
    sample
}

const BASALT_COMMAND: &str = "C:\\_basalt\\bin\\basalt.exe serve --model C:\\m.basalt \
    --resident-experts 6 --kv nvfp4 --max-context 524288 --mle-in-ram --gpu 0";

#[test]
fn basalt_advisor_follows_the_servers_kv_and_context_until_changed() {
    let sample = basalt_5060_ti_sample(BASALT_COMMAND);
    let mut state = AdvisorState::default();
    let report = AdvisorReport::build(&sample, &[], &state);
    assert_eq!(report.engine, EngineKind::Basalt);
    assert_eq!(report.context_tokens, 524_288);
    assert_eq!(report.kv_precision, KvPrecision::Int4);
    assert!(report.context_is_live && report.kv_is_live);
    assert_eq!(report.kv_precision.label(report.engine), "NVFP4");
    assert_eq!(KvPrecision::Int8.label(EngineKind::Basalt), "int8");
    let selected: Vec<_> = report
        .context_matrix
        .iter()
        .filter(|r| r.selected)
        .collect();
    assert_eq!(selected.len(), 1);
    assert_eq!(selected[0].context_tokens, 524_288);

    // The first step leaves the server's value for the preset beside it.
    state.step_context(&sample, false);
    assert!(!state.context_follows_live);
    assert_eq!(state.effective_context(&sample), 262_144);
    state.step_kv(&sample, false);
    assert_eq!(state.effective_kv(&sample), KvPrecision::K8v4);
    state.step_kv(&sample, false);
    assert_eq!(state.effective_kv(&sample), KvPrecision::Int8);
    let changed = AdvisorReport::build(&sample, &[], &state);
    assert!(!changed.context_is_live && !changed.kv_is_live);

    state.reset_defaults();
    assert_eq!(state.effective_context(&sample), 524_288);
    state.cycle_kv(&sample);
    assert_eq!(
        state.kv_precision,
        KvPrecision::Fp16,
        "NVFP4 cycles to FP16"
    );
    state.cycle_context(&sample, true);
    assert_eq!(
        state.context_tokens(),
        8_192,
        "524k cycles to the first preset"
    );
}

#[test]
fn advisor_reads_live_context_from_facts_and_steps_between_presets() {
    // The server's own figure wins over the command line.
    let mut sample = basalt_5060_ti_sample("basalt serve --kv=int8 --max-context=1000");
    sample.model.context_configured = Some(40_960);
    let mut state = AdvisorState::default();
    assert_eq!(state.effective_context(&sample), 40_960);
    assert_eq!(state.effective_kv(&sample), KvPrecision::Int8);
    let report = AdvisorReport::build(&sample, &[], &state);
    let row = report.context_matrix.iter().find(|r| r.selected).unwrap();
    assert_eq!(row.context_tokens, 32_768);
    // 40k sits between 32k and 64k: right lands on 64k, not past it.
    state.step_context(&sample, true);
    assert_eq!(state.context_tokens(), 65_536);
    state.reset_defaults();
    state.step_context(&sample, false);
    assert_eq!(state.context_tokens(), 32_768);

    // Previewing another engine plans with the presets.
    let preview = AdvisorState {
        engine_override: Some(EngineKind::Vllm),
        ..AdvisorState::default()
    };
    assert_eq!(preview.live_context(&sample), None);
    assert_eq!(preview.effective_kv(&sample), KvPrecision::Int8);
    assert_eq!(preview.effective_context(&sample), 32_768);

    // A server with nothing to say keeps the defaults.
    let quiet = basalt_5060_ti_sample("basalt serve --kv unknown --max-context");
    let state = AdvisorState::default();
    assert_eq!(state.live_context(&quiet), None);
    assert_eq!(state.live_kv(&quiet), None);
    assert_eq!(state.effective_context(&quiet), 32_768);
}

#[test]
fn basalt_mle_in_ram_with_live_kv_breakdown_fits_524k_nvfp4_on_16gb_gpu() {
    let mut sample = basalt_5060_ti_sample(BASALT_COMMAND);
    // Live breakdown from Basalt 0.11.0 on 16 GiB RTX 5060 Ti:
    // ~11.8 GiB resident weights+workspace + ~2.8 GiB NVFP4 KV @ 524,288 = 14.6 GiB used.
    sample.model.kv_dtype = Some("nvfp4".into());
    sample.model.kv_bytes_per_element = Some(0.5625);
    sample.model.kv_bytes_per_token_reported = Some(5_722);
    sample.model.loaded_bytes = Some(11_800 * MIB);
    sample.model.loaded_includes_overhead = true;
    sample.model.context_configured = Some(524_288);
    sample.model.context_trained = Some(524_288);

    let state = AdvisorState::default();
    let report = AdvisorReport::build(&sample, &[], &state);
    assert_eq!(report.context_tokens, 524_288);
    assert_eq!(report.kv_precision, KvPrecision::Int4);
    assert!(report.active_model.as_ref().unwrap().kv_measured);
    let eval = report.selected_eval.as_ref().unwrap();
    assert_ne!(
        eval.grade,
        FitGrade::Overflow,
        "524k NVFP4 should fit 16 GiB VRAM with measured breakdown: total={} budget={}",
        eval.total_bytes,
        report.budget.budget_bytes
    );
    assert_eq!(report.max_context_at_users, Some(524_288));
    assert!(report.max_users_at_context >= Some(1));
    assert!(report.kv_impact.iter().any(|row| row.label == "K8V4"));
    assert!(report
        .advice
        .iter()
        .any(|a| a.parameter.contains("--kv") && a.impact == AdviceImpact::Active));
    assert!(report
        .advice
        .iter()
        .any(|a| a.parameter.contains("--mle-in-ram") && a.impact == AdviceImpact::Active));
}

#[test]
fn kv_dtype_names_map_to_the_modelled_precisions() {
    for (name, expected) in [
        ("bf16", Some(KvPrecision::Fp16)),
        ("F16", Some(KvPrecision::Fp16)),
        ("int8", Some(KvPrecision::Int8)),
        ("q8_0", Some(KvPrecision::Int8)),
        ("fp8_e4m3", Some(KvPrecision::Int8)),
        ("k8v4", Some(KvPrecision::K8v4)),
        ("k8v5", Some(KvPrecision::K8v5)),
        ("NVFP4", Some(KvPrecision::Int4)),
        ("q4_0", Some(KvPrecision::Int4)),
        ("auto", None),
    ] {
        assert_eq!(KvPrecision::from_dtype(name), expected, "{name}");
    }
    assert_eq!(nearest_preset(1), 0);
    assert_eq!(nearest_preset(40_960), 2);
    assert_eq!(nearest_preset(1 << 30), CONTEXT_PRESETS.len() - 1);
}

#[test]
fn reported_rate_retains_its_live_precision_and_the_model_limit_applies_to_every_slot() {
    let mut sample = nvidia_4090_sample(1);
    sample.model.kv_bytes_per_token_reported = Some(5_740);
    sample.model.kv_bytes_per_element = None;
    sample.model.kv_dtype = Some("fp8".into());
    sample.model.resident_weights_bytes = Some(2 * GIB);
    sample.model.context_trained = Some(32_768);
    let mut state = AdvisorState {
        context_follows_live: false,
        ..Default::default()
    };
    let report = AdvisorReport::build(&sample, &[], &state);
    assert_eq!(report.selected_eval.unwrap().kv_bytes, 5_740 * 32_768);
    assert_eq!(report.context_matrix[3].cells[0].grade, FitGrade::Overflow);
    state.context_index = 3;
    let report = AdvisorReport::build(&sample, &[], &state);
    assert!(report.headline.contains("trained"), "{}", report.headline);
    assert_eq!(report.max_users_at_context, Some(0));
}

#[test]
fn changing_the_focused_parameter_at_the_same_poll_refreshes_the_advisor() {
    let mut view = crate::collector::CollectorView {
        current: splash_m4_max_sample(),
        ..Default::default()
    };
    view.current.sequence = 2;
    let mut state = AdvisorState::default();
    let first = state.report_for(&view);
    state.step_focus(true);
    let second = state.report_for(&view);
    assert_ne!(first.focus, second.focus);
    assert_eq!(second.focus, state.focus);
}

#[test]
fn advisor_respects_missing_vram_and_pressure_even_when_telemetry_is_stale() {
    let mut s = Sample {
        total_memory: 32 * GIB,
        ..Sample::default()
    };
    let report = AdvisorReport::build(&s, &[], &AdvisorState::default());
    assert!(report
        .advice
        .iter()
        .any(|item| item.parameter == "Host RAM only"));
    assert!(!report
        .advice
        .iter()
        .any(|item| item.parameter.contains("-ngl")));
    s = splash_m4_max_sample();
    s.metal.resource_limit = None;
    s.llm_status = "stale".into();
    s.pressure = "RED".into();
    s.llm_prefix_hit_rate = Some(0.0);
    let report = AdvisorReport::build(&s, &[], &AdvisorState::default());
    assert!(report
        .advice
        .iter()
        .any(|item| item.value == "Keep the current limit"));
    assert!(!report
        .advice
        .iter()
        .any(|item| item.value.contains("sysctl") || item.impact == AdviceImpact::LiveAction));
}

#[test]
fn preview_switches_away_from_basalt_only_formats_and_flags_excess_context() {
    let mut s = splash_m4_max_sample();
    s.model.resident_weights_bytes = Some(4 * GIB);
    let mut state = AdvisorState {
        kv_precision: KvPrecision::K8v4,
        kv_follows_live: false,
        engine_override: Some(EngineKind::Basalt),
        ..Default::default()
    };
    assert_eq!(state.effective_kv(&s), KvPrecision::K8v4);
    state.engine_override = Some(EngineKind::LlamaCpp);
    assert_eq!(state.effective_kv(&s), KvPrecision::Int8);
    state.context_index = 6;
    state.context_follows_live = false;
    let report = AdvisorReport::build(&s, &[], &state);
    let row = report.quant_impact.iter().find(|r| r.is_live).unwrap();
    assert_eq!(row.eval.grade, FitGrade::Overflow);
    assert!(row.verdict.contains("model cap"), "{}", row.verdict);
}
