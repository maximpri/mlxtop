// SPDX-License-Identifier: MIT
//! Process detection, grouping and per-process page-in rates.
use crate::domain::{Consumer, LlmProcess, ProcessSnapshot};
use crate::history::delta;
use std::time::Duration;
/// One process as reported by `ps` or the Windows process list.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ProcessRow {
    pub pid: u32,
    /// Resident memory in bytes.
    pub rss: u64,
    pub cpu: f64,
    pub memory_percent: Option<f64>,
    pub state: String,
    pub pageins: Option<u64>,
    /// Executable name without its directory.
    pub name: String,
    pub command: String,
}

/// The executable's file name from a full command line: an app bundle's
/// path may hold spaces (`…/Google Chrome.app/Contents/MacOS/Google Chrome`),
/// a plain path ends at the first space.
pub(crate) fn executable_name(command: &str) -> String {
    let path = if let Some(at) = command.find(".app/Contents/MacOS/") {
        let start = at + ".app/Contents/MacOS/".len();
        let rest = &command[start..];
        // A bundle whose name has a space may have an executable that does
        // too: read to the first option. Otherwise the name ends at a space.
        let bundle = command[..at].rsplit('/').next().unwrap_or_default();
        let end = if bundle.contains(' ') {
            rest.find(" -").unwrap_or(rest.len())
        } else {
            rest.find(' ').unwrap_or(rest.len())
        };
        return rest[..end].trim().to_string();
    } else {
        command.split_whitespace().next().unwrap_or(command)
    };
    path.rsplit('/').next().unwrap_or(path).to_string()
}

pub(crate) fn parse_processes(text: &str) -> ProcessSnapshot {
    parse_processes_with_names(text).0
}

/// Parse `ps` output once into both the `ProcessSnapshot` and a full
/// `pid -> executable name` map for reuse by `compressed_memory`.
pub(crate) fn parse_processes_with_names(
    text: &str,
) -> (ProcessSnapshot, std::collections::HashMap<u32, String>) {
    let rows: Vec<ProcessRow> = text.lines().filter_map(parse_ps_line).collect();
    let names = rows.iter().map(|row| (row.pid, row.name.clone())).collect();
    (snapshot(rows), names)
}

fn parse_ps_line(line: &str) -> Option<ProcessRow> {
    let fields: Vec<&str> = line.split_whitespace().collect();
    if fields.len() < 4 {
        return None;
    }
    let pid = fields[0].parse::<u32>().ok()?;
    let rss_kib = fields[1].parse::<u64>().ok()?;
    let cpu = fields[2].parse::<f64>().ok()?;
    let modern_memory_percent = fields
        .get(3)
        .and_then(|value| value.parse::<f64>().ok())
        .filter(|value| value.is_finite() && *value >= 0.0);
    let (memory_percent, state, pageins, name_index, command_index) =
        if modern_memory_percent.is_some() {
            (
                modern_memory_percent,
                fields.get(4).copied().unwrap_or("?").to_string(),
                fields.get(5).and_then(|value| value.parse::<u64>().ok()),
                6,
                7,
            )
        } else {
            (None, "?".into(), None, 3, 4)
        };
    let name_field = fields.get(name_index)?;
    let command = fields
        .get(command_index..)
        .map(|parts| parts.join(" "))
        .unwrap_or_default();
    // macOS cuts a `comm` column that is not last to 16 characters, so a
    // path reads `/Applications/Go`. The full path starts the command.
    let name = if name_field.starts_with('/') && command.starts_with(name_field) {
        executable_name(&command)
    } else {
        name_field
            .rsplit('/')
            .next()
            .unwrap_or(name_field)
            .to_string()
    };
    let command = if command.is_empty() {
        name.clone()
    } else {
        command
    };
    Some(ProcessRow {
        pid,
        rss: rss_kib * 1024,
        cpu,
        memory_percent,
        state,
        pageins,
        name,
        command,
    })
}

