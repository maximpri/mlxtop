// SPDX-License-Identifier: MIT
//! Declarative slowdown signals, causal tiers, limits, and ranking extracted
//! from `analysis.rs`.
use super::{fraction, CorrelationObservation, DISK_ACTIVE_RATE};
use crate::config::Thresholds;
use crate::domain::CorrelationCause;
use crate::formatting::{compact_tokens, rate};

/// What a slowdown can be explained by. Each is judged by the one rule in
/// `crate::anomaly`, against its own usual value while generation ran at its
/// usual speed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Signal {
    Thermal,
    /// Material GPU power drop while utilization remains high (>= 75%).
    PowerDrop,
    Pressure,
    Paging,
    /// Requests recomputed because the KV cache was full.
    KvPreemption,
    /// High KV occupancy (>= 90%) or active KV compaction stalls (>= 50 ms).
    KvPressure,
    Disk,
    Prefill,
    Compression,
    Queue,
    ModelMemory,
    MetalMemory,
    Cpu,
    /// High host/CPU wall share during decode (`gpu_time_ratio < 0.60`).
    HostOverhead,
    DraftRejection,
    GpuIdle,
}

/// Every signal, the host's limits before the workload: when several are
/// unusual at once, the first is named as the reason. An idle GPU comes
/// last: it is what a slowdown looks like, and a reason only by itself.
/// A full KV cache comes before the disk work and the prefill it causes: a
/// recomputed request reads its prompt again, from the SSD cache or anew.
pub(crate) const SIGNALS: [Signal; 16] = [
    Signal::Thermal,
    Signal::PowerDrop,
    Signal::Pressure,
    Signal::Paging,
    Signal::KvPreemption,
    Signal::KvPressure,
    Signal::Disk,
    Signal::Prefill,
    Signal::Compression,
    Signal::Queue,
    Signal::ModelMemory,
    Signal::MetalMemory,
    Signal::Cpu,
    Signal::HostOverhead,
    Signal::DraftRejection,
    Signal::GpuIdle,
];

/// Log-wattage offset used to invert busy GPU power into a positive rising
/// signal for `Usual::above`: `v(W) = POWER_LOG_OFFSET - ln(W)`, so any drop
/// from `W_usual` to `W_now` rises by `ln(W_usual / W_now)` regardless of
/// whether the machine draws 15 W (laptop) or 3,600 W (multi-GPU node).
const POWER_LOG_OFFSET: f64 = 12.0;
/// Ignore sub-2 W power noise near zero before taking `ln(watts)`.
const POWER_MIN_WATTS: f64 = 2.0;
/// Relative GPU power drop (`ln(1 / 0.80) ≈ 0.223`, ~20%) required for `PowerDrop`.
const POWER_DROP_LOG_LEAST: f64 = 0.22;

/// When a signal's value matters: the level it must reach at all, and how
/// far above its usual value it must be (a share of that value, and at least
/// a fixed step).
pub(super) struct Limits {
    pub(super) from: f64,
    pub(super) share: f64,
    pub(super) least: f64,
}

fn usual_rate(usual: f64) -> String {
    if usual < 1.0 {
        "usual none".into()
    } else {
        format!("usual {}", rate(usual as u64))
    }
}

/// Requests recomputed, in words: `1 request`, `3 requests`.
pub(super) fn recomputed(count: Option<f64>) -> String {
    let count = count.unwrap_or_default().max(0.0) as u64;
    format!("{count} request{}", if count == 1 { "" } else { "s" })
}

impl Signal {
    /// A reading of the host or the runtime, which is watched all the time.
    /// The rest is the workload (requests and their prompts): that changes
    /// because someone asked, and is only ever the reason for a slowdown.
    pub(super) fn host(self) -> bool {
        !matches!(self, Self::Prefill | Self::Queue)
    }

    /// Hard stress signals that must never be absorbed into the healthy
    /// baseline after 30s of sustained elevation.
    pub(super) fn never_normalize(self) -> bool {
        matches!(
            self,
            Self::Thermal
                | Self::PowerDrop
                | Self::Pressure
                | Self::Paging
                | Self::KvPreemption
                | Self::KvPressure
        )
    }

