// SPDX-License-Identifier: MIT
//! Parameter, model and quantization optimization advisory for every inference
//! engine mlxtop supports, computed from the live server's memory budget, peak
//! memory bandwidth and observed runtime state.
use crate::chip_facts;
use crate::domain::Sample;
use crate::efficiency;
use crate::formatting::{bytes, compact_tokens};
use crate::gpu::Vendor;
use crate::limits::Limit;
use crate::memory_headroom;

/// Context window presets the Advisor cycles through (`c` / `C`).
pub(crate) const CONTEXT_PRESETS: [u64; 7] =
    [4_096, 8_192, 16_384, 32_768, 65_536, 131_072, 262_144];
/// Concurrent request / slot presets the Advisor cycles through (`n`).
pub(crate) const CONCURRENCY_PRESETS: [u8; 4] = [1, 2, 4, 8];

/// Fraction of published memory bandwidth typical local decode sustains.
const SUSTAINED_BANDWIDTH_SHARE: f64 = 0.72;
/// Practical runtime / activation overhead reserved alongside weights and KV.
const RUNTIME_OVERHEAD_BYTES: u64 = 1_536 * 1024 * 1024;
/// Fit threshold below which a model has comfortable headroom.
const COMFORTABLE_SHARE: f64 = 0.85;

/// Every inference engine mlxtop supports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EngineKind {
    Omlx,
    Splash,
    LlamaCpp,
    Ollama,
    LmStudio,
    Vllm,
    Sglang,
    MlxLm,
    MlxServe,
    KoboldCpp,
    LocalAi,
    Jan,
    Gpt4All,
    TensorFold,
    Strata,
    Basalt,
    Magnitude,
}

/// How an engine names its weight quantizations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum QuantFamily {
    /// Apple MLX safetensors (`4-bit`, `6-bit`, `8-bit`, `BF16`).
    Mlx,
    /// llama.cpp / GGUF (`Q4_K_M`, `Q6_K`, `Q8_0`, `F16`).
    Gguf,
    /// CUDA / ROCm serving engines (`AWQ4`, `FP8`, `BF16`).
    GpuServe,
}

/// How an engine allocates KV cache memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KvAllocation {
    /// Allocated upfront for `context × slots` when the model loads.
    SizedAtLoad,
    /// Grows dynamically in memory as context grows.
    DynamicGrow,
    /// Paged pool bounded by a configured memory fraction / plan.
    PagedPool,
}

impl EngineKind {
    pub(crate) const ALL: [Self; 17] = [
        Self::Omlx,
        Self::Splash,
        Self::LlamaCpp,
        Self::Ollama,
        Self::LmStudio,
        Self::Vllm,
        Self::Sglang,
        Self::MlxLm,
        Self::MlxServe,
        Self::KoboldCpp,
        Self::LocalAi,
        Self::Jan,
        Self::Gpt4All,
        Self::TensorFold,
        Self::Strata,
        Self::Basalt,
        Self::Magnitude,
    ];

    pub(crate) fn from_provider(provider: &str, engine: Option<&str>) -> Option<Self> {
        if engine == Some("Splash") && provider == "oMLX" {
            return Some(Self::Splash);
        }
        match provider {
            "oMLX" => Some(Self::Omlx),
            "Splash" => Some(Self::Splash),
            "llama.cpp" => Some(Self::LlamaCpp),
            "Ollama" => Some(Self::Ollama),
            "LM Studio" => Some(Self::LmStudio),
            "vLLM" => Some(Self::Vllm),
            "SGLang" => Some(Self::Sglang),
            "mlx-lm" => Some(Self::MlxLm),
            "mlx-serve" | "sushi" => Some(Self::MlxServe),
            "KoboldCpp" => Some(Self::KoboldCpp),
            "LocalAI" => Some(Self::LocalAi),
            "Jan" => Some(Self::Jan),
            "GPT4All" => Some(Self::Gpt4All),
            "TensorFold" => Some(Self::TensorFold),
            "Strata" => Some(Self::Strata),
            "Basalt" => Some(Self::Basalt),
            "Magnitude" => Some(Self::Magnitude),
            _ => None,
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Omlx => "oMLX",
            Self::Splash => "Splash",
            Self::LlamaCpp => "llama.cpp",
            Self::Ollama => "Ollama",
            Self::LmStudio => "LM Studio",
            Self::Vllm => "vLLM",
            Self::Sglang => "SGLang",
            Self::MlxLm => "mlx-lm",
            Self::MlxServe => "mlx-serve / sushi",
            Self::KoboldCpp => "KoboldCpp",
            Self::LocalAi => "LocalAI",
            Self::Jan => "Jan",
            Self::Gpt4All => "GPT4All",
            Self::TensorFold => "TensorFold",
            Self::Strata => "Strata",
            Self::Basalt => "Basalt",
            Self::Magnitude => "Magnitude",
        }
    }

    pub(crate) fn index(self) -> usize {
        Self::ALL.iter().position(|kind| *kind == self).unwrap_or(0)
    }

    pub(crate) fn step(self, forward: bool) -> Self {
        let len = Self::ALL.len();
        let next = if forward {
            (self.index() + 1) % len
        } else {
            (self.index() + len - 1) % len
        };
        Self::ALL[next]
    }

    pub(crate) fn quant_family(self) -> QuantFamily {
        match self {
            Self::Omlx | Self::MlxLm | Self::MlxServe | Self::Strata | Self::Basalt => {
                QuantFamily::Mlx
            }
            Self::Vllm | Self::Sglang | Self::TensorFold => QuantFamily::GpuServe,
            Self::Splash
            | Self::LlamaCpp
            | Self::Ollama
            | Self::LmStudio
            | Self::KoboldCpp
            | Self::LocalAi
            | Self::Jan
            | Self::Gpt4All
            | Self::Magnitude => QuantFamily::Gguf,
        }
    }

    pub(crate) fn kv_allocation(self) -> KvAllocation {
        match self {
            Self::LlamaCpp
            | Self::Ollama
            | Self::LmStudio
            | Self::KoboldCpp
            | Self::LocalAi
            | Self::Jan
            | Self::Gpt4All
            | Self::Magnitude => KvAllocation::SizedAtLoad,
            Self::Vllm | Self::Sglang | Self::Splash | Self::TensorFold | Self::Strata => {
                KvAllocation::PagedPool
            }
            Self::Omlx | Self::MlxLm | Self::MlxServe | Self::Basalt => KvAllocation::DynamicGrow,
        }
    }

    pub(crate) fn kv_allocation_label(self) -> &'static str {
        match self.kv_allocation() {
            KvAllocation::SizedAtLoad => "KV reserved at load",
            KvAllocation::DynamicGrow => "KV grows with context",
            KvAllocation::PagedPool => "paged KV pool",
        }
    }

    pub(crate) fn proxy_name(self) -> Option<&'static str> {
        match self {
            Self::Ollama => Some("ollama"),
            Self::LmStudio => Some("lmstudio"),
            Self::MlxLm => Some("mlx-lm"),
            Self::LocalAi => Some("localai"),
            Self::Jan => Some("jan"),
            Self::Gpt4All => Some("gpt4all"),
            Self::Magnitude => Some("magnitude"),
            _ => None,
        }
    }
}

/// Weight quantization tier compared in the fit matrix.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum QuantTier {
    Q4,
    Q6,
    Q8,
    Fp16,
}

impl QuantTier {
    pub(crate) const ALL: [Self; 4] = [Self::Q4, Self::Q6, Self::Q8, Self::Fp16];

    /// Effective bytes per parameter including quantization scales/embeddings.
    pub(crate) fn bytes_per_param(self) -> f64 {
        match self {
            Self::Q4 => 0.58,
            Self::Q6 => 0.82,
            Self::Q8 => 1.06,
            Self::Fp16 => 2.00,
        }
    }