pub(crate) fn snapshot(rows: Vec<ProcessRow>) -> ProcessSnapshot {
    let mut llm_count = 0;
    let mut llm_rss = 0;
    let mut llm_cpu = 0.0;
    let mut provider: Option<String> = None;
    let mut splash_cpu: Option<f64> = None;
    let mut consumers: Vec<Consumer> = Vec::new();
    let mut llm_processes: Vec<LlmProcess> = Vec::new();

    for row in rows {
        let ProcessRow {
            pid,
            rss,
            cpu,
            memory_percent,
            state,
            pageins,
            name,
            command,
        } = row;
        let lower = format!("{name} {command}").to_ascii_lowercase();
        if let Some(detected) = process_provider(&name, &command) {
            // oMLX 0.7.1 can serve a model through a Splash child process on
            // a private port; its API still belongs to oMLX, so a Splash
            // engine never outranks another runtime, whatever the ps order.
            if provider
                .as_deref()
                .is_none_or(|current| current == "Splash")
            {
                provider = Some(detected.clone());
            }
            if detected == "Splash" {
                splash_cpu = Some(splash_cpu.unwrap_or(0.0) + cpu);
            }
            llm_count += 1;
            llm_rss += rss;
            llm_cpu += cpu;
            llm_processes.push(LlmProcess {
                pid,
                name: name.clone(),
                command,
                rss,
                cpu,
                memory_percent,
                state,
                pageins,
                pagein_rate: None,
                footprint: None,
                gpu_time_ns: None,
                gpu_percent: None,
            });
        }

        if lower.contains("mlxtop") || name == "ps" || name == "awk" {
            continue;
        }
        if let Some(consumer) = consumers.iter_mut().find(|c| c.name == name) {
            consumer.rss += rss;
            consumer.processes += 1;
        } else {
            consumers.push(Consumer {
                name,
                rss,
                processes: 1,
            });
        }
    }
    consumers.sort_by_key(|consumer| std::cmp::Reverse(consumer.rss));
    let largest_consumer = consumers.first().map(|consumer| consumer.name.clone());
    // The largest app that is not the runtime: what else holds memory.
    let largest_other = consumers
        .iter()
        .find(|consumer| {
            !llm_processes
                .iter()
                .any(|process| process.name == consumer.name)
        })
        .map(|consumer| (consumer.name.clone(), consumer.rss));
    llm_processes.sort_by_key(|process| std::cmp::Reverse(process.rss));
    llm_processes.truncate(32);
    let top_llm = llm_processes.first().cloned();
    let hosted_splash_cpu = splash_cpu.filter(|_| provider.as_deref() != Some("Splash"));
    ProcessSnapshot {
        llm_count,
        llm_rss,
        llm_cpu,
        top_llm,
        provider,
        largest_consumer,
        largest_other,
        llm_processes,
        hosted_splash_cpu,
    }
}

pub(crate) fn annotate_process_pagein_rates(
    processes: &mut [LlmProcess],
    previous: &[LlmProcess],
    elapsed: Duration,
) {
    let seconds = elapsed.as_secs_f64().max(0.001);
    for process in processes {
        process.pagein_rate = process.pageins.and_then(|current| {
            previous
                .iter()
                .find(|old| old.pid == process.pid)
                .and_then(|old| old.pageins)
                .map(|old| delta(current, old) as f64 / seconds)
        });
    }
}

/// Attach cumulative Metal GPU nanoseconds and compute per-process GPU% over
/// `elapsed` when a prior reading exists for the same PID. Counter resets or
/// PID reuse (`current < previous`) leave `gpu_percent` as `None`.
pub(crate) fn annotate_process_gpu_rates(
    processes: &mut [LlmProcess],
    previous: &[LlmProcess],
    times: &std::collections::HashMap<u32, u64>,
    elapsed: Option<Duration>,
) {
    let elapsed_ns = elapsed
        .map(|duration| duration.as_secs_f64() * 1_000_000_000.0)
        .filter(|ns| *ns > 0.0);
    for process in processes {
        let current = times.get(&process.pid).copied();
        process.gpu_time_ns = current;
        process.gpu_percent = current.zip(elapsed_ns).and_then(|(current, elapsed_ns)| {
            let old = previous
                .iter()
                .find(|old| old.pid == process.pid)
                .and_then(|old| old.gpu_time_ns)?;
            let delta_ns = current.checked_sub(old)?;
            Some(((delta_ns as f64 / elapsed_ns) * 100.0).clamp(0.0, 100.0))
        });
    }
}

