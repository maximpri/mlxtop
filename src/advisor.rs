// SPDX-License-Identifier: MIT
//! Parameter optimization advisory for the active model on this server across
//! all 17 inference engines mlxtop supports. Focuses on real measured model
//! weights, KV cache per token, per-slot state, context depth, concurrency and
//! quantization combinations — never synthetic model catalogues.
use crate::chip_facts;
use crate::domain::Sample;
use crate::efficiency;
use crate::formatting::{bytes, compact_tokens};
use crate::gpu::Vendor;
use crate::limits::Limit;
use crate::memory_headroom;

/// Context window presets (`c` / `C`) and rows of the Context × Slots matrix.
pub(crate) const CONTEXT_PRESETS: [u64; 6] = [8_192, 16_384, 32_768, 65_536, 131_072, 262_144];
/// Concurrent request / slot presets (`n`) and columns of the Context × Slots matrix.
pub(crate) const CONCURRENCY_PRESETS: [u8; 4] = [1, 2, 4, 8];

/// Fraction of published memory bandwidth typical local decode sustains when no
/// live decode efficiency measurement is available.
const DEFAULT_BANDWIDTH_SHARE: f64 = 0.72;
/// Fit threshold below which a parameter combination leaves comfortable headroom.
const COMFORTABLE_SHARE: f64 = 0.88;
/// Modest runtime/activation buffer added when weight bytes are measured apart
/// from the runtime's process footprint.
const RUNTIME_BUFFER_BYTES: u64 = 512 * 1024 * 1024;
const CUDA_BUFFER_BYTES: u64 = 1024 * 1024 * 1024;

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
    Mlx,
    Gguf,
    GpuServe,
}

/// How an engine allocates KV cache memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KvAllocation {
    SizedAtLoad,
    DynamicGrow,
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

/// Weight quantization choice applied to the active model (`w`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum QuantChoice {
    /// The model's actual measured loaded weights (no scaling).
    #[default]
    Current,
    Q4,
    Q6,
    Q8,
    Fp16,
}

impl QuantChoice {
    pub(crate) const ALL: [Self; 5] = [Self::Current, Self::Q4, Self::Q6, Self::Q8, Self::Fp16];

    pub(crate) fn next(self) -> Self {
        match self {
            Self::Current => Self::Q4,
            Self::Q4 => Self::Q6,
            Self::Q6 => Self::Q8,
            Self::Q8 => Self::Fp16,
            Self::Fp16 => Self::Current,
        }
    }

    pub(crate) fn step(self, down: bool) -> Self {
        let idx = Self::ALL.iter().position(|c| *c == self).unwrap_or(0);
        let next = if down {
            (idx + 1).min(Self::ALL.len() - 1)
        } else {
            idx.saturating_sub(1)
        };
        Self::ALL[next]
    }

    /// Typical effective bits-per-weight (including quantization scales and
    /// unquantized norms/embeddings) for what-if weight scaling.
    pub(crate) fn target_bpw(self) -> Option<f64> {
        match self {
            Self::Current => None,
            Self::Q4 => Some(4.85),
            Self::Q6 => Some(6.60),
            Self::Q8 => Some(8.50),
            Self::Fp16 => Some(16.0),
        }
    }

    pub(crate) fn label(self, family: QuantFamily, live_quant: Option<&str>) -> String {
        match self {
            Self::Current => match live_quant {
                Some(q) if !q.is_empty() => format!("current ({q})"),
                _ => "current".into(),
            },
            Self::Q4 => match family {
                QuantFamily::Mlx => "4-bit".into(),
                QuantFamily::Gguf => "Q4_K_M".into(),
                QuantFamily::GpuServe => "AWQ4".into(),
            },
            Self::Q6 => match family {
                QuantFamily::Mlx => "6-bit".into(),
                QuantFamily::Gguf => "Q6_K".into(),
                QuantFamily::GpuServe => "6-bit".into(),
            },
            Self::Q8 => match family {
                QuantFamily::Mlx => "8-bit".into(),
                QuantFamily::Gguf => "Q8_0".into(),
                QuantFamily::GpuServe => "FP8".into(),
            },
            Self::Fp16 => match family {
                QuantFamily::Mlx | QuantFamily::GpuServe => "BF16".into(),
                QuantFamily::Gguf => "F16".into(),
            },
        }
    }