    /// Healthy nominal value for hard stress signals whose normal state is
    /// known before eight healthy samples are observed in this session (e.g.
    /// when persistent baselines catch a slowdown immediately at startup).
    /// `PowerDrop` is excluded because healthy wattage is hardware-specific.
    pub(super) fn nominal_baseline(self) -> Option<f64> {
        match self {
            Self::Thermal | Self::Paging | Self::KvPreemption | Self::KvPressure => Some(0.0),
            Self::Pressure => Some(1.0),
            _ => None,
        }
    }

    /// Causal priority tier: host hard limits (`0`) and KV saturation (`1`)
    /// come before GPU-sharing prefill (`2`), which comes before resource
    /// contention signals (`3`, ranked by onset alignment and strength), and
    /// GPU idle (`4`) is a symptom fallback only.
    pub(super) fn tier(self) -> u8 {
        match self {
            Self::Thermal | Self::PowerDrop | Self::Pressure | Self::Paging => 0,
            Self::KvPreemption | Self::KvPressure => 1,
            Self::Prefill => 2,
            Self::Disk
            | Self::Compression
            | Self::Queue
            | Self::ModelMemory
            | Self::MetalMemory
            | Self::Cpu
            | Self::HostOverhead
            | Self::DraftRejection => 3,
            Self::GpuIdle => 4,
        }
    }

    pub(crate) fn cause(self) -> CorrelationCause {
        match self {
            Self::Thermal => CorrelationCause::Thermal,
            Self::PowerDrop => CorrelationCause::GpuPowerDrop,
            Self::Pressure => CorrelationCause::MemoryPressure,
            Self::Paging => CorrelationCause::Paging,
            Self::KvPreemption => CorrelationCause::KvPreemption,
            Self::KvPressure => CorrelationCause::KvPressure,
            Self::Disk => CorrelationCause::DiskIo,
            Self::Prefill => CorrelationCause::ConcurrentPrefill,
            Self::Compression => CorrelationCause::Compression,
            Self::Queue => CorrelationCause::Queueing,
            Self::ModelMemory => CorrelationCause::ModelMemory,
            Self::MetalMemory => CorrelationCause::MetalMemory,
            Self::Cpu | Self::HostOverhead => CorrelationCause::Cpu,
            Self::DraftRejection => CorrelationCause::DraftAcceptance,
            Self::GpuIdle => CorrelationCause::GpuIdle,
        }
    }

