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
pub(crate) const CONTEXT_PRESETS: [u64; 7] =
    [8_192, 16_384, 32_768, 65_536, 131_072, 262_144, 524_288];
/// Largest context the Advisor plans for when the model names no ceiling.
const CONTEXT_CAP: u64 = 524_288;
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

/// Every inference engine mlxtop supports, backed by the unified registry.
pub(crate) use crate::provider_registry::ProviderId as EngineKind;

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
    pub(crate) fn from_provider(provider: &str, engine: Option<&str>) -> Option<Self> {
        if engine == Some("Splash") && provider == "oMLX" {
            return Some(Self::Splash);
        }
        crate::provider_registry::find_by_name(provider).map(|entry| entry.id)
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::MlxServe => "mlx-serve / sushi",
            other => other.canonical(),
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
            Self::Omlx
            | Self::MlxLm
            | Self::MlxServe
            | Self::TensorFold
            | Self::Strata
            | Self::Basalt => QuantFamily::Mlx,
            Self::Vllm | Self::Sglang => QuantFamily::GpuServe,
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
    K8v4,
    K8v5,
    Int4,
}

impl KvPrecision {
    pub(crate) const ALL: [Self; 3] = [Self::Fp16, Self::Int8, Self::Int4];

    pub(crate) fn for_engine(engine: EngineKind, selected: Self) -> Vec<Self> {
        match engine {
            EngineKind::Basalt => {
                let mut list = vec![Self::Fp16, Self::Int8, Self::K8v4];
                if selected == Self::K8v5 {
                    list.push(Self::K8v5);
                }
                list.push(Self::Int4);
                list
            }
            _ => Self::ALL.to_vec(),
        }
    }

    pub(crate) fn next_for(self, engine: EngineKind) -> Self {
        let choices = Self::for_engine(engine, self);
        let idx = choices.iter().position(|c| *c == self).unwrap_or(0);
        choices[(idx + 1) % choices.len()]
    }

    pub(crate) fn step_for(self, engine: EngineKind, down: bool) -> Self {
        let choices = Self::for_engine(engine, self);
        let idx = choices.iter().position(|c| *c == self).unwrap_or(0);
        let next = if down {
            (idx + 1).min(choices.len() - 1)
        } else {
            idx.saturating_sub(1)
        };
        choices[next]
    }

    /// The precision a runtime names for its KV cache (`int8`, `q8_0`,
    /// `nvfp4`, `k8v4`, `k8v5`, `bf16`).
    pub(crate) fn from_dtype(name: &str) -> Option<Self> {
        let name = name.trim().to_ascii_lowercase();
        match name.as_str() {
            "f16" | "fp16" | "bf16" | "float16" | "bfloat16" | "half" => Some(Self::Fp16),
            "int8" | "q8_0" | "q8" | "8bit" | "8-bit" => Some(Self::Int8),
            "k8v4" => Some(Self::K8v4),
            "k8v5" => Some(Self::K8v5),
            "int4" | "q4_0" | "q4" | "4bit" | "4-bit" | "nvfp4" | "mxfp4" | "fp4" => {
                Some(Self::Int4)
            }
            other if other.starts_with("fp8") => Some(Self::Int8),
            _ => None,
        }
    }

    /// Relative KV memory size vs FP16/BF16 (includes scale overhead).
    pub(crate) fn factor(self) -> f64 {
        match self {
            Self::Fp16 => 1.00,
            Self::Int8 => 0.52,
            Self::K8v5 => 0.44,
            Self::K8v4 => 0.40,
            Self::Int4 => 0.28,
        }
    }

    pub(crate) fn label(self, engine: EngineKind) -> &'static str {
        match (engine, self) {
            (EngineKind::Vllm | EngineKind::Sglang, Self::Int8) => "FP8",
            (EngineKind::Omlx, Self::Int8) => "TQ 8-bit",
            (EngineKind::Omlx, Self::Int4) => "TQ 4-bit",
            (EngineKind::Splash | EngineKind::Basalt, Self::Int8) => "int8",
            // NVFP4: 4-bit values with an 8-bit scale per 16, ~0.28× FP16.
            (EngineKind::Basalt, Self::Int4) => "NVFP4",
            (_, Self::Fp16) => "FP16",
            (_, Self::Int8) => "Q8_0",
            (_, Self::K8v4) => "K8V4",
            (_, Self::K8v5) => "K8V5",
            (_, Self::Int4) => "Q4_0",
        }
    }
}

