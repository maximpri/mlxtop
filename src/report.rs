// SPDX-License-Identifier: MIT
//! Human-readable one-shot reports using the same observations as the dashboard.
use crate::config::Thresholds;
use crate::domain::Sample;
use crate::formatting::{
    bytes, llm_generation_rate_label, llm_model_label, llm_prefill_progress_label,
    llm_prefill_rate_label, llm_runtime_label, optional_bytes, optional_tokens, percent,
    percent_u8, pressure_state_label, rate, signed_rate, telemetry_source,
};
use crate::host::Platform;
use crate::{diagnosis, gpu_dashboard};
use std::io;
use std::io::Write;
/// Write the `--once` report. `platform` selects the GPU section, so either
/// platform's layout can be checked from any host.
pub(crate) fn write_static(
    out: &mut dyn Write,
    sample: &Sample,
    interval: u64,
    thresholds: Thresholds,
    platform: Platform,
) -> io::Result<()> {
    writeln!(out, "mlxtop · static report ({interval}s sample)\n")?;
    let finding = diagnosis::assess(sample);
    if finding.verdict == diagnosis::Verdict::NoRuntime {
        writeln!(out, "SIGNAL       {} · host only", sample.impact)?;
    } else {
        writeln!(out, "SIGNAL       {} · {}", sample.impact, sample.grade)?;
    }
    writeln!(out, "PRESSURE     {}", pressure_state_label(sample))?;
    // In use and what models can use before swapping, as the dashboard
    // says it; the resident figure only where the OS gives no breakdown by
    // kind.
    match crate::memory_composition::segments(sample) {
        Some(_) => writeln!(
            out,
            "MEMORY       {}",
            sample.memory_use_label().trim_start_matches("RAM ")
        )?,
        None => writeln!(
            out,
            "MEMORY       {} resident / {} total · includes file cache",
            sample
                .resident_memory
                .map(bytes)
                .unwrap_or_else(|| "—".into()),
            bytes(sample.total_memory)
        )?,
    }
    // Windows has no paging counters: unknown, not zero.
    // All disk paging: swap plus file page-ins/outs, then the file share and
    // whether it counts (only while memory is tight).
    let (paging_in, paging_out) = if sample.paging_unavailable {
        ("—".to_string(), "—".to_string())
    } else {
        let file = if sample.page_in.saturating_add(sample.page_out) == 0 {
            String::new()
        } else {
            format!(
                " · file in {} · out {} · memory {}",
                rate(sample.page_in),
                rate(sample.page_out),
                if sample.memory_tight() {
                    "tight"
                } else {
                    "not tight"
                }
            )
        };
        (
            rate(sample.swap_in.saturating_add(sample.page_in)),
            format!(
                "{}{file}",
                rate(sample.swap_out.saturating_add(sample.page_out))
            ),
        )
    };
    if sample.swap_available && sample.swap_total == 0 {
        writeln!(
            out,
            "PAGING       SWAP 0 B · not allocated · in {paging_in} · out {paging_out}"
        )?;
    } else if sample.swap_available {
        let used_percent = sample
            .swap_used
            .saturating_mul(100)
            .checked_div(sample.swap_total)
            .unwrap_or(0);
        writeln!(
            out,
            "PAGING       {} / {} · {}% used · in {paging_in} · out {paging_out}",
            bytes(sample.swap_used),
            bytes(sample.swap_total),
            used_percent,
        )?;
    } else {
        writeln!(out, "PAGING       —")?;
    }
    if sample.has_discrete_gpus() {
        for line in gpu_dashboard::static_lines(&sample.gpus, thresholds, sample.temperature_unit) {
            writeln!(out, "{line}")?;
        }
        for line in crate::gpu_findings::evidence(sample) {
            writeln!(out, "GPU LIMIT    {line}")?;
        }
    } else if platform == Platform::MacOs {
        writeln!(
            out,
            "METAL        {} · {} cores{} · GPU {} · renderer {} · tiler {}",
            sample.metal.device_name.as_deref().unwrap_or("unavailable"),
            sample
                .metal
                .gpu_cores
                .map(|value| value.to_string())
                .unwrap_or_else(|| "—".into()),
            // The chip's peak bandwidth, left out where the chip is unknown.
            crate::chip_facts::of_sample(sample)
                .map(|bandwidth| format!(" · {}", bandwidth.label()))
                .unwrap_or_default(),
            sample
                .gpu_util
                .map(|v| format!("{v}%"))
                .unwrap_or_else(|| "—".into()),
            percent_u8(sample.metal.renderer_util),
            percent_u8(sample.metal.tiler_util)
        )?;
    } else {
        writeln!(out, "GPU          no NVIDIA or AMD counters")?;
    }
    if !sample.gpus.is_empty() && sample.gpus.iter().all(|g| !g.unified) {
        writeln!(
            out,
            "RUNTIME      thermal {} · LLM {} processes · Host RSS {} · LLM VRAM {} · Model {}",
            sample.thermal_display(),
            sample.llm_count,
            optional_bytes((sample.llm_count > 0).then_some(sample.llm_rss)),
            optional_bytes(sample.runtime_vram()),
            optional_bytes(sample.llm_model_size.filter(|_| sample.llm_fresh()))
        )?;
    } else {
        writeln!(
            out,
            "RUNTIME      thermal {} · LLM {} · footprint {} · Metal limit {}",
            sample.thermal_display(),
            sample.llm_count,
            optional_bytes(sample.mlx.process_footprint),
            optional_bytes(sample.metal.resource_limit)
        )?;
    }
    if matches!(sample.llm_provider.as_str(), "none" | "not detected") {
        writeln!(out, "LLM          none detected")?;
    } else {
        // Empty fields are left out rather than joined.
        let fields = [
            llm_runtime_label(sample),
            sample.llm_status.clone(),
            telemetry_source(sample),
            llm_model_label(sample, 40),
        ];
        let fields: Vec<&str> = fields
            .iter()
            .map(String::as_str)
            .filter(|field| !field.trim().is_empty())
            .collect();
        writeln!(out, "LLM          {}", fields.join(" · "))?;
    }
    if let Some(details) = &sample.llm_details {
        writeln!(out, "PROVIDER     {details}")?;
    } else {
        let parts = sample.llm_extras.summary_parts();
        if !parts.is_empty() {
            writeln!(out, "PROVIDER     {}", parts.join(" · "))?;
        }
    }
    writeln!(
        out,
        "SERVING      {} · {}{} · active {} · cache {}",
        llm_generation_rate_label(sample),
        llm_prefill_rate_label(sample),
        llm_prefill_progress_label(sample)
            .map(|progress| format!(" · {progress}"))
            .unwrap_or_default(),
        sample
            .llm_active_requests
            .map(|value| value.to_string())
            .unwrap_or_else(|| "—".into()),
        percent(sample.llm_cache_efficiency)
    )?;
    if sample.llm_fresh() && !sample.llm_extras.serving_histograms.is_empty() {
        writeln!(
            out,
            "SERVER       cumulative percentiles · N observations · mean since last poll"
        )?;
        for row in crate::view_serving::table(sample, 80) {
            writeln!(out, "            {row}")?;
        }
    }
    writeln!(
        out,
        "TOKENS       prompt {} · out {}",
        optional_tokens(sample.llm_prompt_tokens),
        optional_tokens(sample.llm_output_tokens)
    )?;
    for request in &sample.llm_requests {
        writeln!(out, "REQUEST      {}", request.summary())?;
    }
    if let Some(memory) = &sample.process_memory {
        writeln!(
            out,
            "PROCESS OS   pid {} · footprint {} · lifetime peak {} · RSS {} · growth {}",
            memory.pid,
            bytes(memory.footprint),
            bytes(memory.peak),
            bytes(memory.resident),
            sample
                .process_memory_growth
                .map(signed_rate)
                .unwrap_or_else(|| "—".into())
        )?;
    } else if platform == Platform::Windows {
        if let Some(rate) = sample.process_memory_growth {
            writeln!(
                out,
                "PROCESS OS   pid {} · working set growth {}",
                sample.llm_pid,
                signed_rate(rate)
            )?;
        }
    }
    if let Some(engine) = &sample.llm_engine {
        // The model runs in the engine's process; oMLX's MLX runtime does not hold it.
        writeln!(
            out,
            "ENGINE       {engine} under {} · engine status is private to {}",
            sample.llm_provider, sample.llm_provider
        )?;
    } else if platform == Platform::MacOs || sample.mlx.version.is_some() {
        writeln!(
            out,
            "MLX          version {} · active {} · cache {} · peak {}",
            sample.mlx.version.as_deref().unwrap_or("—"),
            optional_bytes(sample.mlx.active_memory),
            optional_bytes(sample.mlx.cache_memory),
            optional_bytes(sample.mlx.peak_memory)
        )?;
    }
    if !sample.correlation.summary.is_empty() {
        writeln!(out, "SLOWDOWN      {}", sample.correlation.summary)?;
        if !sample.correlation.details.is_empty() {
            match sample.correlation.evidence_strength {
                Some(strength) if strength.is_finite() && strength >= 1.0 => writeln!(
                    out,
                    "UNUSUAL       {} · {strength:.1}× over threshold",
                    sample.correlation.details
                )?,
                _ => writeln!(out, "UNUSUAL       {}", sample.correlation.details)?,
            }
        }
    } else if !sample.correlation.notes.is_empty() {
        writeln!(
            out,
            "UNUSUAL       {}",
            sample.correlation.notes.join(" · ")
        )?;
    }
    if let Some((usual, slow_below)) = sample.correlation.usual_speed {
        writeln!(
            out,
            "USUAL SPEED   {usual:.1} tok/s{} · slow below {slow_below:.1}",
            usual_for(&sample.correlation)
        )?;
    } else if let Some((have, need)) = sample.correlation.baseline_progress {
        writeln!(out, "BASELINE      learning {have}/{need} samples")?;
    }
    // Decode per verify pass, an estimate, and what a draft pays.
    if let Some(estimate) = crate::efficiency::of_sample(sample) {
        writeln!(
            out,
            "DECODE       estimate {}",
            crate::efficiency::share_text(&estimate, None)
        )?;
        if let Some(draft) = crate::efficiency::draft_text(&estimate) {
            writeln!(out, "DRAFT        {draft}")?;
        }
    }
    writeln!(out, "DIAGNOSIS    {}", finding.title)?;
    writeln!(
        out,
        "EVIDENCE     {} · {}",
        finding.evidence, finding.context
    )?;
    if !finding.next.is_empty() {
        writeln!(
            out,
            "{}         {}",
            if finding.actionable { "CHECK" } else { "NOTE " },
            finding.next
        )?;
    }
    Ok(())
}