    pub(crate) fn value(self, o: &CorrelationObservation) -> Option<f64> {
        match self {
            // Judged in the pressure level's steps, so heat that rises from
            // a level held while speed was usual counts too.
            // A card held back for heat or a busy GPU whose clock is held back
            // counts as heavy pressure (even before OSThermalNotification fires).
            Self::Thermal => {
                let held = (o.clock_held.is_some() || o.gpu_throttled).then_some(2);
                o.thermal
                    .rank()
                    .max(o.gpu_heat.map(|hot| if hot { 2 } else { 0 }))
                    .max(held)
                    .map(f64::from)
            }
            Self::PowerDrop => {
                o.gpu_util.filter(|util| *util >= 75)?;
                let watts = o.gpu_power_mw? as f64 / 1000.0;
                if watts >= POWER_MIN_WATTS {
                    Some((POWER_LOG_OFFSET - watts.ln()).max(0.0))
                } else {
                    None
                }
            }
            Self::Pressure => Some(f64::from(o.pressure)),
            Self::Paging => Some(o.paging_rate as f64),
            Self::KvPreemption => o.preempted,
            Self::KvPressure => {
                let compact = o
                    .kv_compact_max_ms
                    .filter(|ms| ms.is_finite() && *ms >= 50.0)
                    .map(|_| 1.0);
                let occ = o
                    .kv_occupancy_ratio
                    .filter(|r| r.is_finite() && (0.0..=1.0).contains(r));
                match (occ, compact) {
                    (Some(a), Some(b)) => Some(a.max(b)),
                    (Some(a), None) => Some(a),
                    (None, Some(b)) => Some(b),
                    (None, None) => None,
                }
            }
            // Cache blocks moved count as disk work whatever the byte rate.
            // Streamed lookup tables (Engram n-gram rows) are read by design
            // and excluded so they are never blamed as a disk slowdown.
            Self::Disk => {
                if !o.disk_counters_available
                    && o.disk.read.is_none()
                    && o.disk.write.is_none()
                    && o.disk.loads == 0
                    && o.disk.saves == 0
                {
                    return None;
                }
                let read = o.disk.read.unwrap_or(0).saturating_sub(o.disk.table);
                let traffic = read.max(o.disk.write.unwrap_or(0));
                Some(if o.disk.loads.saturating_add(o.disk.saves) > 0 {
                    traffic.max(DISK_ACTIVE_RATE) as f64
                } else {
                    traffic as f64
                })
            }
            // A prompt being read only slows an answer being written.
            Self::Prefill => Some(if o.generating > 0 {
                o.prefilling as f64
            } else {
                0.0
            }),
            Self::Compression => Some(o.compression_rate as f64),
            Self::Queue => o.waiting_requests.map(|waiting| waiting as f64),
            Self::ModelMemory => fraction(o.model_memory, o.model_memory_max),
            Self::MetalMemory => fraction(o.metal_in_use, o.metal_alloc),
            Self::Cpu => o.cpu,
            Self::HostOverhead => {
                if o.generating == 0 {
                    return None;
                }
                o.gpu_time_ratio
                    .filter(|r| r.is_finite() && (0.0..=1.0).contains(r))
                    .map(|r| 1.0 - r)
            }
            // Judged as the share of draft tokens rejected, so that it is
            // unusual when it rises.
            Self::DraftRejection => o.draft_acceptance.map(|share| 1.0 - share),
            // Judged as the share of the GPU left idle, so that like every
            // other signal it is unusual when it rises.
            Self::GpuIdle => o.gpu_util.map(|gpu| 100.0 - f64::from(gpu.min(100))),
        }
    }

    pub(super) fn limits(self, thresholds: Thresholds) -> Limits {
        let (from, share, least) = match self {
            // One request recomputed is already a full cache.
            Self::Thermal | Self::Prefill | Self::Queue | Self::KvPreemption => (1.0, 0.0, 1.0),
            Self::PowerDrop => (0.0, 0.0, POWER_DROP_LOG_LEAST),
            Self::Pressure => (2.0, 0.0, 1.0),
            Self::Paging => (thresholds.swap_warn_rate as f64, 0.5, 0.0),
            Self::KvPressure => (0.90, 0.0, 0.05),
            Self::Disk => (DISK_ACTIVE_RATE as f64, 0.5, 0.0),
            Self::Compression => (thresholds.compression_warn_rate as f64, 0.5, 0.0),
            Self::ModelMemory | Self::MetalMemory => (0.90, 0.0, 0.02),
            // Half a core, and half as much again as usual.
            Self::Cpu => (50.0, 0.5, 50.0),
            // Less than 60% GPU share of wall time, and at least 15 points worse than usual.
            Self::HostOverhead => (0.40, 0.0, 0.15),
            // Under 70% accepted, and fifteen points fewer than usual.
            Self::DraftRejection => (0.30, 0.0, 0.15),
            // A GPU under 70% busy, and twenty points idler than usual.
            Self::GpuIdle => (30.0, 0.0, 20.0),
        };
        Limits { from, share, least }
    }