/// Which tuning knob row on `4 Advisor` currently receives `←`/`→`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum AdvisorFocus {
    Quant,
    #[default]
    Context,
    Kv,
    Users,
    Engine,
}

impl AdvisorFocus {
    pub(crate) const ALL: [Self; 5] = [
        Self::Quant,
        Self::Context,
        Self::Kv,
        Self::Users,
        Self::Engine,
    ];

    pub(crate) fn step(self, down: bool) -> Self {
        let idx = Self::ALL.iter().position(|f| *f == self).unwrap_or(0);
        let len = Self::ALL.len();
        let next = if down {
            (idx + 1) % len
        } else {
            (idx + len - 1) % len
        };
        Self::ALL[next]
    }
}

/// Cache key for memoizing `AdvisorReport::build` across redraw frames.
#[derive(Clone, Debug, PartialEq, Eq)]
struct AdvisorCacheKey {
    focus: AdvisorFocus,
    sequence: u64,
    provider: String,
    model: String,
    engine_override: Option<EngineKind>,
    quant_choice: QuantChoice,
    context_index: usize,
    kv_precision: KvPrecision,
    concurrency_index: usize,
    context_tokens: u64,
    context_is_live: bool,
    kv_is_live: bool,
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
    /// Whether context and KV cache follow what the live server is set to
    /// until the operator picks a value.
    pub(crate) context_follows_live: bool,
    pub(crate) kv_follows_live: bool,
    pub(crate) focus: AdvisorFocus,
    pub(crate) scroll: usize,
    pub(crate) max_scroll: std::cell::Cell<usize>,
    cached_report: std::cell::RefCell<Option<(AdvisorCacheKey, std::rc::Rc<AdvisorReport>)>>,
}

impl Default for AdvisorState {
    fn default() -> Self {
        Self {
            engine_override: None,
            quant_choice: QuantChoice::Current,
            context_index: 2, // 32,768 tokens
            kv_precision: KvPrecision::Int8,
            concurrency_index: 0, // 1 user
            context_follows_live: true,
            kv_follows_live: true,
            focus: AdvisorFocus::Context,
            scroll: 0,
            max_scroll: std::cell::Cell::new(0),
            cached_report: std::cell::RefCell::new(None),
        }
    }
}

impl AdvisorState {
    pub(crate) fn report_for(
        &self,
        collector: &crate::collector::CollectorView,
    ) -> std::rc::Rc<AdvisorReport> {
        let sample = &collector.current;

        let key = AdvisorCacheKey {
            focus: self.focus,
            sequence: sample.sequence,
            provider: sample.llm_provider.clone(),
            model: sample.llm_model.clone(),
            engine_override: self.engine_override,
            quant_choice: self.quant_choice,
            context_index: self.context_index,
            kv_precision: self.effective_kv(sample),
            concurrency_index: self.concurrency_index,
            context_tokens: self.effective_context(sample),
            context_is_live: self.context_follows_live && self.live_context(sample).is_some(),
            kv_is_live: self.kv_follows_live && self.live_kv(sample).is_some(),
        };
        if let Some((cached_key, cached)) = self.cached_report.borrow().as_ref() {
            if sample.sequence != 0 && *cached_key == key {
                return std::rc::Rc::clone(cached);
            }
        }
        let limits = crate::limits::of(collector);
        let mut report = AdvisorReport::build(sample, &limits, self);
        if let Some(capacity) = crate::workload::Capacity::of(sample) {
            let points = &collector.timeline;
            let demand = crate::inspect::workload_window(points, points.len().saturating_sub(1));
            report.options = Some(crate::workload::Review::new(
                Some(&capacity),
                &demand,
                Some(&report),
            ));
        }
        let built = std::rc::Rc::new(report);
        *self.cached_report.borrow_mut() = Some((key, std::rc::Rc::clone(&built)));
        built
    }
    pub(crate) fn context_tokens(&self) -> u64 {
        CONTEXT_PRESETS[self.context_index.min(CONTEXT_PRESETS.len() - 1)]
    }

    pub(crate) fn concurrency(&self) -> u8 {
        CONCURRENCY_PRESETS[self.concurrency_index.min(CONCURRENCY_PRESETS.len() - 1)]
    }