    pub(crate) fn label(self, family: QuantFamily) -> &'static str {
        match (family, self) {
            (QuantFamily::Mlx, Self::Q4) => "4-bit",
            (QuantFamily::Mlx, Self::Q6) => "6-bit",
            (QuantFamily::Mlx, Self::Q8) => "8-bit",
            (QuantFamily::Mlx, Self::Fp16) => "BF16",
            (QuantFamily::Gguf, Self::Q4) => "Q4_K_M",
            (QuantFamily::Gguf, Self::Q6) => "Q6_K",
            (QuantFamily::Gguf, Self::Q8) => "Q8_0",
            (QuantFamily::Gguf, Self::Fp16) => "F16",
            (QuantFamily::GpuServe, Self::Q4) => "AWQ4",
            (QuantFamily::GpuServe, Self::Q6) => "Q6",
            (QuantFamily::GpuServe, Self::Q8) => "FP8",
            (QuantFamily::GpuServe, Self::Fp16) => "BF16",
        }
    }

    pub(crate) fn short_header(self, family: QuantFamily) -> &'static str {
        match (family, self) {
            (QuantFamily::Mlx, Self::Q4) => "4-bit",
            (QuantFamily::Mlx, Self::Q6) => "6-bit",
            (QuantFamily::Mlx, Self::Q8) => "8-bit",
            (QuantFamily::Mlx, Self::Fp16) => "BF16",
            (QuantFamily::Gguf, Self::Q4) => "Q4_K_M",
            (QuantFamily::Gguf, Self::Q6) => "Q6_K",
            (QuantFamily::Gguf, Self::Q8) => "Q8_0",
            (QuantFamily::Gguf, Self::Fp16) => "F16",
            (QuantFamily::GpuServe, Self::Q4) => "AWQ4",
            (QuantFamily::GpuServe, Self::Q6) => "6-bit",
            (QuantFamily::GpuServe, Self::Q8) => "FP8",
            (QuantFamily::GpuServe, Self::Fp16) => "BF16",
        }
    }
}

/// KV cache precision selectable by the operator (`k`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KvPrecision {
    Fp16,
    Int8,
    Int4,
}

impl KvPrecision {
    pub(crate) fn next(self) -> Self {
        match self {
            Self::Fp16 => Self::Int8,
            Self::Int8 => Self::Int4,
            Self::Int4 => Self::Fp16,
        }
    }

    /// Relative KV memory size vs FP16/BF16 (includes scale overhead).
    pub(crate) fn factor(self) -> f64 {
        match self {
            Self::Fp16 => 1.00,
            Self::Int8 => 0.52,
            Self::Int4 => 0.28,
        }
    }

    pub(crate) fn label(self, engine: EngineKind) -> &'static str {
        match (engine, self) {
            (EngineKind::Vllm | EngineKind::Sglang, Self::Int8) => "FP8",
            (EngineKind::Omlx, Self::Int8) => "TQ 8-bit",
            (EngineKind::Omlx, Self::Int4) => "TQ 4-bit",
            (EngineKind::Splash, Self::Int8) => "int8",
            (_, Self::Fp16) => "FP16",
            (_, Self::Int8) => "Q8_0",
            (_, Self::Int4) => "Q4_0",
        }
    }
}

/// Interactive state for the `4 Advisor` tab.
#[derive(Clone, Debug)]
pub(crate) struct AdvisorState {
    /// `None` follows the live detected engine automatically.
    pub(crate) engine_override: Option<EngineKind>,
    pub(crate) context_index: usize,
    pub(crate) kv_precision: KvPrecision,
    pub(crate) concurrency_index: usize,
    pub(crate) scroll: usize,
    pub(crate) max_scroll: std::cell::Cell<usize>,
}

impl Default for AdvisorState {
    fn default() -> Self {
        Self {
            engine_override: None,
            context_index: 3, // 32,768 tokens
            kv_precision: KvPrecision::Int8,
            concurrency_index: 0, // 1 slot
            scroll: 0,
            max_scroll: std::cell::Cell::new(0),
        }
    }
}

impl AdvisorState {
    pub(crate) fn context_tokens(&self) -> u64 {
        CONTEXT_PRESETS[self.context_index.min(CONTEXT_PRESETS.len() - 1)]
    }

    pub(crate) fn concurrency(&self) -> u8 {
        CONCURRENCY_PRESETS[self.concurrency_index.min(CONCURRENCY_PRESETS.len() - 1)]
    }

    pub(crate) fn resolved_engine(&self, sample: &Sample) -> (EngineKind, bool) {
        if let Some(chosen) = self.engine_override {
            let is_live =
                EngineKind::from_provider(&sample.llm_provider, sample.llm_engine.as_deref())
                    == Some(chosen);
            return (chosen, is_live);
        }
        if let Some(live) =
            EngineKind::from_provider(&sample.llm_provider, sample.llm_engine.as_deref())
        {
            return (live, true);
        }
        // Default to the best-matching engine for this machine's hardware.
        let fallback = if is_apple_silicon(sample) {
            EngineKind::Omlx
        } else if sample.gpus.iter().any(|gpu| gpu.vendor == Vendor::Nvidia) {
            EngineKind::Vllm
        } else {
            EngineKind::LlamaCpp
        };
        (fallback, false)
    }

    pub(crate) fn step_engine(&mut self, sample: &Sample, forward: bool) {
        let (current, _) = self.resolved_engine(sample);
        self.engine_override = Some(current.step(forward));
        self.scroll = 0;
    }

    pub(crate) fn reset_auto_engine(&mut self) {
        self.engine_override = None;
        self.scroll = 0;
    }

    pub(crate) fn cycle_context(&mut self, forward: bool) {
        let len = CONTEXT_PRESETS.len();
        self.context_index = if forward {
            (self.context_index + 1) % len
        } else {
            (self.context_index + len - 1) % len
        };
    }

    pub(crate) fn cycle_kv(&mut self) {
        self.kv_precision = self.kv_precision.next();
    }

    pub(crate) fn cycle_concurrency(&mut self) {
        self.concurrency_index = (self.concurrency_index + 1) % CONCURRENCY_PRESETS.len();
    }
}

/// Hardware capacity derived directly from the live host `Sample`.
#[derive(Clone, Debug)]
pub(crate) struct HardwareBudget {
    pub(crate) chip_label: String,
    pub(crate) budget_bytes: u64,
    pub(crate) budget_source: String,
    pub(crate) total_ram_bytes: u64,
    pub(crate) headroom_now_bytes: Option<u64>,
    pub(crate) peak_gb_s: Option<f64>,
    pub(crate) is_apple_silicon: bool,
    pub(crate) metal_wired_limit: Option<u64>,
    pub(crate) discrete_vram_bytes: Option<u64>,
    pub(crate) has_nvidia: bool,
}

fn is_apple_silicon(sample: &Sample) -> bool {
    sample
        .metal
        .device_name
        .as_deref()
        .is_some_and(|name| name.contains("Apple"))
        || sample
            .mlx
            .device_name
            .as_deref()
            .is_some_and(|name| name.contains("Apple"))
}