/// The work a usual speed is for, as ` for 1 request · 40k context`.
/// What limits this server, after the report: the same list the dashboard
/// opens with `b`, as text. Nothing is written for an empty list.
pub(crate) fn write_limits(out: &mut dyn Write, limits: &[crate::limits::Limit]) -> io::Result<()> {
    if limits.is_empty() {
        return Ok(());
    }
    writeln!(out, "\nWHAT LIMITS THIS SERVER")?;
    for line in crate::limits::text_lines(limits) {
        writeln!(out, "{line}")?;
    }
    Ok(())
}

fn usual_for(insight: &crate::domain::CorrelationInsight) -> String {
    if insight.usual_for.is_empty() {
        String::new()
    } else {
        format!(" for {}", insight.usual_for)
    }
}

/// The expanded panel and doctor report share facts and wording. The panel
/// passes the run's `decode` record, for the best decode reached here.
pub(crate) fn diagnostic_lines(
    sample: &Sample,
    decode: Option<&crate::efficiency::Record>,
) -> Vec<String> {
    let finding = match decode {
        Some(decode) => diagnosis::assess_run(sample, decode),
        None => diagnosis::assess(sample),
    };
    let mut lines = vec![
        "ASSESSMENT".into(),
        finding.title,
        finding.evidence,
        finding.context,
    ];
    if !finding.next.is_empty() {
        lines.push(format!(
            "{}: {}",
            if finding.actionable { "Check" } else { "Note" },
            finding.next
        ));
    }
    // What a slowdown is judged against, and everything unusual right now.
    let insight = &sample.correlation;
    if let Some((usual, slow_below)) = insight.usual_speed {
        lines.push(format!(
            "Usual {} speed {usual:.1} tok/s{} · slow below {slow_below:.1}",
            insight.phase.word(),
            usual_for(insight)
        ));
    }
    if let Some(estimate) = crate::efficiency::of_sample(sample) {
        let best = decode.and_then(|decode| decode.best(sample, &estimate));
        lines.push(crate::efficiency::share_line(&estimate, best));
        lines.extend(
            crate::efficiency::draft_text(&estimate).map(|draft| format!("Draft: {draft}.")),
        );
    }
    lines.extend(insight.notes.iter().map(|note| format!("Unusual: {note}")));
    if let Some((temperatures, _)) = sample.temperatures() {
        if !lines.iter().any(|line| line.contains(&temperatures)) {
            lines.push(temperatures);
        }
    }
    // What holds each card back, in words: never a finding of its own.
    lines.extend(crate::gpu_findings::evidence(sample));
    // GPU memory near its wired limit, unless the next step says it.
    lines.extend(diagnosis::wired_limit_note(sample, &finding.next));
    lines.extend([String::new(), "CONNECTION".into()]);
    lines.extend(sample.runtime.lines(sample));
    lines
}