    /// The context the live server is set to allow, when the Advisor shows
    /// the live engine.
    pub(crate) fn live_context(&self, sample: &Sample) -> Option<u64> {
        let (engine, live) = self.resolved_engine(sample);
        if !live {
            return None;
        }
        sample
            .model
            .context_configured
            .or_else(|| {
                (engine == EngineKind::Basalt)
                    .then(|| launch_flag(sample, "--max-context")?.parse().ok())
                    .flatten()
            })
            .filter(|tokens| *tokens > 0)
    }

    /// The KV cache precision the live server runs, when the Advisor shows
    /// the live engine and models that precision.
    pub(crate) fn live_kv(&self, sample: &Sample) -> Option<KvPrecision> {
        let (engine, live) = self.resolved_engine(sample);
        if !live {
            return None;
        }
        sample
            .model
            .kv_dtype
            .as_deref()
            .and_then(KvPrecision::from_dtype)
            .or_else(|| {
                (engine == EngineKind::Basalt)
                    .then(|| KvPrecision::from_dtype(&launch_flag(sample, "--kv")?))
                    .flatten()
            })
    }

    /// The context the report plans for: the live server's until the
    /// operator picks a preset.
    pub(crate) fn effective_context(&self, sample: &Sample) -> u64 {
        self.context_follows_live
            .then(|| self.live_context(sample))
            .flatten()
            .unwrap_or_else(|| self.context_tokens())
    }

    /// The KV precision the report plans for: the live server's until the
    /// operator picks one.
    pub(crate) fn effective_kv(&self, sample: &Sample) -> KvPrecision {
        let selected = self
            .kv_follows_live
            .then(|| self.live_kv(sample))
            .flatten()
            .unwrap_or(self.kv_precision);
        if matches!(selected, KvPrecision::K8v4 | KvPrecision::K8v5)
            && self.resolved_engine(sample).0 != EngineKind::Basalt
        {
            KvPrecision::Int8
        } else {
            selected
        }
    }

    /// Leave the live context for the presets: the preset nearest to it
    /// becomes the operator's starting point.
    fn take_context(&mut self, sample: &Sample) {
        if std::mem::take(&mut self.context_follows_live) {
            if let Some(live) = self.live_context(sample) {
                self.context_index = nearest_preset(live);
            }
        }
    }

    fn take_kv(&mut self, sample: &Sample) {
        if std::mem::take(&mut self.kv_follows_live) {
            if let Some(live) = self.live_kv(sample) {
                self.kv_precision = live;
            }
        }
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

    pub(crate) fn step_focus(&mut self, down: bool) {
        self.focus = self.focus.step(down);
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
        self.context_follows_live = true;
        self.kv_follows_live = true;
        self.scroll = 0;
    }

    pub(crate) fn cycle_quant(&mut self) {
        self.quant_choice = self.quant_choice.next();
    }

    pub(crate) fn step_quant(&mut self, sample: &Sample, right: bool) {
        let order = quant_display_order(sample);
        let idx = order
            .iter()
            .position(|c| *c == self.quant_choice)
            .unwrap_or(0);
        let next = if right {
            (idx + 1).min(order.len() - 1)
        } else {
            idx.saturating_sub(1)
        };
        self.quant_choice = order[next];
    }

    pub(crate) fn step_context(&mut self, sample: &Sample, right: bool) {
        let live = self
            .context_follows_live
            .then(|| self.live_context(sample))
            .flatten();
        self.take_context(sample);
        if let Some(live) = live {
            // From a live value between presets, the first step lands on
            // the preset on that side of it.
            let preset = CONTEXT_PRESETS[self.context_index];
            if (right && preset > live) || (!right && preset < live) {
                return;
            }
        }
        let last = CONTEXT_PRESETS.len() - 1;
        self.context_index = if right {
            (self.context_index + 1).min(last)
        } else {
            self.context_index.saturating_sub(1)
        };
    }

    pub(crate) fn cycle_context(&mut self, sample: &Sample, forward: bool) {
        self.take_context(sample);
        let len = CONTEXT_PRESETS.len();
        self.context_index = if forward {
            (self.context_index + 1) % len
        } else {
            (self.context_index + len - 1) % len
        };
    }

    pub(crate) fn cycle_kv(&mut self, sample: &Sample) {
        let engine = self.resolved_engine(sample).0;
        let current = self.effective_kv(sample);
        self.take_kv(sample);
        self.kv_precision = current.next_for(engine);
    }

    pub(crate) fn step_kv(&mut self, sample: &Sample, right: bool) {
        let engine = self.resolved_engine(sample).0;
        let current = self.effective_kv(sample);
        self.take_kv(sample);
        self.kv_precision = current.step_for(engine, right);
    }

    pub(crate) fn step_concurrency(&mut self, right: bool) {
        let last = CONCURRENCY_PRESETS.len() - 1;
        self.concurrency_index = if right {
            (self.concurrency_index + 1).min(last)
        } else {
            self.concurrency_index.saturating_sub(1)
        };
    }

    pub(crate) fn cycle_concurrency(&mut self) {
        self.concurrency_index = (self.concurrency_index + 1) % CONCURRENCY_PRESETS.len();
    }

    pub(crate) fn step_focused(&mut self, sample: &Sample, right: bool) {
        match self.focus {
            AdvisorFocus::Quant => self.step_quant(sample, right),
            AdvisorFocus::Context => self.step_context(sample, right),
            AdvisorFocus::Kv => self.step_kv(sample, right),
            AdvisorFocus::Users => self.step_concurrency(right),
            AdvisorFocus::Engine => self.step_engine(sample, right),
        }
    }

    pub(crate) fn activate_focused(&mut self, sample: &Sample) {
        match self.focus {
            AdvisorFocus::Quant => self.cycle_quant(),
            AdvisorFocus::Context => self.cycle_context(sample, true),
            AdvisorFocus::Kv => self.cycle_kv(sample),
            AdvisorFocus::Users => self.cycle_concurrency(),
            AdvisorFocus::Engine => self.step_engine(sample, true),
        }
    }
}

/// The preset closest to `tokens` on a log scale, the larger on a tie.
pub(crate) fn nearest_preset(tokens: u64) -> usize {
    let target = (tokens.max(1) as f64).log2();
    CONTEXT_PRESETS
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| {
            let da = ((**a as f64).log2() - target).abs();
            let db = ((**b as f64).log2() - target).abs();
            da.total_cmp(&db).then(b.cmp(a))
        })
        .map_or(0, |(idx, _)| idx)
}