impl HardwareBudget {
    pub(crate) fn from_sample(sample: &Sample) -> Self {
        let apple = is_apple_silicon(sample);
        let peak_gb_s = chip_facts::of_sample(sample).map(|bw| bw.gb_s);
        let metal_wired_limit = sample.metal.resource_limit.or(sample.mlx.resource_limit);
        let memory_pool = match crate::gpu::memory(&sample.gpus) {
            crate::gpu::Memory::Unknown if apple => crate::gpu::Memory::Shared,
            pool => pool,
        };
        let headroom_now_bytes =
            memory_headroom::left_for(sample, memory_pool).map(|left| left.bytes());
        let total_ram_bytes = sample.total_memory;

        let discrete_gpus: Vec<_> = sample.gpus.iter().filter(|gpu| !gpu.unified).collect();
        let has_nvidia = sample.gpus.iter().any(|gpu| gpu.vendor == Vendor::Nvidia);
        let discrete_vram_total: u64 = discrete_gpus.iter().filter_map(|gpu| gpu.total).sum();

        let (chip_label, budget_bytes, budget_source, discrete_vram_bytes) =
            if !discrete_gpus.is_empty() && discrete_vram_total > 0 {
                let first = &discrete_gpus[0].name;
                let chip = if discrete_gpus.len() > 1 {
                    format!("{}× {}", discrete_gpus.len(), first)
                } else {
                    first.clone()
                };
                let source = if discrete_gpus.len() > 1 {
                    format!("{} GPU VRAM", discrete_gpus.len())
                } else {
                    "GPU VRAM".into()
                };
                (chip, discrete_vram_total, source, Some(discrete_vram_total))
            } else if apple {
                let name = sample
                    .metal
                    .device_name
                    .as_deref()
                    .or(sample.mlx.device_name.as_deref())
                    .unwrap_or("Apple Silicon");
                let chip = match sample.metal.gpu_cores {
                    Some(cores) => format!("{name} · {cores}c GPU"),
                    None => name.to_owned(),
                };
                let (budget, source) = match metal_wired_limit {
                    Some(limit) if limit > 0 => {
                        let capped = if total_ram_bytes > 0 {
                            limit.min(total_ram_bytes)
                        } else {
                            limit
                        };
                        (capped, "Metal wired limit".into())
                    }
                    _ => {
                        // Default macOS Metal cap is ~75% of unified RAM (~67% <= 24 GiB).
                        let share = if total_ram_bytes <= 24 * (1 << 30) {
                            67
                        } else {
                            75
                        };
                        (
                            total_ram_bytes.saturating_mul(share) / 100,
                            format!("{share}% unified RAM"),
                        )
                    }
                };
                (chip, budget, source, None)
            } else if let Some(unified_gpu) = sample.gpus.iter().find(|gpu| gpu.unified) {
                let budget = unified_gpu
                    .limits
                    .ram_limit
                    .unwrap_or_else(|| total_ram_bytes.saturating_mul(75) / 100);
                (
                    unified_gpu.name.clone(),
                    budget,
                    "unified GPU pool".into(),
                    None,
                )
            } else {
                let reserve = (total_ram_bytes / 5).max(4 * (1 << 30));
                let budget = total_ram_bytes.saturating_sub(reserve);
                (
                    "Host CPU / RAM".into(),
                    budget,
                    "usable host RAM".into(),
                    None,
                )
            };

        Self {
            chip_label,
            budget_bytes,
            budget_source,
            total_ram_bytes,
            headroom_now_bytes,
            peak_gb_s,
            is_apple_silicon: apple,
            metal_wired_limit,
            discrete_vram_bytes,
            has_nvidia,
        }
    }

    /// Safe target ceiling for weights + KV + overhead (leaves OS/driver room).
    pub(crate) fn usable_bytes(&self) -> u64 {
        self.budget_bytes.saturating_sub(RUNTIME_OVERHEAD_BYTES)
    }
}

/// Whether a model+quant fits on this server at the chosen context & slots.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FitGrade {
    /// <= 85% of server budget: comfortable room for context growth & OS.
    Comfortable,
    /// 85%–100% of server budget: fits, but little slack before swap/OOM.
    Tight,
    /// > 100% of server budget: spills to CPU/disk or fails to load.
    Overflow,
}

/// Fit estimate for one (model tier, quantization) cell.
#[derive(Clone, Debug)]
pub(crate) struct QuantFit {
    pub(crate) tier: QuantTier,
    pub(crate) total_bytes: u64,
    pub(crate) budget_pct: f64,
    pub(crate) est_tps: Option<f64>,
    pub(crate) grade: FitGrade,
}

/// One row of the Model & Quant Fit table.
#[derive(Clone, Debug)]
pub(crate) struct ModelFitRow {
    pub(crate) name: String,
    pub(crate) detail: String,
    pub(crate) is_live: bool,
    pub(crate) fits: [QuantFit; 4],
    /// Index into `fits` of the highest-quality quant that fits (`Comfortable` or `Tight`).
    pub(crate) best_fit: Option<usize>,
}

struct ReferenceModel {
    name: &'static str,
    detail: &'static str,
    total_params_b: f64,
    active_params_b: f64,
    kv_fp16_kib_per_tok: f64,
    min_budget_gib: u64,
}

const REFERENCE_MODELS: [ReferenceModel; 7] = [
    ReferenceModel {
        name: "8B dense",
        detail: "Qwen3 / Llama-3",
        total_params_b: 8.0,
        active_params_b: 8.0,
        kv_fp16_kib_per_tok: 128.0,
        min_budget_gib: 0,
    },
    ReferenceModel {
        name: "14B dense",
        detail: "Qwen3 / Gemma-3",
        total_params_b: 14.0,
        active_params_b: 14.0,
        kv_fp16_kib_per_tok: 160.0,
        min_budget_gib: 0,
    },
    ReferenceModel {
        name: "32B dense",
        detail: "Qwen3-32B / 27B",
        total_params_b: 32.0,
        active_params_b: 32.0,
        kv_fp16_kib_per_tok: 256.0,
        min_budget_gib: 0,
    },
    ReferenceModel {
        name: "35B MoE",
        detail: "3B active",
        total_params_b: 35.0,
        active_params_b: 3.0,
        kv_fp16_kib_per_tok: 96.0,
        min_budget_gib: 0,
    },
    ReferenceModel {
        name: "70B dense",
        detail: "Llama-3.3 / Qwen",
        total_params_b: 70.0,
        active_params_b: 70.0,
        kv_fp16_kib_per_tok: 320.0,
        min_budget_gib: 0,
    },
    ReferenceModel {
        name: "120B MoE",
        detail: "12B active",
        total_params_b: 120.0,
        active_params_b: 12.0,
        kv_fp16_kib_per_tok: 192.0,
        min_budget_gib: 48,
    },
    ReferenceModel {
        name: "235B MoE",
        detail: "22B active",
        total_params_b: 235.0,
        active_params_b: 22.0,
        kv_fp16_kib_per_tok: 256.0,
        min_budget_gib: 96,
    },
];

#[derive(Clone, Copy)]
struct FitContext<'a> {
    budget: &'a HardwareBudget,
    context_tokens: u64,
    kv_precision: KvPrecision,
    concurrency: u8,
}

#[derive(Clone, Copy)]
struct ModelGeometry {
    total_params_b: f64,
    active_params_b: f64,
    kv_fp16_bytes_per_tok: f64,
}

fn evaluate_quant(geom: ModelGeometry, tier: QuantTier, ctx: FitContext<'_>) -> QuantFit {
    let weights_bytes = (geom.total_params_b * 1e9 * tier.bytes_per_param()).round() as u64;
    let kv_per_tok = geom.kv_fp16_bytes_per_tok * ctx.kv_precision.factor();
    let kv_bytes =
        (kv_per_tok * ctx.context_tokens as f64 * f64::from(ctx.concurrency)).round() as u64;
    let total_bytes = weights_bytes
        .saturating_add(kv_bytes)
        .saturating_add(RUNTIME_OVERHEAD_BYTES);
    let budget_pct = if ctx.budget.budget_bytes > 0 {
        total_bytes as f64 / ctx.budget.budget_bytes as f64 * 100.0
    } else {
        0.0
    };
    let grade = if ctx.budget.budget_bytes == 0 || total_bytes > ctx.budget.budget_bytes {
        FitGrade::Overflow
    } else if (total_bytes as f64) <= ctx.budget.budget_bytes as f64 * COMFORTABLE_SHARE {
        FitGrade::Comfortable
    } else {
        FitGrade::Tight
    };
    let est_tps = ctx.budget.peak_gb_s.and_then(|peak| {
        // Active weights + half-context KV read per decode token.
        let active_weights = geom.active_params_b * 1e9 * tier.bytes_per_param();
        let active_kv = kv_per_tok * (ctx.context_tokens as f64 * 0.5);
        let bytes_per_tok = active_weights + active_kv;
        if bytes_per_tok <= 0.0 {
            return None;
        }
        // Per-request decode slows gently with concurrent streams sharing bandwidth.
        let conc_divisor = 1.0 + (f64::from(ctx.concurrency.saturating_sub(1))) * 0.65;
        let sustained_bps = peak * 1e9 * SUSTAINED_BANDWIDTH_SHARE;
        let tps = (sustained_bps / bytes_per_tok) / conc_divisor;
        (tps.is_finite() && tps > 0.0).then_some(tps)
    });
    QuantFit {
        tier,
        total_bytes,
        budget_pct,
        est_tps,
        grade,
    }
}