pub(crate) fn write_doctor(out: &mut dyn Write, sample: &Sample) -> io::Result<bool> {
    let host_ready = sample.total_memory > 0
        && sample.vm_available
        && sample.resident_memory.is_some()
        && sample.pressure != "UNKNOWN";
    writeln!(out, "mlxtop doctor")?;
    writeln!(
        out,
        "Host counters: {}",
        if host_ready {
            "available"
        } else {
            "incomplete"
        }
    )?;
    for line in diagnostic_lines(sample, None) {
        writeln!(out, "{line}")?;
    }
    Ok(host_ready && !sample.runtime.failed())
}

/// Standard output for text that came from outside the program (a runtime's
/// model name, a recording someone sent): control characters other than a
/// newline are dropped, so nothing can drive the user's terminal.
pub(crate) struct PlainText<W: std::io::Write>(pub(crate) W);

impl<W: std::io::Write> std::io::Write for PlainText<W> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let mut clean = Vec::with_capacity(bytes.len());
        let mut index = 0;
        while index < bytes.len() {
            let byte = bytes[index];
            // C1 controls (U+0080..U+009F) are 0xC2 0x80..0x9F in UTF-8.
            if byte == 0xC2
                && bytes
                    .get(index + 1)
                    .is_some_and(|next| (0x80..=0x9F).contains(next))
            {
                index += 2;
                continue;
            }
            if byte == b'\n' || byte == b'\t' || (byte >= 0x20 && byte != 0x7F) {
                clean.push(byte);
            }
            index += 1;
        }
        self.0.write_all(&clean)?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.0.flush()
    }
}