/// The value of `flag` on the command line of the runtime's first process
/// that carries it: `--flag value` or `--flag=value`.
fn launch_flag(sample: &Sample, flag: &str) -> Option<String> {
    sample.llm_processes.iter().find_map(|process| {
        let mut tokens = process.command.split_whitespace();
        while let Some(token) = tokens.next() {
            if token == flag {
                return tokens.next().map(ToOwned::to_owned);
            }
            if let Some(value) = token
                .strip_prefix(flag)
                .and_then(|rest| rest.strip_prefix('='))
            {
                return Some(value.to_owned());
            }
        }
        None
    })
}

/// Whether `flag` appears on the command line of any runtime process.
fn launch_flag_present(sample: &Sample, flag: &str) -> bool {
    sample.llm_processes.iter().any(|process| {
        process
            .command
            .split_whitespace()
            .any(|token| token == flag || token.starts_with(&format!("{flag}=")))
    })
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
        let simulation = crate::simulation::limits(&sample.gpus);
        let peak_gb_s = simulation
            .map(|(_, speed)| speed)
            .or_else(|| chip_facts::of_sample(sample).map(|bw| bw.gb_s));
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
                let mixed = discrete_gpus.iter().any(|g| g.name != *first);
                let chip = if mixed && simulation.is_some() {
                    format!("SIM · {} mixed GPUs", discrete_gpus.len())
                } else if discrete_gpus.len() > 1 {
                    format!("{}× {}", discrete_gpus.len(), first)
                } else {
                    first.clone()
                };
                let source = if discrete_gpus.len() > 1 {
                    format!("{} GPU VRAM", discrete_gpus.len())
                } else {
                    "GPU VRAM".into()
                };
                let budget = simulation.map_or(discrete_vram_total, |(ram, _)| ram);
                let source = if budget < discrete_vram_total {
                    format!("equal split · {} GiB installed", discrete_vram_total >> 30)
                } else {
                    source
                };
                (chip, budget, source, Some(discrete_vram_total))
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
    live_kv_rate: Option<(KvPrecision, u64)>,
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
    } else if upper.contains("NVFP4") {
        Some(4.50)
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
        let (weight_bytes, weights_include_overhead) =
            if let Some(bytes) = facts.resident_weights_bytes.filter(|b| *b > 0) {
                (bytes, false)
            } else if let Some(bytes) = facts.loaded_bytes.filter(|b| *b > 0) {
                (bytes, facts.loaded_includes_overhead)
            } else if let Some(bytes) = facts
                .estimated_bytes
                .or(sample.llm_model_size)
                .filter(|b| *b > 0)
            {
                (bytes, false)
            } else if let Some(bytes) = sample.llm_model_memory.filter(|b| *b > 0) {
                // Basalt's `gpu_memory_used_bytes` already includes CUDA runtime buffers.
                (bytes, sample.llm_provider == "Basalt")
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
            .or_else(|| infer_bpw_from_quant_name(&sample.llm_model))
            .or_else(|| {
                launch_flag(sample, "--model")
                    .as_deref()
                    .and_then(infer_bpw_from_quant_name)
            });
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
        let (kv_fp16_bytes_per_tok, kv_measured) =
            match facts.kv_bytes_per_token().filter(|&bytes| bytes > 0) {
                Some(kv) => {
                    // A reported byte count already includes the active KV format.
                    // Invert the same factor the selector uses for that format.
                    let current_scale = facts
                        .kv_bytes_per_element
                        .filter(|n| n.is_finite() && *n > 0.0)
                        .map(|bpe| (bpe / 2.0).clamp(0.25, 1.0))
                        .or_else(|| {
                            facts
                                .kv_dtype
                                .as_deref()
                                .and_then(KvPrecision::from_dtype)
                                .map(KvPrecision::factor)
                        })
                        .unwrap_or_else(|| {
                            if sample.llm_provider == "Splash"
                                || sample.llm_engine.as_deref() == Some("Splash")
                            {
                                KvPrecision::Int8.factor()
                            } else {
                                1.0
                            }
                        });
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
            live_kv_rate: facts
                .kv_dtype
                .as_deref()
                .and_then(KvPrecision::from_dtype)
                .zip(facts.kv_bytes_per_token_reported.filter(|&n| n > 0)),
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
        if let Some((_, actual)) = self.live_kv_rate.filter(|(live, _)| *live == kv) {
            return actual as f64;
        }
        self.kv_fp16_bytes_per_tok * kv.factor()
    }

    /// The most context worth planning for: what the model was trained
    /// for, else the largest preset.
    pub(crate) fn context_cap(&self) -> u64 {
        self.context_trained
            .filter(|c| *c > 0)
            .unwrap_or(CONTEXT_CAP)
            .min(CONTEXT_CAP)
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

/// One row of the `what fits: quant × ctx × kv cache` answer table.
#[derive(Clone, Debug)]
pub(crate) struct QuantImpactRow {
    pub(crate) label: String,
    pub(crate) is_live: bool,
    pub(crate) selected: bool,
    pub(crate) eval: ComboEval,
    pub(crate) max_context: u64,
    /// Max fitting context window at active parallel user count for `[FP16, int8, Q4]`.
    pub(crate) max_ctx_by_kv: [u64; 3],
    /// Fit grade at `max_ctx_by_kv` (or `Overflow` when weights alone don't fit).
    pub(crate) grade_by_kv: [FitGrade; 3],
    /// Plain-English verdict for this quant on this server.
    pub(crate) verdict: String,
}

/// One row of the `KV precision impact` table.
#[derive(Clone, Debug)]
pub(crate) struct KvImpactRow {
    pub(crate) label: String,
    pub(crate) selected: bool,
    pub(crate) kv_bytes: u64,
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
    pub(crate) options: Option<crate::workload::Review>,
    pub(crate) engine: EngineKind,
    pub(crate) engine_is_live: bool,
    pub(crate) live_summary: Option<String>,
    pub(crate) budget: HardwareBudget,
    pub(crate) active_model: Option<ActiveModelProfile>,
    pub(crate) quant_choice: QuantChoice,
    pub(crate) context_tokens: u64,
    pub(crate) kv_precision: KvPrecision,
    /// Whether context and KV precision are what the live server runs.
    pub(crate) context_is_live: bool,
    pub(crate) kv_is_live: bool,
    pub(crate) concurrency: u8,
    pub(crate) focus: AdvisorFocus,
    pub(crate) selected_eval: Option<ComboEval>,
    pub(crate) max_context_at_users: Option<u64>,
    pub(crate) max_users_at_context: Option<u8>,
    pub(crate) kv_savings_vs_fp16: u64,
    pub(crate) context_matrix: Vec<ContextMatrixRow>,
    pub(crate) quant_impact: Vec<QuantImpactRow>,
    pub(crate) kv_impact: Vec<KvImpactRow>,
    pub(crate) concurrency_tradeoff: Vec<ConcurrencyRow>,
    pub(crate) advice: Vec<AdviceItem>,
    pub(crate) headline: String,
}

pub(crate) fn evaluate_combo(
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
    let headroom_bytes = (i128::from(budget.budget_bytes) - i128::from(total_bytes))
        .clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64;
    let exceeds_training = model
        .context_trained
        .is_some_and(|n| n > 0 && context_tokens > n);
    let grade = if exceeds_training || budget.budget_bytes == 0 || total_bytes > budget.budget_bytes
    {
        FitGrade::Overflow
    } else if (total_bytes as f64) <= budget.budget_bytes as f64 * COMFORTABLE_SHARE {
        FitGrade::Comfortable
    } else {
        FitGrade::Tight
    };
    let est_tps = budget
        .peak_gb_s
        .filter(|_| grade != FitGrade::Overflow)
        .and_then(|peak| {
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
    raw.min(model.context_cap())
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
        let context_tokens = state.effective_context(sample);
        let kv_precision = state.effective_kv(sample);
        let selected_row = nearest_preset(context_tokens);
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
                .enumerate()
                .map(|(idx, &ctx)| ContextMatrixRow {
                    context_tokens: ctx,
                    selected: idx == selected_row,
                    cells: CONCURRENCY_PRESETS.map(|slots| {
                        evaluate_combo(model, &budget, quant_choice, ctx, kv_precision, slots)
                    }),
                })
                .collect();

            let family = engine.quant_family();
            let cap = model.context_cap();
            let kv8_label = KvPrecision::Int8.label(engine);
            let kv4_label = KvPrecision::Int4.label(engine);
            let mut q_rows: Vec<QuantImpactRow> = QuantChoice::ALL
                .iter()
                .map(|&choice| {
                    let eval = evaluate_combo(
                        model,
                        &budget,
                        choice,
                        context_tokens,
                        kv_precision,
                        concurrency,
                    );
                    let max_ctx_by_kv = KvPrecision::ALL
                        .map(|prec| max_context_for(model, &budget, choice, prec, concurrency));
                    let grade_by_kv = [0, 1, 2].map(|i| {
                        let c = max_ctx_by_kv[i];
                        if c == 0 {
                            FitGrade::Overflow
                        } else {
                            evaluate_combo(
                                model,
                                &budget,
                                choice,
                                c,
                                KvPrecision::ALL[i],
                                concurrency,
                            )
                            .grade
                        }
                    });
                    let verdict = quant_verdict(
                        &budget,
                        &eval,
                        max_ctx_by_kv,
                        grade_by_kv,
                        cap,
                        kv8_label,
                        kv4_label,
                    );
                    QuantImpactRow {
                        label: choice.short_label(family, model.quantization.as_deref()),
                        is_live: choice == QuantChoice::Current,
                        selected: choice == quant_choice,
                        eval,
                        max_context: max_context_for(
                            model,
                            &budget,
                            choice,
                            kv_precision,
                            concurrency,
                        ),
                        max_ctx_by_kv,
                        grade_by_kv,
                        verdict,
                    }
                })
                .collect();
            q_rows.sort_by_key(|row| row.eval.weights_bytes);

            let kv_rows = KvPrecision::for_engine(engine, kv_precision)
                .into_iter()
                .map(|prec| {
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
        );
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
            options: None,
            engine,
            engine_is_live,
            live_summary,
            budget,
            active_model,
            quant_choice,
            context_tokens,
            kv_precision,
            context_is_live: state.context_follows_live && state.live_context(sample).is_some(),
            kv_is_live: state.kv_follows_live && state.live_kv(sample).is_some(),
            concurrency,
            focus: state.focus,
            selected_eval,
            max_context_at_users: max_context_at_slots,
            max_users_at_context: max_slots_at_context,
            kv_savings_vs_fp16,
            context_matrix,
            quant_impact,
            kv_impact,
            concurrency_tradeoff,
            advice,
            headline,
        }
    }
}

fn quant_display_order(sample: &Sample) -> [QuantChoice; 5] {
    let mut order = QuantChoice::ALL;
    if let Some(model) = ActiveModelProfile::from_sample(sample) {
        order.sort_by_key(|&c| model.weights_for(c));
    }
    order
}

fn quant_verdict(
    budget: &HardwareBudget,
    eval: &ComboEval,
    max_ctx_by_kv: [u64; 3],
    grade_by_kv: [FitGrade; 3],
    cap: u64,
    kv8: &str,
    kv4: &str,
) -> String {
    if max_ctx_by_kv[2] == 0 {
        let fixed = eval
            .weights_bytes
            .saturating_add(eval.state_bytes)
            .saturating_add(eval.overhead_bytes);
        let over = fixed.saturating_sub(budget.budget_bytes);
        return format!("won't fit (+{} over)", compact_gib(over));
    }
    if eval.grade == FitGrade::Overflow {
        return if eval.headroom_bytes < 0 {
            format!(
                "{} over · {} max",
                compact_gib(eval.headroom_bytes.unsigned_abs()),
                compact_tokens(max_ctx_by_kv[2])
            )
        } else {
            format!("model cap {}", compact_tokens(cap))
        };
    }
    if max_ctx_by_kv[0] >= cap {
        if grade_by_kv[0] == FitGrade::Comfortable {
            format!("FP16 KV fits {}", compact_tokens(cap))
        } else {
            format!("fits · {kv8} KV safer")
        }
    } else if max_ctx_by_kv[1] >= cap {
        format!("needs {kv8} KV for {}", compact_tokens(cap))
    } else if max_ctx_by_kv[2] >= cap {
        format!("needs {kv4} KV for {}", compact_tokens(cap))
    } else {
        format!("up to {} ({kv4} KV)", compact_tokens(max_ctx_by_kv[2]))
    }
}

fn compact_gib(bytes_val: u64) -> String {
    format!("{:.1}G", bytes_val as f64 / (1u64 << 30) as f64)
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
) -> String {
    match (active_model, selected) {
        (Some(model), Some(eval)) => {
            if let Some(cap) = model
                .context_trained
                .filter(|&n| n > 0 && context_tokens > n)
            {
                return format!(
                    "Above trained context {} · selected {} · reduce context",
                    compact_tokens(cap),
                    compact_tokens(context_tokens)
                );
            }
            if budget.budget_bytes == 0 {
                return "Memory budget unavailable · fit unknown".into();
            }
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
                .map(|c| format!(" · max ctx: {}", compact_tokens(c)))
                .unwrap_or_default();
            let slot_cap = max_slots
                .map(|s| format!(" · max users @{}: {s}", compact_tokens(context_tokens)))
                .unwrap_or_default();
            let speed = eval
                .est_tps
                .map(|tps| format!(" · ~{tps:.0} tok/s"))
                .unwrap_or_default();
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
    if engine_is_live && sample.llm_status != "stale" {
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
                value: "Compare two repeated prompts".into(),
                effect: "Check reuse and time to first token".into(),
                reason: "A low hit rate can be normal for unrelated requests. Check for evictions if a repeated prefix is slow on the second run.".into(),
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
                    sample.thermal_display()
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
            _ if matches!(sample.pressure.as_str(), "YELLOW" | "RED") => {
                items.push(AdviceItem {
                    impact: AdviceImpact::High,
                    parameter: "Metal memory limit".into(),
                    value: "Keep the current limit".into(),
                    effect: "Leave room for macOS".into(),
                    reason: "Memory pressure is already elevated. Reduce the working set before considering a higher limit.".into(),
                });
            }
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
                value: "Compare Q4_K_M / UD-Q4_K_XL / Q6_K".into(),
                effect: "Keeps all layers in Metal".into(),
                reason: "Use the Quant row on the left to compare weight size and max context against this server's budget.".into(),
            });
        }
        EngineKind::LlamaCpp => {
            if budget.is_apple_silicon
                || budget.discrete_vram_bytes.is_some()
                || sample.gpus.iter().any(|device| device.unified)
            {
                items.push(AdviceItem {
                    impact: AdviceImpact::High,
                    parameter: "GPU layers".into(),
                    value: "Check VRAM before increasing -ngl".into(),
                    effect: "Reduce transfers between CPU and GPU".into(),
                    reason: "Allow room for the KV cache and other applications. Compare decode speed with the same prompt.".into(),
                });
            } else {
                items.push(AdviceItem {
                    impact: AdviceImpact::High,
                    parameter: "Host RAM only".into(),
                    value: "Start with one slot".into(),
                    effect: "No GPU memory budget detected".into(),
                    reason: "On CPU, watch available RAM while increasing context. If using a GPU, check the driver and device visibility before planning offload.".into(),
                });
            }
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
                reason: "Allow enough context for all slots. Check the per-slot limit in the server log.".into(),
            });
            items.push(AdviceItem {
                impact: AdviceImpact::Medium,
                parameter: "-b / -ub (prefill batch)".into(),
                value: "-b 2048 -ub 512".into(),
                effect: "Test prompt processing speed".into(),
                reason: "Compare time to first token on the same input. Reduce the batch size if memory pressure rises.".into(),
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
                value: format!("--max-model-len {context_tokens} --max-num-seqs {rec_slots}"),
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
                value: if kv_bytes > 0 {
                    format!(
                        "ctx {ctx_label} · KV ~{} (≤ {} total)",
                        bytes(kv_bytes),
                        bytes(budget.usable_bytes())
                    )
                } else {
                    format!("Target ≤ {} total", bytes(budget.usable_bytes()))
                },
                effect: kv_save_note,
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
                value: format!("max_num_seqs = {rec_slots}"),
                effect: "Matches this server's memory ceiling".into(),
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
                parameter: "Concurrency cap".into(),
                value: format!("{rec_slots} active request(s)"),
                effect: "Keeps first-token p95 low".into(),
                reason: "Limits parallel prefill contention on unified memory.".into(),
            });
        }
        EngineKind::Basalt => {
            let kv_flag = match kv_precision {
                KvPrecision::Fp16 => "fp16",
                KvPrecision::Int8 => "int8",
                KvPrecision::K8v4 => "k8v4",
                KvPrecision::K8v5 => "k8v5",
                KvPrecision::Int4 => "nvfp4",
            };
            let live_kv = engine_is_live
                && sample
                    .model
                    .kv_dtype
                    .as_deref()
                    .and_then(KvPrecision::from_dtype)
                    .or_else(|| {
                        engine_is_live
                            .then(|| KvPrecision::from_dtype(&launch_flag(sample, "--kv")?))
                            .flatten()
                    })
                    == Some(kv_precision);
            items.push(AdviceItem {
                impact: if live_kv && kv_precision != KvPrecision::Fp16 {
                    AdviceImpact::Active
                } else {
                    AdviceImpact::High
                },
                parameter: "--kv (KV cache format)".into(),
                value: if live_kv {
                    format!("--kv {kv_flag} · active ✓")
                } else {
                    format!("--kv {kv_flag}")
                },
                effect: kv_save_note,
                reason: "NVFP4 (~0.28× FP16) or int8 KV cache fits multi-hundred-k contexts on 16 GB GPUs.".into(),
            });
            let live_ctx = engine_is_live
                && sample
                    .model
                    .context_configured
                    .or_else(|| launch_flag(sample, "--max-context")?.parse().ok())
                    == Some(context_tokens);
            let ctx_fits = selected_eval
                .as_ref()
                .is_some_and(|e| e.grade != FitGrade::Overflow);
            items.push(AdviceItem {
                impact: if live_ctx && ctx_fits {
                    AdviceImpact::Active
                } else {
                    AdviceImpact::High
                },
                parameter: "--max-context & --max-running".into(),
                value: format!("--max-context {context_tokens} --max-running {rec_slots}"),
                effect: format!("Elastic KV up to {ctx_label} · {rec_slots} slot(s)"),
                reason: "Caps elastic KV growth to what fits alongside resident weights and active slots.".into(),
            });
            let mle_in_ram = engine_is_live
                && (launch_flag_present(sample, "--mle-in-ram")
                    || sample.llm_extras.experts_spilled.is_some_and(|n| n > 0));
            let res_experts = launch_flag(sample, "--resident-experts");
            items.push(AdviceItem {
                impact: if mle_in_ram {
                    AdviceImpact::Active
                } else {
                    AdviceImpact::High
                },
                parameter: "--mle-in-ram & --resident-experts".into(),
                value: match (mle_in_ram, res_experts) {
                    (true, Some(n)) => format!("active · {n} resident/layer ✓"),
                    (true, None) => "active ✓".into(),
                    (false, _) => "--mle-in-ram --resident-experts 6".into(),
                },
                effect: "Streams cold MoE experts from RAM".into(),
                reason: "Keeps hot experts in VRAM and spills cold experts to system RAM so elastic KV has room.".into(),
            });
            items.push(AdviceItem {
                impact: AdviceImpact::Medium,
                parameter: "Model sleep & eviction".into(),
                value: "Sleep idle models quickly".into(),
                effect: "Frees full GPU budget on demand".into(),
                reason: "Basalt tracks loading and sleeping states; putting unused models to sleep stops swap.".into(),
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
                value: format!("ctx {ctx_label} · {rec_slots} parallel user(s)"),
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