fn build_fit_row(
    name: String,
    detail: String,
    is_live: bool,
    geom: ModelGeometry,
    ctx: FitContext<'_>,
) -> ModelFitRow {
    let fits = QuantTier::ALL.map(|tier| evaluate_quant(geom, tier, ctx));
    // Prefer the highest quality quant that fits comfortably; else tightest fit.
    let best_fit = fits
        .iter()
        .rposition(|fit| fit.grade == FitGrade::Comfortable)
        .or_else(|| fits.iter().rposition(|fit| fit.grade == FitGrade::Tight));
    ModelFitRow {
        name,
        detail,
        is_live,
        fits,
        best_fit,
    }
}

fn live_model_row(sample: &Sample, ctx: FitContext<'_>) -> Option<ModelFitRow> {
    if sample.llm_model.is_empty() || sample.llm_model == "—" || sample.llm_model == "none" {
        return None;
    }
    let facts = &sample.model;
    let total_params_b = facts
        .parameters
        .filter(|params| *params > 0)
        .map(|params| params as f64 / 1e9)
        .or_else(|| {
            // Infer approximate parameter count from observed resident weights + bpw.
            let size = facts
                .resident_weights_bytes
                .or(facts.loaded_bytes)
                .or(sample.llm_model_size)
                .filter(|size| *size > 0)?;
            let bpp = facts
                .bits_per_weight
                .filter(|bpw| *bpw > 1.0)
                .map(|bpw| bpw / 8.0)
                .unwrap_or(0.58);
            Some((size as f64 / bpp) / 1e9)
        })?;
    let active_params_b = facts
        .active_parameters
        .filter(|params| *params > 0)
        .map(|params| params as f64 / 1e9)
        .unwrap_or(total_params_b);
    let kv_fp16_bytes = facts
        .kv_bytes_per_token()
        .map(|kv| {
            // Normalize reported KV bytes back to FP16 so the KvPrecision selector scales cleanly.
            let current_scale = match facts.kv_bytes_per_element {
                Some(bpe) if bpe > 0.0 => (bpe / 2.0).clamp(0.25, 1.0),
                _ => 1.0,
            };
            kv as f64 / current_scale
        })
        .unwrap_or_else(|| {
            // Reasonable GQA estimate scaled by model size.
            if active_params_b < total_params_b * 0.4 {
                96.0 * 1024.0
            } else if total_params_b <= 10.0 {
                128.0 * 1024.0
            } else if total_params_b <= 20.0 {
                160.0 * 1024.0
            } else {
                256.0 * 1024.0
            }
        });
    let short_name = sample
        .llm_model
        .rsplit('/')
        .next()
        .unwrap_or(&sample.llm_model);
    let detail = match (&facts.quantization, facts.experts) {
        (Some(quant), Some(_)) => format!(
            "{quant} · {:.0}B/{:.0}B act",
            total_params_b, active_params_b
        ),
        (Some(quant), None) => format!("{quant} · {:.0}B", total_params_b),
        (None, Some(_)) => format!("live · {:.0}B/{:.0}B act", total_params_b, active_params_b),
        (None, None) => format!("live · {:.0}B", total_params_b),
    };
    Some(build_fit_row(
        format!("★ {short_name}"),
        detail,
        true,
        ModelGeometry {
            total_params_b,
            active_params_b,
            kv_fp16_bytes_per_tok: kv_fp16_bytes,
        },
        ctx,
    ))
}

/// Priority tier of one parameter recommendation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AdviceImpact {
    /// Directly triggered by a live measured bottleneck on this server.
    LiveAction,
    /// High performance or memory impact for this engine and hardware.
    High,
    /// Moderate tuning improvement or workload trade-off.
    Medium,
}

/// One actionable parameter recommendation for the selected engine.
#[derive(Clone, Debug)]
pub(crate) struct AdviceItem {
    pub(crate) impact: AdviceImpact,
    pub(crate) parameter: String,
    pub(crate) value: String,
    pub(crate) effect: String,
    pub(crate) reason: String,
}

/// Complete computed view model for the `4 Advisor` tab.
#[derive(Clone, Debug)]
pub(crate) struct AdvisorReport {
    pub(crate) engine: EngineKind,
    pub(crate) engine_is_live: bool,
    pub(crate) live_summary: Option<String>,
    pub(crate) budget: HardwareBudget,
    pub(crate) context_tokens: u64,
    pub(crate) kv_precision: KvPrecision,
    pub(crate) concurrency: u8,
    pub(crate) sample_kv_bytes: u64,
    pub(crate) kv_savings_vs_fp16: u64,
    pub(crate) fit_rows: Vec<ModelFitRow>,
    pub(crate) advice: Vec<AdviceItem>,
    pub(crate) headline_recommendation: String,
}

impl AdvisorReport {
    pub(crate) fn build(sample: &Sample, limits: &[Limit], state: &AdvisorState) -> Self {
        let (engine, engine_is_live) = state.resolved_engine(sample);
        let budget = HardwareBudget::from_sample(sample);
        let context_tokens = state.context_tokens();
        let kv_precision = state.kv_precision;
        let concurrency = state.concurrency();

        let fit_ctx = FitContext {
            budget: &budget,
            context_tokens,
            kv_precision,
            concurrency,
        };
        let mut fit_rows = Vec::new();
        if let Some(live) = live_model_row(sample, fit_ctx) {
            fit_rows.push(live);
        }
        let budget_gib = budget.budget_bytes / (1 << 30);
        for reference in &REFERENCE_MODELS {
            if budget_gib < reference.min_budget_gib {
                continue;
            }
            fit_rows.push(build_fit_row(
                reference.name.into(),
                reference.detail.into(),
                false,
                ModelGeometry {
                    total_params_b: reference.total_params_b,
                    active_params_b: reference.active_params_b,
                    kv_fp16_bytes_per_tok: reference.kv_fp16_kib_per_tok * 1024.0,
                },
                fit_ctx,
            ));
        }

        // Representative KV footprint for the top budget bar (live model or 32B/14B tier).
        let ref_kv_fp16 = sample
            .model
            .kv_bytes_per_token()
            .map(|kv| {
                let scale = sample
                    .model
                    .kv_bytes_per_element
                    .filter(|bpe| *bpe > 0.0)
                    .map(|bpe| (bpe / 2.0).clamp(0.25, 1.0))
                    .unwrap_or(1.0);
                kv as f64 / scale
            })
            .unwrap_or(if budget_gib >= 32 {
                192.0 * 1024.0
            } else {
                128.0 * 1024.0
            });
        let fp16_kv_bytes =
            (ref_kv_fp16 * context_tokens as f64 * f64::from(concurrency)).round() as u64;
        let sample_kv_bytes =
            (ref_kv_fp16 * kv_precision.factor() * context_tokens as f64 * f64::from(concurrency))
                .round() as u64;
        let kv_savings_vs_fp16 = fp16_kv_bytes.saturating_sub(sample_kv_bytes);

        let live_summary = build_live_summary(sample);
        let advice = build_advice(
            engine,
            engine_is_live,
            sample,
            limits,
            &budget,
            context_tokens,
            kv_precision,
            concurrency,
            sample_kv_bytes,
            kv_savings_vs_fp16,
        );
        let headline_recommendation = build_headline(
            engine,
            &budget,
            &fit_rows,
            context_tokens,
            kv_precision,
            concurrency,
        );

        Self {
            engine,
            engine_is_live,
            live_summary,
            budget,
            context_tokens,
            kv_precision,
            concurrency,
            sample_kv_bytes,
            kv_savings_vs_fp16,
            fit_rows,
            advice,
            headline_recommendation,
        }
    }
}