    /// The signal now, beside its usual value.
    pub(super) fn describe(self, o: &CorrelationObservation, usual: f64) -> String {
        match self {
            Self::Thermal => {
                if o.thermal.limited() || o.gpu_heat == Some(true) {
                    o.thermal.reason()
                } else if let Some((mhz, max)) = o.clock_held {
                    format!("GPU clock held at {mhz}/{max} MHz")
                } else if o.gpu_throttled {
                    "GPU throttled".into()
                } else {
                    o.thermal.reason()
                }
            }
            Self::PowerDrop => {
                let now_w = o.gpu_power_mw.unwrap_or(0) as f64 / 1000.0;
                let usual_w = (POWER_LOG_OFFSET - usual).exp().max(0.0);
                format!("GPU power dropped to {now_w:.0} W (usual {usual_w:.0} W)")
            }
            Self::Pressure => format!(
                "memory pressure {}",
                if o.pressure >= 4 { "critical" } else { "watch" }
            ),
            Self::Paging => format!("paging {} ({})", rate(o.paging_rate), usual_rate(usual)),
            Self::KvPreemption => format!(
                "KV cache full · {} recomputed (usual {usual:.0})",
                recomputed(o.preempted)
            ),
            Self::KvPressure => {
                if let Some(ms) = o.kv_compact_max_ms.filter(|ms| *ms >= 50.0) {
                    format!("KV cache compaction {ms:.0} ms")
                } else {
                    format!(
                        "KV cache {:.0}% full (usual {:.0}%)",
                        o.kv_occupancy_ratio.unwrap_or_default() * 100.0,
                        usual * 100.0
                    )
                }
            }
            Self::Disk => format!(
                "{} ({})",
                o.disk_label().unwrap_or_else(|| "disk work".into()),
                usual_rate(usual)
            ),
            Self::Prefill => match o.prefill_prompt {
                Some(prompt) => format!("{} prefill beside generation", compact_tokens(prompt)),
                None => "prefill beside generation".into(),
            },
            Self::Compression => format!(
                "compression {} ({})",
                rate(o.compression_rate),
                usual_rate(usual)
            ),
            Self::Queue => format!(
                "{} waiting (usual {usual:.0})",
                o.waiting_requests.unwrap_or_default()
            ),
            Self::ModelMemory => format!(
                "model MEM {:.0}% of ceiling (usual {:.0}%)",
                fraction(o.model_memory, o.model_memory_max).unwrap_or_default() * 100.0,
                usual * 100.0
            ),
            Self::MetalMemory => format!(
                "Metal MEM {:.0}% (usual {:.0}%)",
                fraction(o.metal_in_use, o.metal_alloc).unwrap_or_default() * 100.0,
                usual * 100.0
            ),
            Self::Cpu => format!(
                "runtime CPU {:.0}% (usual {usual:.0}%)",
                o.cpu.unwrap_or_default()
            ),
            Self::HostOverhead => format!(
                "GPU {:.0}% of step wall time (usual {:.0}%)",
                o.gpu_time_ratio.unwrap_or_default() * 100.0,
                (1.0 - usual) * 100.0
            ),
            Self::DraftRejection => format!(
                "draft acceptance {:.0}% (usual {:.0}%)",
                o.draft_acceptance.unwrap_or_default() * 100.0,
                (1.0 - usual) * 100.0
            ),
            Self::GpuIdle => format!(
                "GPU {}% (usual {:.0}%)",
                o.gpu_util.unwrap_or_default(),
                100.0 - usual
            ),
        }
    }
}

/// A signal that is unusual in this sample, scored by onset alignment and
/// excess over its threshold/spread.
pub(super) struct Finding {
    pub(super) signal: Signal,
    pub(super) text: String,
    pub(super) strength: f64,
    pub(super) onset_aligned: bool,
}

/// Rank evidence by tier, onset alignment, strength, then signal order.
/// A new, counted recomputation outranks a host reading already elevated
/// at normal speed. A simultaneous host jump still leads. Occupancy alone
/// is weaker evidence and stays in its usual tier.
pub(super) fn rank_findings(findings: &mut [Finding]) {
    let fallback = |signal: Signal| {
        SIGNALS
            .iter()
            .position(|known| *known == signal)
            .unwrap_or(SIGNALS.len())
    };
    let priority = |f: &Finding| match (f.signal.tier(), f.onset_aligned) {
        (0, true) if f.signal != Signal::PowerDrop => 0,
        (_, true) if f.signal == Signal::KvPreemption => 1,
        (tier, _) => tier + 2,
    };
    findings.sort_by(|a, b| {
        priority(a)
            .cmp(&priority(b))
            .then_with(|| b.onset_aligned.cmp(&a.onset_aligned))
            .then_with(|| b.strength.total_cmp(&a.strength))
            .then_with(|| fallback(a.signal).cmp(&fallback(b.signal)))
    });
}