pub(crate) fn normalize_process_token(value: &str) -> String {
    value
        .trim_matches(['"', '\''])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(value)
        .chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

pub(crate) fn process_provider(name: &str, command: &str) -> Option<String> {
    let command_tokens = command
        .split_whitespace()
        .take(4)
        .take_while(|token| !token.starts_with("--"))
        .collect::<Vec<_>>();
    let prefix = command_tokens.join(" ").to_ascii_lowercase();
    // Arguments name the runtime only when the executable runs other code
    // (`python -m mlx_lm.server`); `tail -f ollama.log` is not Ollama.
    let launcher = command_tokens.first().is_some_and(|first| {
        let executable = normalize_process_token(first);
        [
            "python", "node", "uv", "uvx", "sh", "bash", "zsh", "env", "conda", "pipx",
        ]
        .iter()
        .any(|known| {
            executable == *known || (*known == "python" && executable.starts_with("python"))
        })
    });
    let arguments = if launcher { command_tokens.len() } else { 1 };
    let candidates: Vec<_> = std::iter::once(name)
        .chain(command_tokens.iter().copied().take(arguments))
        .map(normalize_process_token)
        .filter(|token| !token.contains("mlxtop"))
        .collect();
    let has = |marker: &str| candidates.iter().any(|token| token.contains(marker));
    // Bionic uses LM Studio's runtime but has a different app executable name.
    // Match the executable's bundle path, not unrelated uses of "bionic".
    let is_bionic = std::iter::once(name)
        .chain(command_tokens.first().copied())
        .any(|token| {
            token
                .trim_matches(['"', '\''])
                .to_ascii_lowercase()
                .ends_with("/bionic.app/contents/macos/bionic")
        });
    // LM Studio can host a llama-server worker; retain the owning runtime.
    let provider = if has("lmstudio")
        || has("llmster")
        || prefix.contains("lm studio")
        || prefix.contains(".lmstudio/")
        || is_bionic
    {
        "LM Studio"
    } else if std::iter::once(name)
        .chain(command_tokens.first().copied())
        .any(|token| {
            matches!(
                normalize_process_token(token).as_str(),
                "tensorfold" | "tensorfoldnative" | "tensorfoldexe" | "tensorfoldnativeexe"
            )
        })
    {
        "TensorFold"
    } else if std::iter::once(name)
        .chain(command_tokens.first().copied())
        .any(|token| {
            matches!(
                normalize_process_token(token).as_str(),
                "strata"
                    | "strataexe"
                    | "strataengine"
                    | "strataengineexe"
                    // Hy4-Flash and Inkling 2 Mini run their own engines.
                    | "stratahy4"
                    | "stratahy4exe"
                    | "stratainkling"
                    | "stratainklingexe"
            )
        })
    {
        "Strata"
    } else if std::iter::once(name)
        .chain(command_tokens.first().copied())
        .any(|token| {
            // `basalt serve` runs the server, which starts `basalt --serve`
            // to hold the model.
            matches!(
                normalize_process_token(token).as_str(),
                "basalt" | "basaltexe"
            )
        })
    {
        "Basalt"
    } else if std::iter::once(name)
        .chain(command_tokens.first().copied())
        .any(|token| {
            // `magnitude-service` serves the API on 10100 beside the
            // `magnitude` CLI and the desktop app (`magnitude-desktop` on
            // Linux); `magnitude-inference` and its role children hold the model.
            matches!(
                normalize_process_token(token).as_str(),
                "magnitude"
                    | "magnitudeexe"
                    | "magnitudeservice"
                    | "magnitudeserviceexe"
                    | "magnitudedesktop"
                    | "magnitudedesktopexe"
                    | "magnitudeinference"
                    | "magnitudeinferenceexe"
            )
        })
    {
        "Magnitude"
    } else if has("omlx") {
        "oMLX"
    } else if has("ollama") {
        "Ollama"
    } else if has("koboldcpp") {
        "KoboldCpp"
    } else if has("localai") {
        "LocalAI"
    } else if has("vllm") {
        "vLLM"
    } else if has("sglang") {
        "SGLang"
    } else if has("gpt4all") {
        "GPT4All"
    } else if candidates.iter().any(|token| {
        // The desktop binary is `Jan-Desktop` (`Jan-nightly`, `Jan-beta` for
        // other channels); models run in `jan-llama-worker` and `mlx-server`
        // under the app's resources.
        matches!(
            token.as_str(),
            "jan"
                | "janexe"
                | "jandesktop"
                | "jandesktopexe"
                | "jannightly"
                | "jannightlyexe"
                | "janbeta"
                | "janbetaexe"
                | "janllamaworker"
                | "janllamaworkerexe"
        )
    }) || prefix.contains("/jan.app/")
        || prefix.contains("/.jan/")
        || prefix.replace('\\', "/").contains("/jan/resources/")
    {
        "Jan"
    } else if has("llamaserver")
        || has("llamacpp")
        // llama.cpp's combined `llama` binary: `llama serve` (or `server`).
        || command_tokens.first().is_some_and(|first| {
            matches!(normalize_process_token(first).as_str(), "llama" | "llamaexe")
                && matches!(command_tokens.get(1).copied(), Some("serve" | "server"))
        })
    {
        "llama.cpp"
    } else if candidates.iter().any(|token| token == "mlxserve") {
        "mlx-serve"
    } else if has("sushi") {
        // sushi serves mlx-serve's monitoring API and gauges under `sushi:` names.
        "mlx-serve"
    } else if std::iter::once(name)
        .chain(command_tokens.first().copied())
        .any(|token| normalize_process_token(token) == "splash")
    {
        // Splash's Metal engine, `…/engine/splash`; its Python HTTP server names no runtime.
        "Splash"
    } else if has("mlxlm") {
        "mlx-lm"
    } else {
        return None;
    };
    Some(provider.into())
}