fn build_live_summary(sample: &Sample) -> Option<String> {
    if sample.llm_provider == "none" || sample.llm_model.is_empty() || sample.llm_model == "—" {
        return None;
    }
    let short_model = sample
        .llm_model
        .rsplit('/')
        .next()
        .unwrap_or(&sample.llm_model);
    let mut parts = vec![format!("{} · {short_model}", sample.llm_provider)];
    if let Some(quant) = &sample.model.quantization {
        parts.push(quant.clone());
    }
    if let Some(tps) = sample.llm_generation_tps.filter(|tps| *tps > 0.0) {
        parts.push(format!("{tps:.1} tok/s"));
    }
    if let Some(est) = efficiency::of_sample(sample) {
        parts.push(format!("{:.0}% of {}", est.share * 100.0, est.peak.label()));
    }
    if let Some(cache) = sample.llm_prefix_hit_rate.or(sample.llm_cache_efficiency) {
        parts.push(format!("cache {:.0}%", cache));
    }
    Some(parts.join(" · "))
}

fn build_headline(
    engine: EngineKind,
    budget: &HardwareBudget,
    fit_rows: &[ModelFitRow],
    context_tokens: u64,
    kv_precision: KvPrecision,
    concurrency: u8,
) -> String {
    let family = engine.quant_family();
    let best = fit_rows
        .iter()
        .filter(|row| !row.is_live)
        .filter_map(|row| {
            let idx = row.best_fit?;
            let fit = &row.fits[idx];
            (fit.grade == FitGrade::Comfortable).then_some((row, fit))
        })
        .next_back();
    match best {
        Some((row, fit)) => {
            let speed = fit
                .est_tps
                .map(|tps| format!(" (~{tps:.0} tok/s)"))
                .unwrap_or_default();
            format!(
                "Sweet spot: {} at {}{} · {} ctx × {} ({})",
                row.name,
                fit.tier.label(family),
                speed,
                compact_tokens(context_tokens),
                concurrency,
                kv_precision.label(engine),
            )
        }
        None => format!(
            "Tight budget ({}): prefer 4-bit ≤8B, {} KV and 1 slot",
            bytes(budget.budget_bytes),
            KvPrecision::Int4.label(engine),
        ),
    }
}

fn recommended_slots(budget: &HardwareBudget) -> u8 {
    let gib = budget.budget_bytes / (1 << 30);
    if gib >= 128 {
        4
    } else if gib >= 48 {
        2
    } else {
        1
    }
}