    pub(crate) fn short_label(self, family: QuantFamily, live_quant: Option<&str>) -> String {
        match self {
            Self::Current => live_quant
                .filter(|q| !q.is_empty())
                .map_or_else(|| "current".into(), ToOwned::to_owned),
            _ => self.label(family, live_quant),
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
    pub(crate) const ALL: [Self; 3] = [Self::Fp16, Self::Int8, Self::Int4];

    pub(crate) fn next(self) -> Self {
        match self {
            Self::Fp16 => Self::Int8,
            Self::Int8 => Self::Int4,
            Self::Int4 => Self::Fp16,
        }
    }

    pub(crate) fn step(self, down: bool) -> Self {
        let idx = Self::ALL.iter().position(|c| *c == self).unwrap_or(0);
        let next = if down {
            (idx + 1).min(Self::ALL.len() - 1)
        } else {
            idx.saturating_sub(1)
        };
        Self::ALL[next]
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

/// Which interactive what-if control on `4 Advisor` currently receives `↑`/`↓`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum AdvisorFocus {
    Engine,
    Quant,
    #[default]
    Context,
    Kv,
    Slots,
    Scenario,
}

impl AdvisorFocus {
    pub(crate) const ALL: [Self; 6] = [
        Self::Engine,
        Self::Quant,
        Self::Context,
        Self::Kv,
        Self::Slots,
        Self::Scenario,
    ];

    pub(crate) fn step(self, right: bool) -> Self {
        let idx = Self::ALL.iter().position(|f| *f == self).unwrap_or(0);
        let len = Self::ALL.len();
        let next = if right {
            (idx + 1) % len
        } else {
            (idx + len - 1) % len
        };
        Self::ALL[next]
    }
}

/// Interactive state for the `4 Advisor` tab.
#[derive(Clone, Debug)]
pub(crate) struct AdvisorState {
    /// `None` follows the live detected engine automatically.
    pub(crate) engine_override: Option<EngineKind>,
    pub(crate) quant_choice: QuantChoice,
    pub(crate) context_index: usize,
    pub(crate) kv_precision: KvPrecision,
    pub(crate) concurrency_index: usize,
    pub(crate) focus: AdvisorFocus,
    /// Highlighted row in `what-if scenarios` when `focus == AdvisorFocus::Scenario`.
    pub(crate) scenario_cursor: usize,
    /// Multi-select toggles for `[max quality, max speed, long context, multi-user]`.
    pub(crate) selected_scenarios: [bool; 4],
    pub(crate) scroll: usize,
    pub(crate) max_scroll: std::cell::Cell<usize>,
}

impl Default for AdvisorState {
    fn default() -> Self {
        Self {
            engine_override: None,
            quant_choice: QuantChoice::Current,
            context_index: 2, // 32,768 tokens
            kv_precision: KvPrecision::Int8,
            concurrency_index: 0, // 1 slot
            focus: AdvisorFocus::Context,
            scenario_cursor: 0,
            selected_scenarios: [false; 4],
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
        let fallback = if is_apple_silicon(sample) {
            EngineKind::Omlx
        } else if sample.gpus.iter().any(|gpu| gpu.vendor == Vendor::Nvidia) {
            EngineKind::Vllm
        } else {
            EngineKind::LlamaCpp
        };
        (fallback, false)
    }

    pub(crate) fn step_focus(&mut self, right: bool) {
        self.focus = self.focus.step(right);
    }

    pub(crate) fn step_engine(&mut self, sample: &Sample, forward: bool) {
        let (current, _) = self.resolved_engine(sample);
        self.engine_override = Some(current.step(forward));
        self.scroll = 0;
    }

    pub(crate) fn reset_defaults(&mut self) {
        self.engine_override = None;
        self.quant_choice = QuantChoice::Current;
        self.context_index = 2;
        self.kv_precision = KvPrecision::Int8;
        self.concurrency_index = 0;
        self.selected_scenarios = [false; 4];
        self.scenario_cursor = 0;
        self.scroll = 0;
    }

    pub(crate) fn selected_scenario_count(&self) -> usize {
        self.selected_scenarios.iter().filter(|on| **on).count()
    }

    pub(crate) fn cycle_quant(&mut self) {
        self.quant_choice = self.quant_choice.next();
        self.selected_scenarios = [false; 4];
    }

    pub(crate) fn step_quant(&mut self, down: bool) {
        self.quant_choice = self.quant_choice.step(down);
        self.selected_scenarios = [false; 4];
    }

    pub(crate) fn step_context(&mut self, down: bool) {
        let last = CONTEXT_PRESETS.len() - 1;
        self.context_index = if down {
            (self.context_index + 1).min(last)
        } else {
            self.context_index.saturating_sub(1)
        };
        self.selected_scenarios = [false; 4];
    }

    pub(crate) fn cycle_context(&mut self, forward: bool) {
        let len = CONTEXT_PRESETS.len();
        self.context_index = if forward {
            (self.context_index + 1) % len
        } else {
            (self.context_index + len - 1) % len
        };
        self.selected_scenarios = [false; 4];
    }

    pub(crate) fn cycle_kv(&mut self) {
        self.kv_precision = self.kv_precision.next();
        self.selected_scenarios = [false; 4];
    }

    pub(crate) fn step_kv(&mut self, down: bool) {
        self.kv_precision = self.kv_precision.step(down);
        self.selected_scenarios = [false; 4];
    }

    pub(crate) fn step_concurrency(&mut self, right: bool) {
        let last = CONCURRENCY_PRESETS.len() - 1;
        self.concurrency_index = if right {
            (self.concurrency_index + 1).min(last)
        } else {
            self.concurrency_index.saturating_sub(1)
        };
        self.selected_scenarios = [false; 4];
    }

    pub(crate) fn cycle_concurrency(&mut self) {
        self.concurrency_index = (self.concurrency_index + 1) % CONCURRENCY_PRESETS.len();
        self.selected_scenarios = [false; 4];
    }

    pub(crate) fn move_scenario_cursor(&mut self, down: bool, len: usize) {
        if len == 0 {
            self.scenario_cursor = 0;
            return;
        }
        let last = len.min(4) - 1;
        self.scenario_cursor = if down {
            (self.scenario_cursor + 1).min(last)
        } else {
            self.scenario_cursor.saturating_sub(1)
        };
    }

    pub(crate) fn toggle_scenario_at_cursor(&mut self, sample: &Sample) {
        let scenarios = scenarios_for(sample, self);
        let len = scenarios.len().min(4);
        if len == 0 {
            return;
        }
        let idx = self.scenario_cursor.min(len - 1);
        self.scenario_cursor = idx;
        self.selected_scenarios[idx] = !self.selected_scenarios[idx];
        self.apply_selected_scenarios(sample);
    }

    pub(crate) fn apply_selected_scenarios(&mut self, sample: &Sample) {
        let (engine, _) = self.resolved_engine(sample);
        let budget = HardwareBudget::from_sample(sample);
        let Some(model) = ActiveModelProfile::from_sample(sample) else {
            return;
        };
        if let Some((preset, _)) =
            solve_selected_goals(engine, &budget, &model, self.selected_scenarios)
        {
            self.quant_choice = preset.quant;
            self.context_index = preset.context_index.min(CONTEXT_PRESETS.len() - 1);
            self.kv_precision = preset.kv;
            self.concurrency_index = preset.concurrency_index.min(CONCURRENCY_PRESETS.len() - 1);
        } else {
            self.quant_choice = QuantChoice::Current;
            self.context_index = 2;
            self.kv_precision = KvPrecision::Int8;
            self.concurrency_index = 0;
        }
    }

    pub(crate) fn step_focused(&mut self, sample: &Sample, down: bool) {
        match self.focus {
            AdvisorFocus::Engine => self.step_engine(sample, down),
            AdvisorFocus::Quant => self.step_quant(down),
            AdvisorFocus::Context => self.step_context(down),
            AdvisorFocus::Kv => self.step_kv(down),
            AdvisorFocus::Slots => self.step_concurrency(down),
            AdvisorFocus::Scenario => {
                let len = scenarios_for(sample, self).len();
                self.move_scenario_cursor(down, len);
            }
        }
    }

    pub(crate) fn activate_focused(&mut self, sample: &Sample) {
        match self.focus {
            AdvisorFocus::Engine => self.step_engine(sample, true),
            AdvisorFocus::Quant => self.cycle_quant(),
            AdvisorFocus::Context => self.cycle_context(true),
            AdvisorFocus::Kv => self.cycle_kv(),
            AdvisorFocus::Slots => self.cycle_concurrency(),
            AdvisorFocus::Scenario => self.toggle_scenario_at_cursor(sample),
        }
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

    pub(crate) fn overhead_bytes(&self) -> u64 {
        if self.discrete_vram_bytes.is_some() {
            CUDA_BUFFER_BYTES
        } else {
            RUNTIME_BUFFER_BYTES
        }
    }

    pub(crate) fn usable_bytes(&self) -> u64 {
        self.budget_bytes.saturating_sub(self.overhead_bytes())
    }
}

/// Measured characteristics of the model currently loaded on the server.
#[derive(Clone, Debug)]
pub(crate) struct ActiveModelProfile {
    pub(crate) name: String,
    pub(crate) quantization: Option<String>,
    /// Measured resident weight bytes at the currently loaded quant.
    pub(crate) weight_bytes: u64,
    /// Whether `weight_bytes` already includes runtime buffers (e.g. process footprint).
    pub(crate) weights_include_overhead: bool,
    /// Whole-model effective bits per weight for proportional quant scaling.
    pub(crate) weights_bpw: f64,
    /// Weight bytes read per decode pass at the currently loaded quant.
    pub(crate) bytes_per_pass: Option<u64>,
    /// FP16-equivalent KV bytes per token (scaled by `KvPrecision::factor`).
    pub(crate) kv_fp16_bytes_per_tok: f64,
    /// Whether KV bytes/tok came from real model facts (true) vs fallback estimate.
    pub(crate) kv_measured: bool,
    /// Fixed per-slot state (e.g. Splash's lane state cells, recurrent state).
    pub(crate) per_slot_state_bytes: u64,
    /// One-time fixed state + draft model weights.
    pub(crate) fixed_overhead_bytes: u64,
    /// Trained context ceiling when known.
    pub(crate) context_trained: Option<u64>,
    /// Live tokens/pass and bandwidth share for realistic speed estimates.
    pub(crate) tokens_per_pass: Option<f64>,
    pub(crate) observed_bw_share: Option<f64>,
}

fn infer_bpw_from_quant_name(label: &str) -> Option<f64> {
    let upper = label.to_ascii_uppercase();
    if upper.contains("BF16") || upper.contains("FP16") || upper.contains("F16") {
        Some(16.0)
    } else if upper.contains("Q8") || upper.contains("FP8") || upper.contains("8-BIT") {
        Some(8.5)
    } else if upper.contains("Q6") || upper.contains("6-BIT") {
        Some(6.60)
    } else if upper.contains("Q5") || upper.contains("5-BIT") {
        Some(5.70)
    } else if upper.contains("Q4_K_XL") || upper.contains("UD-Q4") {
        Some(5.50)
    } else if upper.contains("Q4_K_L") {
        Some(5.15)
    } else if upper.contains("Q4_K_S") {
        Some(4.55)
    } else if upper.contains("Q4")
        || upper.contains("IQ4")
        || upper.contains("AWQ")
        || upper.contains("4-BIT")
        || upper.contains("MXFP4")
    {
        Some(4.85)
    } else if upper.contains("Q3_K_XL") {
        Some(4.20)
    } else if upper.contains("Q3") || upper.contains("3-BIT") {
        Some(3.7)
    } else if upper.contains("Q2_K_XL") {
        Some(3.30)
    } else if upper.contains("Q2") || upper.contains("2-BIT") {
        Some(2.8)
    } else {
        None
    }
}

impl ActiveModelProfile {
    pub(crate) fn from_sample(sample: &Sample) -> Option<Self> {
        if sample.llm_provider == "none"
            || sample.llm_model.is_empty()
            || sample.llm_model == "—"
            || sample.llm_model == "none"
        {
            return None;
        }
        let facts = &sample.model;
        let short_name = sample
            .llm_model
            .rsplit('/')
            .next()
            .unwrap_or(&sample.llm_model)
            .to_owned();

        // Measure resident weights from the most authoritative source available.
        let (weight_bytes, weights_include_overhead) = if let Some(bytes) = facts
            .resident_weights_bytes
            .or(facts.loaded_bytes)
            .or(facts.estimated_bytes)
            .or(sample.llm_model_size)
            .or(sample.llm_model_memory)
            .filter(|b| *b > 0)
        {
            (bytes, false)
        } else if let Some(footprint) = sample
            .process_memory
            .as_ref()
            .map(|reading| reading.footprint)
            .filter(|b| *b > 0)
        {
            (footprint, true)
        } else {
            let params = facts.parameters.filter(|p| *p > 0)?;
            let bpw = facts
                .bits_per_weight
                .or_else(|| {
                    facts
                        .quantization
                        .as_deref()
                        .and_then(infer_bpw_from_quant_name)
                })
                .unwrap_or(4.8);
            (((params as f64) * bpw / 8.0).round() as u64, false)
        };

        // Separate whole-model storage bpw from active-pass bpw:
        // `facts.bits_per_weight` is measured on active forward-pass tensors
        // (dense attention + output head), which dynamic MoE quants like
        // `UD-Q4_K_XL` keep at Q8/BF16 (~7.5 bpw) while bulk routed experts
        // stay ~4-bit (~5.5 bpw overall). Using pass bpw to scale whole-model
        // resident weights makes Q6_K/Q8_0/F16 artificially tiny.
        let quant_name_bpw = facts
            .quantization
            .as_deref()
            .and_then(infer_bpw_from_quant_name)
            .or_else(|| infer_bpw_from_quant_name(&sample.llm_model));
        let unsplit = facts.engram.is_none() && sample.llm_model_offloaded.unwrap_or(0) == 0;
        let measured_whole_bpw = unsplit
            .then(|| {
                facts
                    .parameters
                    .filter(|p| *p > 0)
                    .map(|p| (weight_bytes as f64 * 8.0) / p as f64)
                    .filter(|bpw| (2.5..=20.0).contains(bpw))
            })
            .flatten();
        let active_pass_bpw = facts
            .bits_per_weight
            .filter(|bpw| (2.0..=32.0).contains(bpw));
        let weights_bpw = quant_name_bpw
            .or(measured_whole_bpw)
            .or_else(|| facts.experts.is_none().then_some(active_pass_bpw).flatten())
            .unwrap_or(4.85);

        // Normalize KV bytes per token back to FP16 so the KV selector scales accurately.
        let (kv_fp16_bytes_per_tok, kv_measured) = match facts.kv_bytes_per_token() {
            Some(kv) => {
                let current_scale = match facts.kv_bytes_per_element {
                    Some(bpe) if bpe > 0.0 => (bpe / 2.0).clamp(0.25, 1.0),
                    None if sample.llm_provider == "Splash"
                        || sample.llm_engine.as_deref() == Some("Splash") =>
                    {
                        0.52
                    }
                    _ => 1.0,
                };
                (kv as f64 / current_scale, true)
            }
            None => {
                // Conservative GQA fallback proportional to model weight size.
                let gib = weight_bytes as f64 / (1u64 << 30) as f64;
                let kib = (gib * 6.0).clamp(64.0, 320.0);
                (kib * 1024.0, false)
            }
        };

        let per_slot_state_bytes = facts.sequence_state_bytes.unwrap_or(0);
        let fixed_overhead_bytes = facts
            .fixed_state_bytes
            .unwrap_or(0)
            .saturating_add(facts.draft_bytes.unwrap_or(0));

        let bytes_per_pass = facts.bytes_per_pass.filter(|b| *b > 0).or_else(|| {
            facts
                .active_parameters
                .filter(|p| *p > 0)
                .map(|p| ((p as f64) * active_pass_bpw.unwrap_or(weights_bpw) / 8.0).round() as u64)
        });

        let observed_bw_share = efficiency::of_sample(sample).map(|est| est.share);

        Some(Self {
            name: short_name,
            quantization: facts.quantization.clone(),
            weight_bytes,
            weights_include_overhead,
            weights_bpw,
            bytes_per_pass,
            kv_fp16_bytes_per_tok,
            kv_measured,
            per_slot_state_bytes,
            fixed_overhead_bytes,
            context_trained: facts.context_trained,
            tokens_per_pass: sample.llm_tokens_per_pass.filter(|t| *t >= 1.0),
            observed_bw_share,
        })
    }

    pub(crate) fn quant_scale(&self, choice: QuantChoice) -> f64 {
        match choice.target_bpw() {
            Some(target) if self.weights_bpw > 0.0 => target / self.weights_bpw,
            _ => 1.0,
        }
    }

    pub(crate) fn weights_for(&self, choice: QuantChoice) -> u64 {
        ((self.weight_bytes as f64) * self.quant_scale(choice)).round() as u64
    }

    pub(crate) fn kv_bytes_per_tok(&self, kv: KvPrecision) -> f64 {
        self.kv_fp16_bytes_per_tok * kv.factor()
    }
}

/// Whether a parameter combination fits cleanly inside the server budget.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FitGrade {
    Comfortable,
    Tight,
    Overflow,
}

/// Evaluated memory & speed for one exact `(quant, ctx, kv, slots)` combination.
#[derive(Clone, Debug)]
pub(crate) struct ComboEval {
    pub(crate) weights_bytes: u64,
    pub(crate) state_bytes: u64,
    pub(crate) kv_bytes: u64,
    pub(crate) overhead_bytes: u64,
    pub(crate) total_bytes: u64,
    pub(crate) budget_pct: f64,
    pub(crate) headroom_bytes: i64,
    pub(crate) est_tps: Option<f64>,
    pub(crate) grade: FitGrade,
}

/// One row of the concurrency throughput vs memory tradeoff table.
#[derive(Clone, Debug)]
pub(crate) struct ConcurrencyRow {
    pub(crate) slots: u8,
    pub(crate) selected: bool,
    pub(crate) eval: ComboEval,
    pub(crate) aggregate_tps: Option<f64>,
}

/// One row of the `CONTEXT × SLOTS` matrix for the active model.
#[derive(Clone, Debug)]
pub(crate) struct ContextMatrixRow {
    pub(crate) context_tokens: u64,
    pub(crate) selected: bool,
    pub(crate) cells: [ComboEval; 4],
}

/// One row of the `quant impact on this model` table.
#[derive(Clone, Debug)]
pub(crate) struct QuantImpactRow {
    pub(crate) label: String,
    pub(crate) selected: bool,
    pub(crate) eval: ComboEval,
    pub(crate) max_context: u64,
}

/// One row of the `KV precision impact` table.
#[derive(Clone, Debug)]
pub(crate) struct KvImpactRow {
    pub(crate) label: String,
    pub(crate) selected: bool,
    pub(crate) kv_bytes: u64,
    pub(crate) saved_vs_fp16: u64,
    pub(crate) max_context: u64,
}

/// Priority tier of one parameter recommendation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AdviceImpact {
    LiveAction,
    High,
    Medium,
    /// Already enabled and well-configured on the live server.
    Active,
}

/// Exact `(quant, ctx, kv, slots)` combination applied when a what-if scenario is selected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ScenarioPreset {
    pub(crate) quant: QuantChoice,
    pub(crate) context_index: usize,
    pub(crate) kv: KvPrecision,
    pub(crate) concurrency_index: usize,
}

/// Concrete IF / ELSE parameter tuning scenario computed for this model & server.
#[derive(Clone, Debug)]
pub(crate) struct TuningScenario {
    pub(crate) if_label: String,
    pub(crate) then_recipe: String,
    pub(crate) else_label: String,
    pub(crate) else_recipe: String,
    pub(crate) grade: FitGrade,
    pub(crate) else_overflow: bool,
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

/// Combined outcome when 1 or more multi-select what-if goals are toggled on.
#[derive(Clone, Debug)]
pub(crate) struct CombinedScenario {
    pub(crate) count: usize,
    pub(crate) summary: String,
    pub(crate) grade: FitGrade,
}

/// Complete computed view model for the `4 Advisor` tab.
#[derive(Clone, Debug)]
pub(crate) struct AdvisorReport {
    pub(crate) engine: EngineKind,
    pub(crate) engine_is_live: bool,
    pub(crate) live_summary: Option<String>,
    pub(crate) budget: HardwareBudget,
    pub(crate) active_model: Option<ActiveModelProfile>,
    pub(crate) quant_choice: QuantChoice,
    pub(crate) context_tokens: u64,
    pub(crate) kv_precision: KvPrecision,
    pub(crate) concurrency: u8,
    pub(crate) focus: AdvisorFocus,
    pub(crate) scenario_cursor: usize,
    pub(crate) selected_scenarios: [bool; 4],
    pub(crate) combined_scenario: Option<CombinedScenario>,
    pub(crate) selected_eval: Option<ComboEval>,
    pub(crate) kv_savings_vs_fp16: u64,
    pub(crate) context_matrix: Vec<ContextMatrixRow>,
    pub(crate) quant_impact: Vec<QuantImpactRow>,
    pub(crate) kv_impact: Vec<KvImpactRow>,
    pub(crate) concurrency_tradeoff: Vec<ConcurrencyRow>,
    pub(crate) scenarios: Vec<TuningScenario>,
    pub(crate) advice: Vec<AdviceItem>,
    pub(crate) headline: String,
}

fn evaluate_combo(
    model: &ActiveModelProfile,
    budget: &HardwareBudget,
    quant: QuantChoice,
    context_tokens: u64,
    kv_precision: KvPrecision,
    concurrency: u8,
) -> ComboEval {
    let weights_bytes = model.weights_for(quant);
    let state_bytes = model.fixed_overhead_bytes.saturating_add(
        model
            .per_slot_state_bytes
            .saturating_mul(u64::from(concurrency)),
    );
    let kv_per_tok = model.kv_bytes_per_tok(kv_precision);
    let kv_bytes = (kv_per_tok * context_tokens as f64 * f64::from(concurrency)).round() as u64;
    let overhead_bytes = if model.weights_include_overhead && quant == QuantChoice::Current {
        0
    } else {
        budget.overhead_bytes()
    };
    let total_bytes = weights_bytes
        .saturating_add(state_bytes)
        .saturating_add(kv_bytes)
        .saturating_add(overhead_bytes);
    let budget_pct = if budget.budget_bytes > 0 {
        total_bytes as f64 / budget.budget_bytes as f64 * 100.0
    } else {
        0.0
    };
    let headroom_bytes = budget.budget_bytes as i64 - total_bytes as i64;
    let grade = if budget.budget_bytes == 0 || total_bytes > budget.budget_bytes {
        FitGrade::Overflow
    } else if (total_bytes as f64) <= budget.budget_bytes as f64 * COMFORTABLE_SHARE {
        FitGrade::Comfortable
    } else {
        FitGrade::Tight
    };
    let est_tps = budget.peak_gb_s.and_then(|peak| {
        let scale = model.quant_scale(quant);
        let active_weights = model
            .bytes_per_pass
            .map(|b| b as f64 * scale)
            .unwrap_or(weights_bytes as f64);
        let active_kv = kv_per_tok * (context_tokens as f64 * 0.5);
        let bytes_per_pass = active_weights + active_kv + model.fixed_overhead_bytes as f64;
        if bytes_per_pass <= 0.0 {
            return None;
        }
        let bw_share = model
            .observed_bw_share
            .filter(|share| *share >= 0.25 && *share <= 0.95)
            .unwrap_or(DEFAULT_BANDWIDTH_SHARE);
        let tokens_per_pass = model.tokens_per_pass.unwrap_or(1.0);
        // Speculative / draft verification multiplies tokens per verify pass,
        // offset by draft + multi-token verification work (~45% net gain per extra token).
        let draft_gain = 1.0 + (tokens_per_pass - 1.0).max(0.0) * 0.45;
        let conc_divisor = 1.0 + f64::from(concurrency.saturating_sub(1)) * 0.65;
        let passes_per_s = (peak * 1e9 * bw_share) / bytes_per_pass;
        let tps = (passes_per_s * draft_gain) / conc_divisor;
        (tps.is_finite() && tps > 0.0).then_some(tps)
    });
    ComboEval {
        weights_bytes,
        state_bytes,
        kv_bytes,
        overhead_bytes,
        total_bytes,
        budget_pct,
        headroom_bytes,
        est_tps,
        grade,
    }
}

fn max_context_for(
    model: &ActiveModelProfile,
    budget: &HardwareBudget,
    quant: QuantChoice,
    kv_precision: KvPrecision,
    concurrency: u8,
) -> u64 {
    let weights_bytes = model.weights_for(quant);
    let state_bytes = model.fixed_overhead_bytes.saturating_add(
        model
            .per_slot_state_bytes
            .saturating_mul(u64::from(concurrency)),
    );
    let overhead = if model.weights_include_overhead && quant == QuantChoice::Current {
        0
    } else {
        budget.overhead_bytes()
    };
    let fixed = weights_bytes
        .saturating_add(state_bytes)
        .saturating_add(overhead);
    let room = budget.budget_bytes.saturating_sub(fixed);
    let kv_per_tok = model.kv_bytes_per_tok(kv_precision) * f64::from(concurrency.max(1));
    if room == 0 || kv_per_tok <= 0.0 {
        return 0;
    }
    let raw = (room as f64 / kv_per_tok).floor() as u64;
    let cap = model
        .context_trained
        .filter(|c| *c > 0)
        .unwrap_or(262_144)
        .min(262_144);
    raw.min(cap)
}

fn max_slots_for(
    model: &ActiveModelProfile,
    budget: &HardwareBudget,
    quant: QuantChoice,
    context_tokens: u64,
    kv_precision: KvPrecision,
) -> u8 {
    let mut max_ok = 0u8;
    for slots in 1..=16u8 {
        let eval = evaluate_combo(model, budget, quant, context_tokens, kv_precision, slots);
        if eval.grade != FitGrade::Overflow {
            max_ok = slots;
        } else {
            break;
        }
    }
    max_ok
}

impl AdvisorReport {
    pub(crate) fn build(sample: &Sample, limits: &[Limit], state: &AdvisorState) -> Self {
        let (engine, engine_is_live) = state.resolved_engine(sample);
        let budget = HardwareBudget::from_sample(sample);
        let active_model = ActiveModelProfile::from_sample(sample);
        let quant_choice = state.quant_choice;
        let context_tokens = state.context_tokens();
        let kv_precision = state.kv_precision;
        let concurrency = state.concurrency();

        let (
            selected_eval,
            kv_savings_vs_fp16,
            max_context_at_slots,
            max_slots_at_context,
            context_matrix,
            quant_impact,
            kv_impact,
            concurrency_tradeoff,
        ) = if let Some(model) = &active_model {
            let selected = evaluate_combo(
                model,
                &budget,
                quant_choice,
                context_tokens,
                kv_precision,
                concurrency,
            );
            let fp16_eval = evaluate_combo(
                model,
                &budget,
                quant_choice,
                context_tokens,
                KvPrecision::Fp16,
                concurrency,
            );
            let kv_saved = fp16_eval.kv_bytes.saturating_sub(selected.kv_bytes);
            let max_ctx = max_context_for(model, &budget, quant_choice, kv_precision, concurrency);
            let max_slots =
                max_slots_for(model, &budget, quant_choice, context_tokens, kv_precision);

            let matrix = CONTEXT_PRESETS
                .iter()
                .map(|&ctx| ContextMatrixRow {
                    context_tokens: ctx,
                    selected: ctx == context_tokens,
                    cells: CONCURRENCY_PRESETS.map(|slots| {
                        evaluate_combo(model, &budget, quant_choice, ctx, kv_precision, slots)
                    }),
                })
                .collect();

            let family = engine.quant_family();
            let q_rows = QuantChoice::ALL
                .iter()
                .map(|&choice| QuantImpactRow {
                    label: choice.short_label(family, model.quantization.as_deref()),
                    selected: choice == quant_choice,
                    eval: evaluate_combo(
                        model,
                        &budget,
                        choice,
                        context_tokens,
                        kv_precision,
                        concurrency,
                    ),
                    max_context: max_context_for(model, &budget, choice, kv_precision, concurrency),
                })
                .collect();

            let kv_rows = KvPrecision::ALL
                .iter()
                .map(|&prec| {
                    let ev = evaluate_combo(
                        model,
                        &budget,
                        quant_choice,
                        context_tokens,
                        prec,
                        concurrency,
                    );
                    KvImpactRow {
                        label: prec.label(engine).to_owned(),
                        selected: prec == kv_precision,
                        kv_bytes: ev.kv_bytes,
                        saved_vs_fp16: fp16_eval.kv_bytes.saturating_sub(ev.kv_bytes),
                        max_context: max_context_for(
                            model,
                            &budget,
                            quant_choice,
                            prec,
                            concurrency,
                        ),
                    }
                })
                .collect();

            let conc_rows = CONCURRENCY_PRESETS
                .iter()
                .map(|&slots| {
                    let ev = evaluate_combo(
                        model,
                        &budget,
                        quant_choice,
                        context_tokens,
                        kv_precision,
                        slots,
                    );
                    let aggregate_tps = ev.est_tps.map(|tps| tps * f64::from(slots));
                    ConcurrencyRow {
                        slots,
                        selected: slots == concurrency,
                        eval: ev,
                        aggregate_tps,
                    }
                })
                .collect();

            (
                Some(selected),
                kv_saved,
                Some(max_ctx),
                Some(max_slots),
                matrix,
                q_rows,
                kv_rows,
                conc_rows,
            )
        } else {
            (
                None,
                0,
                None,
                None,
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
            )
        };

        let live_summary = build_live_summary(sample);
        let headline = build_headline(
            engine,
            &budget,
            active_model.as_ref(),
            selected_eval.as_ref(),
            max_context_at_slots,
            max_slots_at_context,
            context_tokens,
            concurrency,
        );
        let scenarios = active_model
            .as_ref()
            .map(|model| build_tuning_scenarios(engine, &budget, model))
            .unwrap_or_default();
        let combined_scenario = active_model.as_ref().and_then(|model| {
            solve_selected_goals(engine, &budget, model, state.selected_scenarios)
                .map(|(_, summary)| summary)
        });
        let advice = build_advice(
            engine,
            engine_is_live,
            sample,
            limits,
            &budget,
            active_model.as_ref(),
            selected_eval.as_ref(),
            context_tokens,
            kv_precision,
            concurrency,
            kv_savings_vs_fp16,
            max_slots_at_context,
        );

        Self {
            engine,
            engine_is_live,
            live_summary,
            budget,
            active_model,
            quant_choice,
            context_tokens,
            kv_precision,
            concurrency,
            focus: state.focus,
            scenario_cursor: state.scenario_cursor.min(scenarios.len().saturating_sub(1)),
            selected_scenarios: state.selected_scenarios,
            combined_scenario,
            selected_eval,
            kv_savings_vs_fp16,
            context_matrix,
            quant_impact,
            kv_impact,
            concurrency_tradeoff,
            scenarios,
            advice,
            headline,
        }
    }
}

/// Computes the active model's concrete what-if scenarios for interactive selection.
pub(crate) fn scenarios_for(sample: &Sample, state: &AdvisorState) -> Vec<TuningScenario> {
    let (engine, _) = state.resolved_engine(sample);
    let budget = HardwareBudget::from_sample(sample);
    ActiveModelProfile::from_sample(sample)
        .map(|model| build_tuning_scenarios(engine, &budget, &model))
        .unwrap_or_default()
}

/// Combines 1 or more checked what-if goals (`[quality, speed, long_ctx, multi_user]`)
/// into the best fitting `(quant, ctx, kv, slots)` preset and a concise summary line.
pub(crate) fn solve_selected_goals(
    engine: EngineKind,
    budget: &HardwareBudget,
    model: &ActiveModelProfile,
    selected: [bool; 4],
) -> Option<(ScenarioPreset, CombinedScenario)> {
    let count = selected.iter().filter(|on| **on).count();
    if count == 0 {
        return None;
    }
    let [want_quality, want_speed, want_long_ctx, want_multi] = selected;

    // 1. Target concurrency: 4 slots when multi-user is checked (falling back to 2x / 1x).
    let concurrency_index = if want_multi {
        let fits_at = |slots: u8| {
            [QuantChoice::Current, QuantChoice::Q4].iter().any(|&q| {
                evaluate_combo(
                    model,
                    budget,
                    q,
                    CONTEXT_PRESETS[0],
                    KvPrecision::Int8,
                    slots,
                )
                .grade
                    != FitGrade::Overflow
            })
        };
        if fits_at(CONCURRENCY_PRESETS[2]) {
            2 // 4 slots
        } else if fits_at(CONCURRENCY_PRESETS[1]) {
            1 // 2 slots
        } else {
            0 // 1 slot
        }
    } else {
        0
    };
    let slots = CONCURRENCY_PRESETS[concurrency_index];

    // 2. Target weight quant balancing quality, speed, and slot budget.
    let quant = if want_quality && want_speed {
        // Balanced: keep dynamic/loaded quant when it fits, else drop to Q4.
        if max_context_for(
            model,
            budget,
            QuantChoice::Current,
            KvPrecision::Int8,
            slots,
        ) >= 8_192
        {
            QuantChoice::Current
        } else {
            QuantChoice::Q4
        }
    } else if want_quality {
        let min_ctx = if want_long_ctx { 65_536 } else { 8_192 };
        [
            QuantChoice::Q8,
            QuantChoice::Q6,
            QuantChoice::Current,
            QuantChoice::Q4,
        ]
        .into_iter()
        .find(|&q| max_context_for(model, budget, q, KvPrecision::Int8, slots) >= min_ctx)
        .or_else(|| {
            [
                QuantChoice::Q8,
                QuantChoice::Q6,
                QuantChoice::Current,
                QuantChoice::Q4,
            ]
            .into_iter()
            .find(|&q| max_context_for(model, budget, q, KvPrecision::Int8, slots) >= 8_192)
        })
        .unwrap_or(QuantChoice::Q4)
    } else if want_speed {
        let q4_ev = evaluate_combo(
            model,
            budget,
            QuantChoice::Q4,
            CONTEXT_PRESETS[2],
            KvPrecision::Int8,
            slots,
        );
        let cur_ev = evaluate_combo(
            model,
            budget,
            QuantChoice::Current,
            CONTEXT_PRESETS[2],
            KvPrecision::Int8,
            slots,
        );
        if q4_ev.grade != FitGrade::Overflow
            && (q4_ev.weights_bytes as f64) < (cur_ev.weights_bytes as f64) * 0.95
        {
            QuantChoice::Q4
        } else {
            QuantChoice::Current
        }
    } else if max_context_for(
        model,
        budget,
        QuantChoice::Current,
        KvPrecision::Int8,
        slots,
    ) >= 8_192
    {
        QuantChoice::Current
    } else {
        QuantChoice::Q4
    };

    // 3. Target KV precision: int8 by default; step to int4 if long_ctx needs extra room.
    let ctx_int8 = max_context_for(model, budget, quant, KvPrecision::Int8, slots);
    let ctx_int4 = max_context_for(model, budget, quant, KvPrecision::Int4, slots);
    let kv = if want_long_ctx
        && context_preset_index_for(ctx_int4) > context_preset_index_for(ctx_int8)
    {
        KvPrecision::Int4
    } else {
        KvPrecision::Int8
    };
    let max_ctx = max_context_for(model, budget, quant, kv, slots);

    // 4. Target context preset.
    let context_index = if want_long_ctx || (want_quality && !want_speed && !want_multi) {
        context_preset_index_for(max_ctx)
    } else if want_multi {
        // Highest preset that fits cleanly up to 131k.
        CONTEXT_PRESETS
            .iter()
            .enumerate()
            .rev()
            .find(|(_, &ctx)| ctx <= 131_072 && ctx <= max_ctx)
            .map_or_else(|| context_preset_index_for(max_ctx), |(i, _)| i)
    } else {
        2.min(context_preset_index_for(max_ctx))
    };

    let ctx_tokens = CONTEXT_PRESETS[context_index];
    let eval = evaluate_combo(model, budget, quant, ctx_tokens, kv, slots);
    let q_label = quant.short_label(engine.quant_family(), model.quantization.as_deref());
    let kv_label = kv.label(engine);
    let summary = if eval.grade == FitGrade::Overflow {
        format!(
            "{q_label} · {} · {slots}x {kv_label} → +{} over budget",
            compact_tokens(ctx_tokens),
            compact_gib(eval.headroom_bytes.unsigned_abs())
        )
    } else {
        let tag = if eval.grade == FitGrade::Tight {
            " tight"
        } else {
            ""
        };
        let speed = eval
            .est_tps
            .map(|t| {
                if slots > 1 {
                    format!(", ~{:.0}t/s tot", t * f64::from(slots))
                } else {
                    format!(", ~{t:.0}t/s")
                }
            })
            .unwrap_or_default();
        format!(
            "{q_label} · {} · {slots}x {kv_label} → {} ({:.0}%{tag}{speed})",
            compact_tokens(ctx_tokens),
            compact_gib(eval.total_bytes),
            eval.budget_pct.min(999.0)
        )
    };

    Some((
        ScenarioPreset {
            quant,
            context_index,
            kv,
            concurrency_index,
        },
        CombinedScenario {
            count,
            summary,
            grade: eval.grade,
        },
    ))
}

fn compact_gib(bytes_val: u64) -> String {
    format!("{:.1}G", bytes_val as f64 / (1u64 << 30) as f64)
}

fn format_tps_short(tps: Option<f64>) -> String {
    tps.map(|v| format!(" (~{v:.0}t/s)")).unwrap_or_default()
}

fn context_preset_index_for(max_ctx: u64) -> usize {
    CONTEXT_PRESETS
        .iter()
        .rposition(|&ctx| ctx <= max_ctx)
        .unwrap_or(0)
}

fn build_tuning_scenarios(
    engine: EngineKind,
    budget: &HardwareBudget,
    model: &ActiveModelProfile,
) -> Vec<TuningScenario> {
    let family = engine.quant_family();
    let live_q = model.quantization.as_deref();
    let q_label = |c: QuantChoice| c.short_label(family, live_q);
    let kv8 = KvPrecision::Int8.label(engine);
    let kv4 = KvPrecision::Int4.label(engine);
    let fp16 = KvPrecision::Fp16.label(engine);
    let base_ctx = CONTEXT_PRESETS[2]; // 32.8k baseline

    let mut out = Vec::with_capacity(4);

    // 1. Quality ceiling vs quant / context / slots tradeoff.
    let q8_ctx_1x = max_context_for(model, budget, QuantChoice::Q8, KvPrecision::Int8, 1);
    let q6_ctx_1x = max_context_for(model, budget, QuantChoice::Q6, KvPrecision::Int8, 1);
    let cur_ctx_1x = max_context_for(model, budget, QuantChoice::Current, KvPrecision::Int8, 1);
    let q4_ctx_1x = max_context_for(model, budget, QuantChoice::Q4, KvPrecision::Int8, 1);
    let q8_label = q_label(QuantChoice::Q8);
    let q6_label = q_label(QuantChoice::Q6);
    let cur_label = q_label(QuantChoice::Current);
    let q4_label = q_label(QuantChoice::Q4);

    if q8_ctx_1x >= 8_192 {
        let ev_q8 = evaluate_combo(
            model,
            budget,
            QuantChoice::Q8,
            q8_ctx_1x.min(base_ctx),
            KvPrecision::Int8,
            1,
        );
        let q8_ctx_2x = max_context_for(model, budget, QuantChoice::Q8, KvPrecision::Int8, 2);
        let q8_ctx_fp16 = max_context_for(model, budget, QuantChoice::Q8, KvPrecision::Fp16, 1);
        let tighter = q8_ctx_2x.min(q8_ctx_fp16);
        let (else_label, else_recipe) = if tighter < q8_ctx_1x {
            (
                format!("2x / {fp16}"),
                format!("cap ctx ≤{} or drop to {q6_label}", compact_tokens(tighter)),
            )
        } else {
            let ev_q4 = evaluate_combo(
                model,
                budget,
                QuantChoice::Q4,
                base_ctx,
                KvPrecision::Int8,
                1,
            );
            (
                "want speed".into(),
                format!(
                    "{q4_label} ({}) cuts RAM & boosts{}",
                    compact_gib(ev_q4.weights_bytes),
                    format_tps_short(ev_q4.est_tps)
                ),
            )
        };
        out.push(TuningScenario {
            if_label: "max quality".into(),
            then_recipe: format!(
                "{q8_label} ({}) · ≤{} @1x {kv8}{}",
                compact_gib(ev_q8.weights_bytes),
                compact_tokens(q8_ctx_1x),
                format_tps_short(ev_q8.est_tps)
            ),
            else_label,
            else_recipe,
            grade: ev_q8.grade,
            else_overflow: false,
        });
    } else if q6_ctx_1x >= 8_192 {
        let ev_q6 = evaluate_combo(
            model,
            budget,
            QuantChoice::Q6,
            q6_ctx_1x.min(base_ctx),
            KvPrecision::Int8,
            1,
        );
        let q6_ctx_2x = max_context_for(model, budget, QuantChoice::Q6, KvPrecision::Int8, 2);
        let q6_ctx_fp16 = max_context_for(model, budget, QuantChoice::Q6, KvPrecision::Fp16, 1);
        let ev_q8 = evaluate_combo(model, budget, QuantChoice::Q8, 8_192, KvPrecision::Int8, 1);
        let q8_over = ev_q8.headroom_bytes.unsigned_abs();
        let tighter_note = if q6_ctx_2x < q6_ctx_1x {
            format!("2x ≤{} · ", compact_tokens(q6_ctx_2x))
        } else if q6_ctx_fp16 < q6_ctx_1x {
            format!("{fp16} ≤{} · ", compact_tokens(q6_ctx_fp16))
        } else {
            String::new()
        };
        out.push(TuningScenario {
            if_label: "max quality".into(),
            then_recipe: format!(
                "{q6_label} ({}) · ≤{} @1x {kv8}{}",
                compact_gib(ev_q6.weights_bytes),
                compact_tokens(q6_ctx_1x),
                format_tps_short(ev_q6.est_tps)
            ),
            else_label: format!("2x / {q8_label}"),
            else_recipe: format!(
                "{tighter_note}{q8_label} ({}) +{} over",
                compact_gib(ev_q8.weights_bytes),
                compact_gib(q8_over)
            ),
            grade: ev_q6.grade,
            else_overflow: true,
        });
    } else if cur_ctx_1x >= 8_192 || q4_ctx_1x >= 8_192 {
        let best = if cur_ctx_1x >= 8_192 {
            QuantChoice::Current
        } else {
            QuantChoice::Q4
        };
        let best_ctx = cur_ctx_1x.max(q4_ctx_1x);
        let ev_best = evaluate_combo(
            model,
            budget,
            best,
            best_ctx.min(base_ctx),
            KvPrecision::Int8,
            1,
        );
        let ev_q6 = evaluate_combo(model, budget, QuantChoice::Q6, 8_192, KvPrecision::Int8, 1);
        out.push(TuningScenario {
            if_label: "max quality".into(),
            then_recipe: format!(
                "{} ({}) · ≤{} @1x {kv8}{}",
                q_label(best),
                compact_gib(ev_best.weights_bytes),
                compact_tokens(best_ctx),
                format_tps_short(ev_best.est_tps)
            ),
            else_label: q6_label.clone(),
            else_recipe: format!(
                "{q6_label} ({}) +{} over budget",
                compact_gib(ev_q6.weights_bytes),
                compact_gib(ev_q6.headroom_bytes.unsigned_abs())
            ),
            grade: ev_best.grade,
            else_overflow: true,
        });
    } else {
        let ev_q4 = evaluate_combo(model, budget, QuantChoice::Q4, 8_192, KvPrecision::Int8, 1);
        out.push(TuningScenario {
            if_label: "fit budget".into(),
            then_recipe: format!(
                "smaller model ≤{} weights",
                compact_gib(budget.usable_bytes())
            ),
            else_label: q4_label.clone(),
            else_recipe: format!(
                "even {q4_label} ({}) spills +{} over",
                compact_gib(ev_q4.weights_bytes),
                compact_gib(ev_q4.headroom_bytes.unsigned_abs())
            ),
            grade: FitGrade::Overflow,
            else_overflow: true,
        });
    }

    // 2. Max single-user decode speed vs current quant precision.
    let ev_cur = evaluate_combo(
        model,
        budget,
        QuantChoice::Current,
        base_ctx,
        KvPrecision::Int8,
        1,
    );
    let ev_q4 = evaluate_combo(
        model,
        budget,
        QuantChoice::Q4,
        base_ctx,
        KvPrecision::Int8,
        1,
    );
    if ev_q4.grade != FitGrade::Overflow
        && (ev_q4.weights_bytes as f64) < (ev_cur.weights_bytes as f64) * 0.95
    {
        let pct_gain = match (ev_q4.est_tps, ev_cur.est_tps) {
            (Some(fast), Some(base)) if base > 0.0 && fast > base => {
                format!(", +{:.0}%", (fast / base - 1.0) * 100.0)
            }
            _ => String::new(),
        };
        let speed_part = ev_q4
            .est_tps
            .map(|v| format!(" (~{v:.0}t/s{pct_gain})"))
            .unwrap_or_default();
        out.push(TuningScenario {
            if_label: "max speed".into(),
            then_recipe: format!(
                "{q4_label} ({}) · 1x {kv8}{speed_part}",
                compact_gib(ev_q4.weights_bytes)
            ),
            else_label: "keep qual".into(),
            else_recipe: format!(
                "{cur_label} ({}){}",
                compact_gib(ev_cur.weights_bytes),
                format_tps_short(ev_cur.est_tps)
            ),
            grade: ev_q4.grade,
            else_overflow: false,
        });
    } else {
        let ev_2x = evaluate_combo(
            model,
            budget,
            QuantChoice::Current,
            base_ctx,
            KvPrecision::Int8,
            2,
        );
        let else_recipe = match (ev_2x.est_tps, ev_cur.est_tps) {
            (Some(t2), Some(_)) => format!(
                "2x cuts per-user to ~{t2:.0}t/s (total ~{:.0}t/s)",
                t2 * 2.0
            ),
            _ => format!(
                "2x adds {} KV + lane state",
                compact_gib(ev_2x.total_bytes.saturating_sub(ev_cur.total_bytes))
            ),
        };
        out.push(TuningScenario {
            if_label: "max speed".into(),
            then_recipe: format!(
                "keep {cur_label} · 1x {kv8}{}",
                format_tps_short(ev_cur.est_tps)
            ),
            else_label: "2+ slots".into(),
            else_recipe,
            grade: ev_cur.grade,
            else_overflow: ev_2x.grade == FitGrade::Overflow,
        });
    }

    // 3. Long context: KV cache quantization tradeoff at loaded model quant.
    let ctx_int8_1x = max_context_for(model, budget, QuantChoice::Current, KvPrecision::Int8, 1);
    let ctx_fp16_1x = max_context_for(model, budget, QuantChoice::Current, KvPrecision::Fp16, 1);
    let ctx_int4_1x = max_context_for(model, budget, QuantChoice::Current, KvPrecision::Int4, 1);
    if ctx_int8_1x > 0 {
        let ev_int8_max = evaluate_combo(
            model,
            budget,
            QuantChoice::Current,
            ctx_int8_1x,
            KvPrecision::Int8,
            1,
        );
        let ev_fp16_same = evaluate_combo(
            model,
            budget,
            QuantChoice::Current,
            ctx_int8_1x,
            KvPrecision::Fp16,
            1,
        );
        let saved = ev_fp16_same.kv_bytes.saturating_sub(ev_int8_max.kv_bytes);
        let saved_str = if saved >= 512 * 1024 * 1024 {
            format!(", -{}", compact_gib(saved))
        } else {
            String::new()
        };
        let (else_label, else_recipe, else_overflow) = if ctx_int8_1x > ctx_fp16_1x {
            let q4_extra = if ctx_int4_1x > ctx_int8_1x {
                format!(" ({kv4} → ≤{})", compact_tokens(ctx_int4_1x))
            } else {
                String::new()
            };
            (
                format!("{fp16} KV"),
                format!("caps ctx ≤{}{q4_extra}", compact_tokens(ctx_fp16_1x)),
                false,
            )
        } else {
            let ctx_int8_2x =
                max_context_for(model, budget, QuantChoice::Current, KvPrecision::Int8, 2);
            let ctx_fp16_2x =
                max_context_for(model, budget, QuantChoice::Current, KvPrecision::Fp16, 2);
            if ctx_fp16_2x < ctx_int8_2x {
                (
                    format!("{fp16} @2x"),
                    format!(
                        "caps ≤{} vs {kv8} ≤{}",
                        compact_tokens(ctx_fp16_2x),
                        compact_tokens(ctx_int8_2x)
                    ),
                    false,
                )
            } else {
                (
                    format!("{fp16} KV"),
                    format!(
                        "uses {} @{} vs {}",
                        compact_gib(ev_fp16_same.total_bytes),
                        compact_tokens(ctx_int8_1x),
                        compact_gib(ev_int8_max.total_bytes)
                    ),
                    ev_fp16_same.grade == FitGrade::Overflow,
                )
            }
        };
        out.push(TuningScenario {
            if_label: "long context".into(),
            then_recipe: format!(
                "{kv8} KV · {} @1x ({}{saved_str})",
                compact_tokens(ctx_int8_1x),
                compact_gib(ev_int8_max.total_bytes)
            ),
            else_label,
            else_recipe,
            grade: ev_int8_max.grade,
            else_overflow,
        });
    }

    // 4. Multi-user concurrency vs context cap at loaded quant + int8 KV.
    let best_ctx_for = |slots: u8| -> Option<(usize, u64, ComboEval)> {
        CONTEXT_PRESETS
            .iter()
            .enumerate()
            .rev()
            .find_map(|(i, &ctx)| {
                let ev = evaluate_combo(
                    model,
                    budget,
                    QuantChoice::Current,
                    ctx,
                    KvPrecision::Int8,
                    slots,
                );
                (ev.grade != FitGrade::Overflow).then_some((i, ctx, ev))
            })
    };
    let long_target = model
        .context_trained
        .filter(|c| *c > 0)
        .unwrap_or(262_144)
        .min(262_144);
    if let Some((_, ctx_4x, ev_4x)) = best_ctx_for(4) {
        let agg = ev_4x
            .est_tps
            .map(|t| format!(", ~{:.0}t/s", t * 4.0))
            .unwrap_or_default();
        let ev_4x_long = evaluate_combo(
            model,
            budget,
            QuantChoice::Current,
            long_target,
            KvPrecision::Int8,
            4,
        );
        let (else_label, else_recipe, else_overflow) = if ev_4x_long.grade == FitGrade::Overflow {
            let ok_slots = max_slots_for(
                model,
                budget,
                QuantChoice::Current,
                long_target,
                KvPrecision::Int8,
            );
            (
                format!("{} ctx", compact_tokens(long_target)),
                format!(
                    "stay ≤{ok_slots}x (4x spills +{})",
                    compact_gib(ev_4x_long.headroom_bytes.unsigned_abs())
                ),
                true,
            )
        } else if let Some((_, ctx_8x, ev_8x)) = best_ctx_for(8) {
            (
                "8 slots".into(),
                format!(
                    "fits ≤{} ({})",
                    compact_tokens(ctx_8x),
                    compact_gib(ev_8x.total_bytes)
                ),
                false,
            )
        } else {
            (
                "8 slots".into(),
                format!("spills → drop to {q4_label} or keep ≤4x"),
                true,
            )
        };
        out.push(TuningScenario {
            if_label: "multi-user".into(),
            then_recipe: format!(
                "4x · cap ≤{} ({}{agg})",
                compact_tokens(ctx_4x),
                compact_gib(ev_4x.total_bytes)
            ),
            else_label,
            else_recipe,
            grade: ev_4x.grade,
            else_overflow,
        });
    } else if let Some((_, ctx_2x, ev_2x)) = best_ctx_for(2) {
        out.push(TuningScenario {
            if_label: "multi-user".into(),
            then_recipe: format!(
                "2x · cap ≤{} ({})",
                compact_tokens(ctx_2x),
                compact_gib(ev_2x.total_bytes)
            ),
            else_label: "4+ slots".into(),
            else_recipe: format!("overflows → drop quant to {q4_label}"),
            grade: ev_2x.grade,
            else_overflow: true,
        });
    } else {
        out.push(TuningScenario {
            if_label: "multi-user".into(),
            then_recipe: "1 slot only on this budget".into(),
            else_label: "2+ slots".into(),
            else_recipe: format!("drop quant to {q4_label} or smaller model"),
            grade: FitGrade::Tight,
            else_overflow: true,
        });
    }

    out
}

fn build_live_summary(sample: &Sample) -> Option<String> {
    if sample.llm_provider == "none" || sample.llm_model.is_empty() || sample.llm_model == "—" {
        return None;
    }
    let mut parts = Vec::new();
    if let Some(tps) = sample.llm_generation_tps.filter(|tps| *tps > 0.0) {
        parts.push(format!("live {tps:.1} tok/s"));
    }
    if let Some(est) = efficiency::of_sample(sample) {
        parts.push(format!("{:.0}% of {}", est.share * 100.0, est.peak.label()));
    }
    if let Some(cache) = sample.llm_prefix_hit_rate.or(sample.llm_cache_efficiency) {
        parts.push(format!("cache {:.0}%", cache));
    }
    if let Some(acc) = sample.llm_draft_acceptance {
        parts.push(format!("draft {:.0}%", acc * 100.0));
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

#[allow(clippy::too_many_arguments)]
fn build_headline(
    engine: EngineKind,
    budget: &HardwareBudget,
    active_model: Option<&ActiveModelProfile>,
    selected: Option<&ComboEval>,
    max_ctx: Option<u64>,
    max_slots: Option<u8>,
    context_tokens: u64,
    concurrency: u8,
) -> String {
    match (active_model, selected) {
        (Some(model), Some(eval)) => {
            let status = match eval.grade {
                FitGrade::Comfortable => format!(
                    "Fits ({:.0}% of {})",
                    eval.budget_pct,
                    bytes(budget.budget_bytes)
                ),
                FitGrade::Tight => format!(
                    "Tight fit ({:.0}% of {})",
                    eval.budget_pct,
                    bytes(budget.budget_bytes)
                ),
                FitGrade::Overflow => format!(
                    "Over budget by {} ({:.0}%)",
                    bytes(eval.headroom_bytes.unsigned_abs()),
                    eval.budget_pct
                ),
            };
            let ctx_cap = max_ctx
                .filter(|c| *c > 0)
                .map(|c| format!(" · max ctx @{concurrency}x: {}", compact_tokens(c)))
                .unwrap_or_default();
            let slot_cap = max_slots
                .map(|s| format!(" · max slots @{}: {s}", compact_tokens(context_tokens)))
                .unwrap_or_default();
            let speed = eval
                .est_tps
                .map(|tps| format!(" · ~{tps:.0} tok/s"))
                .unwrap_or_default();
            let _ = model;
            format!("{status}{ctx_cap}{slot_cap}{speed}")
        }
        _ => format!(
            "No live model loaded · {} has {} usable budget for weights + KV",
            engine.label(),
            bytes(budget.usable_bytes())
        ),
    }
}

fn recommended_slots(budget: &HardwareBudget, max_slots: Option<u8>) -> u8 {
    let hw_default = {
        let gib = budget.budget_bytes / (1 << 30);
        if gib >= 128 {
            4
        } else if gib >= 48 {
            2
        } else {
            1
        }
    };
    match max_slots {
        Some(0) => 1,
        Some(cap) => cap.min(hw_default.max(2)),
        None => hw_default,
    }
}

#[allow(clippy::too_many_arguments)]
fn build_advice(
    engine: EngineKind,
    engine_is_live: bool,
    sample: &Sample,
    limits: &[Limit],
    budget: &HardwareBudget,
    active_model: Option<&ActiveModelProfile>,
    selected_eval: Option<&ComboEval>,
    context_tokens: u64,
    kv_precision: KvPrecision,
    concurrency: u8,
    kv_savings_vs_fp16: u64,
    max_slots: Option<u8>,
) -> Vec<AdviceItem> {
    let mut items = Vec::new();
    let ctx_label = compact_tokens(context_tokens);
    let rec_slots = recommended_slots(budget, max_slots);
    let total_ctx = context_tokens.saturating_mul(u64::from(concurrency));
    let kv_bytes = selected_eval.map_or(0, |e| e.kv_bytes);

    // 1. Live-measured bottleneck callouts (pinned at the top when active).
    if engine_is_live {
        if limits.iter().any(|limit| limit.id == "weights_from_disk") || sample.disk.weights > 0 {
            items.push(AdviceItem {
                impact: AdviceImpact::LiveAction,
                parameter: "Weight size (active spill)".into(),
                value: format!(
                    "Drop 1 quant step ({})",
                    QuantChoice::Q4.label(engine.quant_family(), None)
                ),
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

    // 2. Host-level macOS Metal wired limit guidance.
    if budget.is_apple_silicon && budget.total_ram_bytes > 0 {
        let target_mb = (budget.total_ram_bytes * 82 / 100) / (1024 * 1024);
        let current_pct = budget
            .metal_wired_limit
            .map(|limit| limit as f64 / budget.total_ram_bytes as f64 * 100.0);
        match current_pct {
            Some(pct) if pct >= 80.0 => {
                items.push(AdviceItem {
                    impact: AdviceImpact::Active,
                    parameter: "iogpu.wired_limit_mb".into(),
                    value: format!(
                        "{} ({pct:.0}% RAM) ✓",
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
                    reason: "macOS defaults to ~67–75% wired RAM; raising it keeps weights and KV in GPU.".into(),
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
    } else if kv_bytes > 0 {
        format!("KV uses ~{} at {ctx_label}×{concurrency}", bytes(kv_bytes))
    } else {
        format!("Sizes KV for {ctx_label}×{concurrency}")
    };

    let lane_note = active_model
        .filter(|m| m.per_slot_state_bytes > 0)
        .map(|m| format!(" (each lane ~{})", bytes(m.per_slot_state_bytes)))
        .unwrap_or_default();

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
                value: format!("{rec_slots}{lane_note}"),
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
        }
        EngineKind::Splash => {
            let draft_active = engine_is_live
                && (sample.model.draft == Some(true) || sample.llm_draft_acceptance.is_some());
            if draft_active {
                let status = match (sample.llm_draft_acceptance, sample.llm_tokens_per_pass) {
                    (Some(acc), Some(tpp)) => {
                        format!("active · {:.0}% accept · {tpp:.1} tok/pass ✓", acc * 100.0)
                    }
                    (Some(acc), None) => format!("active · {:.0}% accept ✓", acc * 100.0),
                    _ => "active ✓".into(),
                };
                items.push(AdviceItem {
                    impact: AdviceImpact::Active,
                    parameter: "DFlash draft model".into(),
                    value: status,
                    effect: "Multiplying tokens per memory pass".into(),
                    reason: "Drafting is active; acceptance ≥40% delivers strong decode speedup on Apple Silicon.".into(),
                });
            } else {
                items.push(AdviceItem {
                    impact: AdviceImpact::High,
                    parameter: "DFlash draft model".into(),
                    value: "--draft-model <matched DFlash>".into(),
                    effect: "+1.8–3.0× decode tok/s".into(),
                    reason: "Draft acceptance ≥40% multiplies tokens per memory pass on bandwidth-bound Macs.".into(),
                });
            }
            items.push(AdviceItem {
                impact: if engine_is_live {
                    AdviceImpact::Active
                } else {
                    AdviceImpact::High
                },
                parameter: "KV cache pages (int8)".into(),
                value: if kv_bytes > 0 {
                    format!("active · {} @ {ctx_label}×{concurrency} ✓", bytes(kv_bytes))
                } else {
                    format!("int8 active @ {ctx_label}×{concurrency}")
                },
                effect: "Half the RAM of BF16 KV".into(),
                reason:
                    "Splash stores paged int8 KV with 1/64 scale overhead; size max_context to fit."
                        .into(),
            });
            items.push(AdviceItem {
                impact: AdviceImpact::High,
                parameter: "max_concurrency (lanes)".into(),
                value: format!("{rec_slots} lane(s){lane_note}"),
                effect: "Bounds fixed per-lane state".into(),
                reason: "Every active lane reserves recurrent/draft state cells; excess lanes tighten KV room.".into(),
            });
            items.push(AdviceItem {
                impact: AdviceImpact::Medium,
                parameter: "Weight quant (GGUF)".into(),
                value: "Compare Q4_K_M / UD-Q4_K_XL / Q6_K [w]".into(),
                effect: "Keeps all layers in Metal".into(),
                reason: "Press w to simulate dropping or raising one quant step against this server's budget.".into(),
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
                parameter: "-fa on -ctk -ctv".into(),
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
                effect: format!("{ctx_label} per slot reserved at load"),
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
                reason: "Partial CPU offload drops speed sharply; pick a smaller quant instead of splitting.".into(),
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
                reason: "Halves context memory so deeper windows and extra slots fit cleanly."
                    .into(),
            });
            items.push(AdviceItem {
                impact: AdviceImpact::High,
                parameter: "Context Length & Concurrency".into(),
                value: format!("ctx {ctx_label} · max concurrent {rec_slots}"),
                effect: "Avoids upfront OOM / swap".into(),
                reason: "LM Studio allocates context upfront for GGUF; keep concurrency aligned with the matrix.".into(),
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
                value: if budget.has_nvidia {
                    "fp8".into()
                } else {
                    "auto".into()
                },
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
                reason:
                    "Marlin 4-bit and native FP8 kernels read far fewer weight bytes per token."
                        .into(),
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
                reason: "Accelerates memory-bound decode without extra VRAM when the model ships MTP/EAGLE heads.".into(),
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
                reason: "Continuous batching scales aggregate throughput while bounding unified RAM pressure.".into(),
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
                    "Auto-evicts idle backends so the primary LLM keeps the whole memory budget."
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
                reason: "Keep total weights + upfront context comfortably inside the server's GPU budget.".into(),
            });
            items.push(AdviceItem {
                impact: AdviceImpact::High,
                parameter: "Context Length".into(),
                value: format!("{context_tokens} tokens"),
                effect: kv_save_note,
                reason: "GPT4All reserves context upfront; oversized windows trigger swap on tight hosts.".into(),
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
                value: if kv_bytes > 0 {
                    format!("Keep KV ≤ ~{} ({ctx_label}×{concurrency})", bytes(kv_bytes))
                } else {
                    format!("Size pool for {ctx_label}×{concurrency}")
                },
                effect: "Avoids prefix cache churn".into(),
                reason: "Watch Strata's KV occupancy gauge; once >85% it evicts cached prompts and raises TTFT.".into(),
            });
            items.push(AdviceItem {
                impact: AdviceImpact::High,
                parameter: "Weight quant (Apple Silicon)".into(),
                value: format!(
                    "{} / {}",
                    QuantChoice::Q4.label(QuantFamily::Mlx, None),
                    QuantChoice::Q6.label(QuantFamily::Mlx, None)
                ),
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
                value: format!("ctx {ctx_label} · {rec_slots} slot(s)"),
                effect: "Fits resident + KV comfortably".into(),
                reason: "Keep active model + KV below 88% of budget to maintain fast TTFT.".into(),
            });
        }
        EngineKind::Magnitude => {
            items.push(AdviceItem {
                impact: AdviceImpact::High,
                parameter: "Model quant & GPU offload".into(),
                value: "4-bit (Q4_K_M / MLX 4-bit)".into(),
                effect: "Fastest local decode & lowest RAM".into(),
                reason:
                    "Keep total weights + KV below 88% of server budget to prevent disk paging."
                        .into(),
            });
            items.push(AdviceItem {
                impact: AdviceImpact::High,
                parameter: "Context & concurrency".into(),
                value: format!("ctx {ctx_label} · {rec_slots} slot(s)"),
                effect: kv_save_note,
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