#[allow(clippy::too_many_arguments)]
fn build_advice(
    engine: EngineKind,
    engine_is_live: bool,
    sample: &Sample,
    limits: &[Limit],
    budget: &HardwareBudget,
    context_tokens: u64,
    kv_precision: KvPrecision,
    concurrency: u8,
    sample_kv_bytes: u64,
    kv_savings_vs_fp16: u64,
) -> Vec<AdviceItem> {
    let mut items = Vec::new();
    let ctx_label = compact_tokens(context_tokens);
    let rec_slots = recommended_slots(budget);
    let total_ctx = context_tokens.saturating_mul(u64::from(concurrency));

    // 1. Live-measured bottleneck callouts (pinned at the top when active).
    if engine_is_live {
        if limits.iter().any(|limit| limit.id == "weights_from_disk") || sample.disk.weights > 0 {
            items.push(AdviceItem {
                impact: AdviceImpact::LiveAction,
                parameter: "Weight size (active spill)".into(),
                value: format!("Drop 1 quant step ({})", QuantTier::Q4.label(engine.quant_family())),
                effect: "Stops disk reads during decode".into(),
                reason: "Weights are being read from disk while answering; a smaller quant keeps them resident.".into(),
            });
        }
        if sample.llm_model_offloaded.is_some_and(|off| off > 0)
            && crate::gpu_findings::offloaded_beyond_table(sample) != Some(0)
        {
            items.push(AdviceItem {
                impact: AdviceImpact::LiveAction,
                parameter: "GPU layer offload".into(),
                value: "100% GPU (smaller quant / ctx)".into(),
                effect: "Avoids CPU bandwidth cliff".into(),
                reason: format!(
                    "{} of the model is offloaded outside GPU memory, slowing every token.",
                    bytes(sample.llm_model_offloaded.unwrap_or(0))
                ),
            });
        }
        if sample.pressure == "RED"
            || sample.pressure == "YELLOW"
            || limits.iter().any(|limit| limit.id == "memory_pressure")
        {
            items.push(AdviceItem {
                impact: AdviceImpact::LiveAction,
                parameter: "Memory headroom".into(),
                value: format!("Keep model+KV ≤ {}", bytes(budget.usable_bytes())),
                effect: "Clears OS pressure & swap".into(),
                reason: format!(
                    "Host pressure is {}; reduce context, quantize KV or close competing apps.",
                    sample.pressure.to_lowercase()
                ),
            });
        }
        if limits.iter().any(|limit| limit.id == "lost_cache")
            || sample
                .llm_prefix_hit_rate
                .or(sample.llm_cache_efficiency)
                .is_some_and(|hit| hit < 50.0)
        {
            items.push(AdviceItem {
                impact: AdviceImpact::LiveAction,
                parameter: "Prefix / KV cache".into(),
                value: "Enable & keep warm".into(),
                effect: "Cuts prompt TTFT 3–10×".into(),
                reason:
                    "Low prefix hit rate or cache evictions are forcing full prompt recomputes."
                        .into(),
            });
        }
        if sample.thermal_state.limited() {
            items.push(AdviceItem {
                impact: AdviceImpact::LiveAction,
                parameter: "Thermal throttling".into(),
                value: "Improve airflow / cap concurrency".into(),
                effect: "Restores full GPU clocks".into(),
                reason: format!(
                    "Host thermal state is {}; sustained load is holding clocks back.",
                    sample.thermal
                ),
            });
        }
    }

    // 2. Host-level macOS Metal wired limit guidance (applies to Apple Silicon engines).
    if budget.is_apple_silicon && budget.total_ram_bytes > 0 {
        let target_mb = (budget.total_ram_bytes * 82 / 100) / (1024 * 1024);
        let current_pct = budget
            .metal_wired_limit
            .map(|limit| limit as f64 / budget.total_ram_bytes as f64 * 100.0);
        match current_pct {
            Some(pct) if pct >= 80.0 => {
                items.push(AdviceItem {
                    impact: AdviceImpact::Medium,
                    parameter: "iogpu.wired_limit_mb".into(),
                    value: format!(
                        "already {} ({pct:.0}% RAM) ✓",
                        bytes(budget.metal_wired_limit.unwrap_or(0))
                    ),
                    effect: "High Metal ceiling active".into(),
                    reason: "Leave ~12–18% RAM for macOS so the kernel avoids swapping.".into(),
                });
            }
            _ => {
                items.push(AdviceItem {
                    impact: AdviceImpact::High,
                    parameter: "iogpu.wired_limit_mb".into(),
                    value: format!("sudo sysctl iogpu.wired_limit_mb={target_mb}"),
                    effect: "Unlocks ~82% RAM for GPU".into(),
                    reason: "macOS defaults to ~67–75% wired RAM; raising it lets larger quants stay in GPU.".into(),
                });
            }
        }
    }

    // 3. Engine-specific optimization parameters (all 17 supported engines).
    let kv_save_note = if kv_savings_vs_fp16 > 0 {
        format!(
            "Saves {} KV at {ctx_label}×{concurrency}",
            bytes(kv_savings_vs_fp16)
        )
    } else {
        format!(
            "KV uses ~{} at {ctx_label}×{concurrency}",
            bytes(sample_kv_bytes)
        )
    };

    match engine {
        EngineKind::Omlx => {
            items.push(AdviceItem {
                impact: AdviceImpact::High,
                parameter: "turboquant_kv_enabled".into(),
                value: format!(
                    "true · bits={}",
                    if kv_precision == KvPrecision::Int4 {
                        4
                    } else {
                        8
                    }
                ),
                effect: kv_save_note,
                reason:
                    "Quantizes KV cache on oMLX's MLX engine so long contexts avoid OS pressure."
                        .into(),
            });
            items.push(AdviceItem {
                impact: AdviceImpact::High,
                parameter: "max_concurrent_requests".into(),
                value: format!("{rec_slots} (now {concurrency})"),
                effect: "Balances TTFT vs decode tok/s".into(),
                reason:
                    "Each extra concurrent request multiplies live KV and splits memory bandwidth."
                        .into(),
            });
            items.push(AdviceItem {
                impact: AdviceImpact::High,
                parameter: "draft_model (speculative)".into(),
                value: "Enable small 0.5B–1.5B draft".into(),
                effect: "+1.5–2.3× decode tok/s".into(),
                reason:
                    "Bypasses memory-bandwidth ceiling on single-user coding & structured output."
                        .into(),
            });
            items.push(AdviceItem {
                impact: AdviceImpact::Medium,
                parameter: "paged_cache / SSD cache".into(),
                value: "Enable prefix disk cache".into(),
                effect: "Preserves warm multi-turn KV".into(),
                reason:
                    "Reuses long agent system prompts across turns instead of recomputing prefill."
                        .into(),
            });
            items.push(AdviceItem {
                impact: AdviceImpact::Medium,
                parameter: "engine backend".into(),
                value: "Splash for GGUF · MLX for 4/6-bit".into(),
                effect: "Matches model format to fastest kernel".into(),
                reason:
                    "Use Splash when serving GGUF with DFlash drafting; native MLX for safetensors."
                        .into(),
            });
        }
        EngineKind::Splash => {
            items.push(AdviceItem {
                impact: AdviceImpact::High,
                parameter: "DFlash draft model".into(),
                value: "--draft-model <matched DFlash>".into(),
                effect: "+1.8–3.0× decode tok/s".into(),
                reason: "Draft acceptance ≥40% multiplies tokens per memory pass on bandwidth-bound Macs.".into(),
            });
            items.push(AdviceItem {
                impact: AdviceImpact::High,
                parameter: "KV cache pages (int8)".into(),
                value: format!(
                    "int8 active · ~{} @ {ctx_label}×{concurrency}",
                    bytes(sample_kv_bytes)
                ),
                effect: "Half the RAM of BF16 KV".into(),
                reason:
                    "Splash stores paged int8 KV with 1/64 scale overhead; size max_context to fit."
                        .into(),
            });
            items.push(AdviceItem {
                impact: AdviceImpact::High,
                parameter: "max_concurrency (lanes)".into(),
                value: format!("{rec_slots}–{} lanes", rec_slots + 1),
                effect: "Bounds fixed per-lane state".into(),
                reason: "Every active lane reserves recurrent/draft state cells; excess lanes tighten KV room.".into(),
            });
            items.push(AdviceItem {
                impact: AdviceImpact::Medium,
                parameter: "Weight quant (GGUF)".into(),
                value: "Q4_K_M or IQ4_NL / Q6_K".into(),
                effect: "Keeps all layers in Metal".into(),
                reason: "Avoid spilling experts to disk; MoE 4-bit hits near-peak bandwidth with low RAM.".into(),
            });
        }
        EngineKind::LlamaCpp => {
            items.push(AdviceItem {
                impact: AdviceImpact::High,
                parameter: "-ngl 99".into(),
                value: "Offload 100% layers to GPU".into(),
                effect: "Eliminates CPU RAM bottleneck".into(),
                reason: "Even 2–3 CPU layers collapse decode tok/s on discrete GPUs; drop quant before offloading.".into(),
            });
            items.push(AdviceItem {
                impact: AdviceImpact::High,
                parameter: "-fa on -ctk q8_0 -ctv q8_0".into(),
                value: if kv_precision == KvPrecision::Int4 {
                    "-fa on -ctk q4_0 -ctv q4_0".into()
                } else {
                    "-fa on -ctk q8_0 -ctv q8_0".into()
                },
                effect: kv_save_note,
                reason: "Flash Attention enables quantized K/V cache, cutting upfront KV allocation in half.".into(),
            });
            items.push(AdviceItem {
                impact: AdviceImpact::High,
                parameter: "-c / -np (slots)".into(),
                value: format!("-c {total_ctx} -np {concurrency}"),
                effect: format!("{} per slot reserved at load", ctx_label),
                reason: "llama-server divides -c across -np slots upfront; oversized -c wastes GPU memory.".into(),
            });
            items.push(AdviceItem {
                impact: AdviceImpact::Medium,
                parameter: "-b / -ub (prefill batch)".into(),
                value: "-b 2048 -ub 512".into(),
                effect: "+20–40% faster prompt prefill".into(),
                reason:
                    "Larger micro-batches saturate GPU matrix units during long prompt ingestion."
                        .into(),
            });
            items.push(AdviceItem {
                impact: AdviceImpact::Medium,
                parameter: "--metrics --cache-reuse 256".into(),
                value: "Enable prefix reuse & live stats".into(),
                effect: "Faster multi-turn + live mlxtop".into(),
                reason: "Reuses prompt prefixes across turns and lets mlxtop poll without waking idle slots.".into(),
            });
        }
        EngineKind::Ollama => {
            items.push(AdviceItem {
                impact: AdviceImpact::High,
                parameter: "OLLAMA_FLASH_ATTENTION".into(),
                value: "1".into(),
                effect: "Faster attention & unlocks KV quant".into(),
                reason: "Required prerequisite before OLLAMA_KV_CACHE_TYPE takes effect.".into(),
            });
            items.push(AdviceItem {
                impact: AdviceImpact::High,
                parameter: "OLLAMA_KV_CACHE_TYPE".into(),
                value: if kv_precision == KvPrecision::Int4 {
                    "q4_0".into()
                } else {
                    "q8_0".into()
                },
                effect: kv_save_note,
                reason: "Cuts Ollama's upfront KV buffer by ~48% (q8_0) or ~72% (q4_0) with minimal quality loss.".into(),
            });
            items.push(AdviceItem {
                impact: AdviceImpact::High,
                parameter: "OLLAMA_NUM_PARALLEL & num_ctx".into(),
                value: format!("PARALLEL={rec_slots} · num_ctx={context_tokens}"),
                effect: "Prevents silent KV explosion".into(),
                reason: "Ollama multiplies num_ctx by OLLAMA_NUM_PARALLEL at load; default 4× eats 4× KV RAM.".into(),
            });
            items.push(AdviceItem {
                impact: AdviceImpact::Medium,
                parameter: "OLLAMA_MAX_LOADED_MODELS".into(),
                value: "1".into(),
                effect: "Dedicates full budget to active model".into(),
                reason: "Stops background models from forcing the primary model to split onto CPU."
                    .into(),
            });
        }
        EngineKind::LmStudio => {
            items.push(AdviceItem {
                impact: AdviceImpact::High,
                parameter: "GPU Offload + Offload KV".into(),
                value: "Max layers · KV offload ON".into(),
                effect: "Keeps full model in GPU/Metal".into(),
                reason: "Partial CPU offload drops speed sharply; pick Q4_K_M/MLX 4-bit instead of splitting.".into(),
            });
            items.push(AdviceItem {
                impact: AdviceImpact::High,
                parameter: "Flash Attention + KV Quant".into(),
                value: format!(
                    "Flash ON · K/V = {}",
                    if kv_precision == KvPrecision::Int4 {
                        "Q4_0"
                    } else {
                        "Q8_0"
                    }
                ),
                effect: kv_save_note,
                reason:
                    "Halves context memory so 32k–64k windows fit cleanly alongside larger models."
                        .into(),
            });
            items.push(AdviceItem {
                impact: AdviceImpact::High,
                parameter: "Context Length & Concurrency".into(),
                value: format!("ctx {ctx_label} · max concurrent {rec_slots}"),
                effect: "Avoids upfront OOM / swap".into(),
                reason: "LM Studio allocates context upfront for GGUF; keep concurrency at 1–2 on unified RAM.".into(),
            });
            items.push(AdviceItem {
                impact: AdviceImpact::Medium,
                parameter: "MLX vs GGUF runtime".into(),
                value: if budget.is_apple_silicon {
                    "Prefer MLX 4-bit / 6-bit".into()
                } else {
                    "Use GGUF Q4_K_M / Q6_K".into()
                },
                effect: "10–25% faster decode on native backend".into(),
                reason: "MLX avoids GGUF dequantization overhead on Apple Silicon; llama.cpp leads on CUDA/Vulkan.".into(),
            });
        }
        EngineKind::Vllm => {
            items.push(AdviceItem {
                impact: AdviceImpact::High,
                parameter: "--gpu-memory-utilization".into(),
                value: if budget.discrete_vram_bytes.is_some() {
                    "0.90 (0.85 if shared GPU)".into()
                } else {
                    "0.85".into()
                },
                effect: "Maximizes paged KV cache blocks".into(),
                reason: "Allocates all spare VRAM to PagedAttention so high concurrency avoids preemptions.".into(),
            });
            items.push(AdviceItem {
                impact: AdviceImpact::High,
                parameter: "--kv-cache-dtype".into(),
                value: if budget.has_nvidia { "fp8".into() } else { "auto".into() },
                effect: kv_save_note,
                reason: "FP8 KV doubles context & batch capacity on Ada/Hopper/Blackwell with negligible perplexity cost.".into(),
            });
            items.push(AdviceItem {
                impact: AdviceImpact::High,
                parameter: "--enable-prefix-caching".into(),
                value: "ON + --enable-chunked-prefill".into(),
                effect: "3–10× faster TTFT · smooth ITL".into(),
                reason: "Reuses shared system/tool prompts and prevents long prefills from stalling active decodes.".into(),
            });
            items.push(AdviceItem {
                impact: AdviceImpact::High,
                parameter: "--max-model-len & --max-num-seqs".into(),
                value: format!(
                    "--max-model-len {context_tokens} --max-num-seqs {}",
                    rec_slots.max(4) * 4
                ),
                effect: "Prevents KV pool starvation".into(),
                reason: "Caps worst-case reservation so scheduler never preempts running requests."
                    .into(),
            });
            items.push(AdviceItem {
                impact: AdviceImpact::Medium,
                parameter: "--quantization".into(),
                value: "fp8 (Hopper/Ada) or awq_marlin".into(),
                effect: "1.6–2.0× decode tok/s vs BF16".into(),
                reason: "Marlin 4-bit and native FP8 kernels read half to a quarter of the weight bytes per token.".into(),
            });
        }
        EngineKind::Sglang => {
            items.push(AdviceItem {
                impact: AdviceImpact::High,
                parameter: "--mem-fraction-static".into(),
                value: "0.88 (0.82 if shared GPU)".into(),
                effect: "Sizes RadixAttention KV pool".into(),
                reason: "Leaves headroom for CUDA graphs & activations while maximizing cached prompt trees.".into(),
            });
            items.push(AdviceItem {
                impact: AdviceImpact::High,
                parameter: "--kv-cache-dtype".into(),
                value: "fp8_e5m2".into(),
                effect: kv_save_note,
                reason: "Doubles RadixAttention tree retention for multi-turn coding agents."
                    .into(),
            });
            items.push(AdviceItem {
                impact: AdviceImpact::High,
                parameter: "--schedule-policy lpm".into(),
                value: "lpm + --chunked-prefill-size 8192".into(),
                effect: "Maximizes prefix cache hits".into(),
                reason: "Longest-prefix-match scheduling batches requests sharing the same cached system prompt.".into(),
            });
            items.push(AdviceItem {
                impact: AdviceImpact::Medium,
                parameter: "--speculative-algorithm".into(),
                value: "EAGLE / NEXTN (MTP)".into(),
                effect: "+1.5–2.2× single-stream tok/s".into(),
                reason: "Accelerates memory-bound decode without extra VRAM when model ships MTP/EAGLE heads.".into(),
            });
        }
        EngineKind::MlxLm => {
            items.push(AdviceItem {
                impact: AdviceImpact::High,
                parameter: "--kv-bits & --kv-group-size".into(),
                value: format!(
                    "--kv-bits {} --kv-group-size 64",
                    if kv_precision == KvPrecision::Int4 { 4 } else { 8 }
                ),
                effect: kv_save_note,
                reason: "Quantizes MLX KV cache past --quantized-kv-start 512 to prevent long-context swap.".into(),
            });
            items.push(AdviceItem {
                impact: AdviceImpact::High,
                parameter: "Weight format".into(),
                value: "MLX 4-bit / mxfp4 (6-bit if fits)".into(),
                effect: "2× faster decode than 8-bit".into(),
                reason: "Apple Silicon decode is strictly memory-bandwidth bound; fewer bits = higher tok/s.".into(),
            });
            items.push(AdviceItem {
                impact: AdviceImpact::High,
                parameter: "--draft-model".into(),
                value: "Pair 0.5B–1.5B MLX 4-bit draft".into(),
                effect: "+1.5–2.2× decode tok/s".into(),
                reason: "Verifies multiple tokens per weight read on single-request workloads."
                    .into(),
            });
            items.push(AdviceItem {
                impact: AdviceImpact::Medium,
                parameter: "--max-kv-size".into(),
                value: format!("{context_tokens} (rotating cap)"),
                effect: "Hard-caps KV memory growth".into(),
                reason: "Prevents unbounded context from pushing macOS into memory compression."
                    .into(),
            });
        }
        EngineKind::MlxServe => {
            items.push(AdviceItem {
                impact: AdviceImpact::High,
                parameter: "KV cache quantization".into(),
                value: format!(
                    "--kv-bits {} (group 64)",
                    if kv_precision == KvPrecision::Int4 {
                        4
                    } else {
                        8
                    }
                ),
                effect: kv_save_note,
                reason: "Cuts per-session KV footprint under continuous batching.".into(),
            });
            items.push(AdviceItem {
                impact: AdviceImpact::High,
                parameter: "Concurrency & batching".into(),
                value: format!("max {rec_slots} active sequences"),
                effect: "Keeps latency steady under load".into(),
                reason: "Continuous batching scales aggregate throughput, but >2–4 sequences starve unified RAM.".into(),
            });
            items.push(AdviceItem {
                impact: AdviceImpact::Medium,
                parameter: "Prefix cache + --metrics".into(),
                value: "Enable prefix cache & --metrics".into(),
                effect: "Faster TTFT + live per-request stats".into(),
                reason: "Reuses agent prompts and exposes live queues/rates to mlxtop (sushi needs no flag).".into(),
            });
        }
        EngineKind::KoboldCpp => {
            items.push(AdviceItem {
                impact: AdviceImpact::High,
                parameter: "--gpulayers 99 --flashattention".into(),
                value: "Full GPU offload + Flash Attn".into(),
                effect: "Peak decode + unlocks KV quant".into(),
                reason: "Avoids CPU spillover and speeds long-context attention.".into(),
            });
            items.push(AdviceItem {
                impact: AdviceImpact::High,
                parameter: "--quantkv".into(),
                value: if kv_precision == KvPrecision::Int4 {
                    "2 (Q4)".into()
                } else {
                    "1 (Q8)".into()
                },
                effect: kv_save_note,
                reason: "Halves upfront context buffer allocated by --contextsize.".into(),
            });
            items.push(AdviceItem {
                impact: AdviceImpact::Medium,
                parameter: "--contextsize & --blasbatchsize".into(),
                value: format!("--contextsize {context_tokens} --blasbatchsize 512"),
                effect: "Fits context & speeds prefill".into(),
                reason: "Keep --usemlock OFF when model+KV exceeds 75% of RAM.".into(),
            });
        }
        EngineKind::LocalAi => {
            items.push(AdviceItem {
                impact: AdviceImpact::High,
                parameter: "gpu_layers & flash_attention".into(),
                value: "gpu_layers: 99 · flash_attention: true".into(),
                effect: "Full GPU execution + lower KV RAM".into(),
                reason: "Set in the model YAML so llama.cpp backend runs entirely on GPU.".into(),
            });
            items.push(AdviceItem {
                impact: AdviceImpact::High,
                parameter: "context_size & cache_type".into(),
                value: format!("context_size: {context_tokens} · q8_0 KV"),
                effect: kv_save_note,
                reason: "Prevents oversized default contexts from pushing weights into swap."
                    .into(),
            });
            items.push(AdviceItem {
                impact: AdviceImpact::Medium,
                parameter: "max_active_backends".into(),
                value: "1 (single model resident)".into(),
                effect: "Avoids multi-backend VRAM OOM".into(),
                reason:
                    "Auto-unloads idle backends so the primary LLM keeps the whole memory budget."
                        .into(),
            });
        }
        EngineKind::Jan => {
            items.push(AdviceItem {
                impact: AdviceImpact::High,
                parameter: "ngl & flash_attn".into(),
                value: "ngl: 99 · flash_attn: true".into(),
                effect: "Full GPU layers + faster attention".into(),
                reason: "Ensures cortex/llama.cpp engine keeps every layer on GPU.".into(),
            });
            items.push(AdviceItem {
                impact: AdviceImpact::High,
                parameter: "ctx_len & cache_type_k/v".into(),
                value: format!(
                    "ctx_len: {context_tokens} · {}",
                    if kv_precision == KvPrecision::Int4 {
                        "q4_0"
                    } else {
                        "q8_0"
                    }
                ),
                effect: kv_save_note,
                reason:
                    "Jan reserves context at load; quantized KV doubles usable conversation depth."
                        .into(),
            });
            items.push(AdviceItem {
                impact: AdviceImpact::Medium,
                parameter: "n_parallel".into(),
                value: format!("{rec_slots}"),
                effect: "Protects single-chat decode speed".into(),
                reason: "Higher n_parallel multiplies KV cache size upfront even when idle.".into(),
            });
        }
        EngineKind::Gpt4All => {
            items.push(AdviceItem {
                impact: AdviceImpact::High,
                parameter: "Device & Quantization".into(),
                value: "GPU/Metal · Q4_K_M GGUF".into(),
                effect: "3–8× faster than CPU fallback".into(),
                reason:
                    "Choose a 4-bit GGUF whose size + context stays comfortably inside GPU budget."
                        .into(),
            });
            items.push(AdviceItem {
                impact: AdviceImpact::High,
                parameter: "Context Length".into(),
                value: format!("{context_tokens} tokens"),
                effect: format!("KV uses ~{}", bytes(sample_kv_bytes)),
                reason: "GPT4All reserves context upfront; oversized windows trigger swap on 16–32 GiB hosts.".into(),
            });
            items.push(AdviceItem {
                impact: AdviceImpact::Medium,
                parameter: "Prompt Batch Size".into(),
                value: "256–512".into(),
                effect: "Faster prompt processing".into(),
                reason: "Raises GPU utilization during initial prompt read without raising peak RAM much.".into(),
            });
        }
        EngineKind::TensorFold => {
            items.push(AdviceItem {
                impact: AdviceImpact::High,
                parameter: "GPU memory budget & KV pool".into(),
                value: format!("Target ≤ {} total", bytes(budget.usable_bytes())),
                effect: "Prevents preemptions & refusals".into(),
                reason: "Sizing max context and pool budget keeps admission control from rejecting bursts.".into(),
            });
            items.push(AdviceItem {
                impact: AdviceImpact::High,
                parameter: "Speculative decoding".into(),
                value: "Enable draft verification".into(),
                effect: "+1.5–2.5× tokens per pass".into(),
                reason: "Watch mlxtop's tokens/pass metric; tune draft length until acceptance stays ≥40%.".into(),
            });
            items.push(AdviceItem {
                impact: AdviceImpact::Medium,
                parameter: "Concurrency cap".into(),
                value: format!("max_num_seqs = {}", rec_slots.max(2) * 2),
                effect: "Smooths tail latency".into(),
                reason:
                    "Queues excess requests cleanly instead of triggering KV cache eviction storms."
                        .into(),
            });
        }
        EngineKind::Strata => {
            items.push(AdviceItem {
                impact: AdviceImpact::High,
                parameter: "KV cache pool & occupancy".into(),
                value: format!("Keep KV ≤ ~{} ({ctx_label}×{concurrency})", bytes(sample_kv_bytes)),
                effect: "Avoids prefix cache churn".into(),
                reason: "Watch Strata's KV occupancy gauge; once >85% it evicts cached prompts and raises TTFT.".into(),
            });
            items.push(AdviceItem {
                impact: AdviceImpact::High,
                parameter: "Model quant (Apple Silicon)".into(),
                value: format!("{} / {}", QuantTier::Q4.label(QuantFamily::Mlx), QuantTier::Q6.label(QuantFamily::Mlx)),
                effect: "Maximizes tok/s & KV room".into(),
                reason: "4-bit leaves extra unified RAM for Strata's prefix cache across concurrent agent sessions.".into(),
            });
            items.push(AdviceItem {
                impact: AdviceImpact::Medium,
                parameter: "Concurrency slots".into(),
                value: format!("{rec_slots} active requests"),
                effect: "Keeps first-token p95 low".into(),
                reason: "Limits parallel prefill contention on unified memory.".into(),
            });
        }
        EngineKind::Basalt => {
            items.push(AdviceItem {
                impact: AdviceImpact::High,
                parameter: "Model sleep & eviction".into(),
                value: "Sleep idle models quickly".into(),
                effect: "Frees full GPU budget on demand".into(),
                reason: "Basalt tracks loading and sleeping states; putting unused models to sleep stops swap.".into(),
            });
            items.push(AdviceItem {
                impact: AdviceImpact::High,
                parameter: "Quant & context sizing".into(),
                value: format!("4-bit/6-bit · ctx {ctx_label}"),
                effect: "Fits resident + KV comfortably".into(),
                reason: "Keep active model + KV below 85% of budget to maintain fast TTFT.".into(),
            });
            items.push(AdviceItem {
                impact: AdviceImpact::Medium,
                parameter: "Concurrency limit".into(),
                value: format!("{rec_slots} active requests"),
                effect: "Prevents bandwidth saturation".into(),
                reason: "Avoids queueing spikes and memory pressure during multi-request bursts."
                    .into(),
            });
        }
        EngineKind::Magnitude => {
            items.push(AdviceItem {
                impact: AdviceImpact::High,
                parameter: "Model quant & GPU offload".into(),
                value: "4-bit (Q4_K_M / MLX 4-bit)".into(),
                effect: "Fastest local decode & lowest RAM".into(),
                reason:
                    "Keep total weights + KV below 85% of server budget to prevent disk paging."
                        .into(),
            });
            items.push(AdviceItem {
                impact: AdviceImpact::High,
                parameter: "Context & concurrency".into(),
                value: format!("ctx {ctx_label} · {rec_slots} slot(s)"),
                effect: format!("Keeps KV around {}", bytes(sample_kv_bytes)),
                reason: "Right-sizing context avoids upfront memory exhaustion on unified RAM."
                    .into(),
            });
        }
    }

    // 4. Proxy telemetry tip for quiet engines when live telemetry isn't flowing.
    if let Some(proxy_name) = engine.proxy_name() {
        let missing_live_rates = engine_is_live && !sample.llm_generation_tps_live;
        if missing_live_rates || !engine_is_live {
            items.push(AdviceItem {
                impact: AdviceImpact::Medium,
                parameter: format!("mlxtop proxy {proxy_name}"),
                value: "http://127.0.0.1:10064".into(),
                effect: "Unlocks live tok/s, TTFT & KV hit".into(),
                reason: format!(
                    "{} hides live stream metrics; routing via mlxtop proxy measures actual tuning impact.",
                    engine.label()
                ),
            });
        }
    }

    items
}

#[cfg(test)]
#[path = "tests/advisor.rs"]
mod tests;
